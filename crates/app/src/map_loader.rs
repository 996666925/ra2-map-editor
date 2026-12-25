//! Application worker: compose resource decode, scene construction and GPU preparation.
use crate::i18n::tr;
use anyhow::{Context, Result};
use eframe::{egui, egui_wgpu};
use ra2_map_assets::assets::Install;
use ra2_map_assets::map_resources::MapResources;
use ra2_map_document::source::MapInput;
use ra2_map_render::terrain_gpu::{TerrainGpu, TerrainPipelines};
use ra2_map_scene::{
    map::{
        MapScene, SceneRefreshMetrics, load_scene_bytes_interactive_controlled,
        load_scene_input_interactive_controlled,
    },
    work::{SceneUpdatePlan, update_records_planned},
};
use serde::Serialize;
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU8, AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

const PRELOAD_IDLE_DELAY: Duration = Duration::from_millis(400);
const PRELOAD_POLL_INTERVAL: Duration = Duration::from_millis(20);

#[derive(Clone)]
pub(crate) enum MapCreation {
    Blank(crate::new_map::NewMapOptions, Option<MapResources>),
    Random(
        ra2_map_document::random_map::RandomMapOptions,
        Option<MapResources>,
    ),
    PreparedSnapshot {
        bytes: Arc<[u8]>,
        resources: Option<MapResources>,
        reads_ares: Option<bool>,
    },
}
impl MapCreation {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Blank(options, _) => options.validate(),
            Self::Random(options, _) => options.validate(),
            Self::PreparedSnapshot { bytes, .. } => {
                anyhow::ensure!(
                    bytes.len() <= ra2_map_document::source::MAX_SOURCE_BYTES,
                    tr!(workspace.recovery_map_exceeds_32_mib)
                );
                Ok(())
            }
        }
    }
    fn resources(&self) -> Option<&MapResources> {
        match self {
            Self::Blank(_, resources) | Self::Random(_, resources) => resources.as_ref(),
            Self::PreparedSnapshot { resources, .. } => resources.as_ref(),
        }
    }
}

pub struct MapResult {
    pub directory: PathBuf,
    pub resources: Option<MapResources>,
    pub generation: u64,
    pub result: Result<MapScene>,
    pub gpu: Option<Result<Arc<TerrainGpu>>>,
    pub timings: LoadTimings,
    pub preview: Option<(u64, u64)>,
    pub created: bool,
}
#[derive(Default, Clone, Serialize)]
pub struct LoadTimings {
    pub resources_ms: f64,
    pub preloaded_install_reused: bool,
    pub decode_ms: f64,
    pub gpu_prepare_ms: f64,
    pub total_ms: f64,
    /// Full edit-library preparation occurs after the first MapResult.
    pub sprite_library_ms: f64,
    pub scene_refresh: SceneRefreshMetrics,
    pub update_plan: Option<SceneUpdatePlan>,
    pub pipelines_reused: bool,
    pub incremental_scene: bool,
    pub incremental_gpu: bool,
    pub visual_reused: bool,
    pub uploaded_instance_bytes: usize,
    pub terrain_atlas_reused: bool,
    pub uploaded_terrain_texture_bytes: usize,
    pub terrain_atlas_bytes: usize,
    pub terrain_instance_count: usize,
    pub uploaded_terrain_instance_bytes: usize,
    pub copied_terrain_instance_bytes: usize,
    pub reused_terrain_instance_chunks: usize,
    pub uploaded_terrain_instance_chunks: usize,
    pub terrain_atlas_layout_ms: f64,
    pub terrain_atlas_pack_ms: f64,
    pub terrain_texture_upload_ms: f64,
    pub terrain_instance_prepare_ms: f64,
}
pub struct LoadProgress {
    pub generation: u64,
    pub stage: &'static str,
}

fn capture_gpu_stats(timings: &mut LoadTimings, gpu: &TerrainGpu, fully_shared: bool) {
    let stats = gpu.update_stats();
    timings.terrain_atlas_bytes = stats["terrain_atlas_bytes"].as_u64().unwrap_or(0) as usize;
    timings.terrain_instance_count = stats["terrain_instance_count"].as_u64().unwrap_or(0) as usize;
    if fully_shared {
        // The GPU object still carries the statistics of its original build.
        // This request performs no writes or copies; report only retained data.
        timings.incremental_gpu = true;
        timings.terrain_atlas_reused = true;
        timings.reused_terrain_instance_chunks = timings.terrain_instance_count.div_ceil(256);
        return;
    }
    timings.incremental_gpu |= stats["incremental"].as_bool().unwrap_or(false);
    timings.uploaded_instance_bytes =
        stats["uploaded_world_instance_bytes"].as_u64().unwrap_or(0) as usize;
    timings.terrain_atlas_reused = stats["terrain_atlas_reused"].as_bool().unwrap_or(false);
    timings.uploaded_terrain_texture_bytes = stats["uploaded_terrain_texture_bytes"]
        .as_u64()
        .unwrap_or(0) as usize;
    timings.uploaded_terrain_instance_bytes = stats["uploaded_terrain_instance_bytes"]
        .as_u64()
        .unwrap_or(0) as usize;
    timings.copied_terrain_instance_bytes =
        stats["copied_terrain_instance_bytes"].as_u64().unwrap_or(0) as usize;
    timings.reused_terrain_instance_chunks = stats["reused_terrain_instance_chunks"]
        .as_u64()
        .unwrap_or(0) as usize;
    timings.uploaded_terrain_instance_chunks = stats["uploaded_terrain_instance_chunks"]
        .as_u64()
        .unwrap_or(0) as usize;
    timings.terrain_atlas_layout_ms = stats["terrain_atlas_layout_ms"].as_f64().unwrap_or(0.);
    timings.terrain_atlas_pack_ms = stats["terrain_atlas_pack_ms"].as_f64().unwrap_or(0.);
    timings.terrain_texture_upload_ms = stats["terrain_texture_upload_ms"].as_f64().unwrap_or(0.);
    timings.terrain_instance_prepare_ms =
        stats["terrain_instance_prepare_ms"].as_f64().unwrap_or(0.);
}
pub struct SpriteResult {
    pub generation: u64,
    pub catalog: Arc<ra2_map_assets::catalog::Catalog>,
    pub result: std::result::Result<Arc<ra2_map_assets::sprites::SpritePalette>, String>,
    pub elapsed_ms: f64,
}

pub struct PreloadResult {
    pub directory: PathBuf,
    pub result: std::result::Result<f64, String>,
}

pub struct MapLoader {
    refresh: Arc<AtomicU8>,
    requests: mpsc::Sender<LoaderRequest>,
    pub results: mpsc::Receiver<MapResult>,
    pub progress: mpsc::Receiver<LoadProgress>,
    pub sprite_results: mpsc::Receiver<SpriteResult>,
    pub preload_results: mpsc::Receiver<PreloadResult>,
    latest: Arc<AtomicU64>,
    preload_generation: Arc<AtomicU64>,
}
enum LoaderRequest {
    Preload { generation: u64, directory: PathBuf },
    Map(Box<MapRequest>),
}
struct MapRequest {
    language: crate::i18n::Language,
    generation: u64,
    directory: PathBuf,
    name: String,
    input: Option<MapInput>,
    snapshot: Option<crate::document::Snapshot>,
    new_map: Option<MapCreation>,
    profile: ra2_map_document::lighting::Profile,
    reuse_base_revision: bool,
}
impl MapLoader {
    /// Independent preparation queue, used for exact document candidates.
    pub(crate) fn prepare(ctx: egui::Context, gpu: Option<egui_wgpu::RenderState>) -> Result<Self> {
        Self::start(ctx, gpu)
    }
    #[cfg(test)]
    pub fn new(ctx: egui::Context) -> Result<Self> {
        Self::start(ctx, None)
    }
    pub fn with_gpu(ctx: egui::Context, gpu: egui_wgpu::RenderState) -> Result<Self> {
        Self::start(ctx, Some(gpu))
    }
    fn start(ctx: egui::Context, gpu: Option<egui_wgpu::RenderState>) -> Result<Self> {
        let (requests, rx) = mpsc::channel::<LoaderRequest>();
        let (tx, results) = mpsc::channel();
        let (progress_tx, progress) = mpsc::channel();
        let (sprite_tx, sprite_results) = mpsc::channel();
        let (preload_tx, preload_results) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let current = latest.clone();
        let preload_generation = Arc::new(AtomicU64::new(0));
        let preload_worker = preload_generation.clone();
        let refresh = Arc::new(AtomicU8::new(0));
        let refresh_worker = refresh.clone();
        std::thread::Builder::new()
            .name("map-loader".into())
            .spawn(move || {
                let mut cached: Option<(PathBuf, Install)> = None;
                let mut invalidation = 0;
                let mut prewarmed = false;
                let mut pipelines: Option<Arc<TerrainPipelines>> = None;
                let mut previous: Option<(MapScene,crate::document::Snapshot,ra2_map_document::lighting::Profile)> = None;
                let mut previous_gpu: Option<Arc<TerrainGpu>> = None;
                while let Ok(request) = rx.recv() {
                    let mut map_request = None;
                    let mut preload_request = None;
                    for request in std::iter::once(request).chain(rx.try_iter()) {
                        match request {
                            LoaderRequest::Map(request) => map_request = Some(*request),
                            LoaderRequest::Preload { generation, directory } => {
                                preload_request = Some((generation, directory));
                            }
                        }
                    }
                    let map_is_current = map_request.as_ref().is_some_and(|request| {
                        current.load(Ordering::Acquire) == request.generation
                    });
                    let preload_is_current = preload_request.as_ref().is_some_and(
                        |(generation, _)| preload_worker.load(Ordering::Acquire) == *generation,
                    );
                    let request = if map_is_current {
                        map_request.map(|request| LoaderRequest::Map(Box::new(request)))
                    } else if preload_is_current {
                        preload_request.map(|(generation, directory)| {
                            LoaderRequest::Preload {
                                generation,
                                directory,
                            }
                        })
                    } else {
                        map_request
                            .map(|request| LoaderRequest::Map(Box::new(request)))
                            .or_else(|| {
                                preload_request.map(|(generation, directory)| {
                                    LoaderRequest::Preload {
                                        generation,
                                        directory,
                                    }
                                })
                            })
                    };
                    let Some(request) = request else {
                        continue;
                    };
                    let request = match request {
                        LoaderRequest::Map(request) => *request,
                        LoaderRequest::Preload { generation, directory } => {
                            let _language = crate::i18n::enter(crate::i18n::selected(&ctx));
                            let cancelled = || {
                                preload_worker.load(Ordering::Acquire) != generation
                            };
                            let started = Instant::now();
                            let deadline = started + PRELOAD_IDLE_DELAY;
                            while !cancelled() {
                                let remaining = deadline.saturating_duration_since(Instant::now());
                                if remaining.is_zero() {
                                    break;
                                }
                                std::thread::sleep(PRELOAD_POLL_INTERVAL.min(remaining));
                            }
                            if cancelled() {
                                continue;
                            }
                            let preparing = Instant::now();
                            if cached.as_ref().is_some_and(|(path, _)| path == &directory) {
                                let _ = preload_tx.send(PreloadResult {
                                    directory,
                                    result: Ok(0.0),
                                });
                                ctx.request_repaint();
                                continue;
                            }
                            cached = None;
                            prewarmed = false;
                            previous = None;
                            previous_gpu = None;
                            match Install::open_controlled(&directory, &cancelled) {
                                Ok(install) if !cancelled() => {
                                    cached = Some((directory.clone(), install));
                                    prewarmed = true;
                                    let elapsed_ms = preparing.elapsed().as_secs_f64() * 1000.0;
                                    log::info!(
                                        "Prewarmed game resources for {} in {:.1} ms",
                                        directory.display(),
                                        elapsed_ms
                                    );
                                    let _ = preload_tx.send(PreloadResult {
                                        directory,
                                        result: Ok(elapsed_ms),
                                    });
                                    ctx.request_repaint();
                                }
                                Ok(_) => {}
                                Err(error) if !cancelled() => {
                                    let error = format!("{error:#}");
                                    log::debug!(
                                        "Background game resource preload failed for {}: {error}",
                                        directory.display()
                                    );
                                    let _ = preload_tx.send(PreloadResult {
                                        directory,
                                        result: Err(error),
                                    });
                                    ctx.request_repaint();
                                }
                                Err(_) => {}
                            }
                            continue;
                        }
                    };
                    let MapRequest {
                        generation, directory, name, input, snapshot, new_map,
                        profile, reuse_base_revision, language,
                    } = request;
                    let _language = crate::i18n::enter(language);
                    let created = new_map.is_some();
                    let saved_snapshot = snapshot.clone();
                    let cancelled=||current.load(Ordering::Acquire)!=generation;
                    let preview=snapshot.as_ref().map(|snapshot|(snapshot.document_id,snapshot.state_id));
                    if current.load(Ordering::Acquire) != generation {continue;}
                    let started = Instant::now();
                    let mut timings = LoadTimings::default();
                    let stage = |stage| {
                        let _ = progress_tx.send(LoadProgress {generation,stage});
                        ctx.request_repaint();
                    };
                    stage(crate::i18n::source!(workspace.reading_game_assets));
                    let mut applied_resources = None;
                    let mut decoding = None;
                    let result = (|| {
                        // A newer edit may cancel a scan. Only consume the refresh
                        // once the replacement resource view has been installed.
                        invalidation = invalidation.max(refresh_worker.swap(0, Ordering::AcqRel));
                        let mut preloaded_for_request = prewarmed
                            && cached.as_ref().is_some_and(|(path, _)| path == &directory);
                        if invalidation == 2 {
                            cached = None;
                            prewarmed = false;
                            preloaded_for_request = false;
                            previous=None;
                            previous_gpu=None;
                        }
                        // MIX mappings retain their loaded bytes. A fresh archive
                        // open/reload must observe replacements at the same path.
                        if snapshot.is_none() && matches!(input, Some(MapInput::Archive { .. })) {
                            cached = None;
                            previous = None;
                            previous_gpu = None;
                            prewarmed = false;
                            preloaded_for_request = false;
                        }
                        let resources = if let Some(creation) = new_map.as_ref() {
                            creation.resources().cloned()
                        } else {
                            input.as_ref().and_then(MapInput::disk_path)
                                .map(MapResources::read).transpose()?.flatten()
                        };
                        applied_resources = resources.clone();
                        if cached.as_ref().is_none_or(|(path, _)| path != &directory) {
                            cached = None; previous=None; previous_gpu=None;
                            prewarmed = false;
                            preloaded_for_request = false;
                            let install = Install::open_with_resources(&directory, resources, &cancelled)?;
                            cached = Some((directory.clone(), install));
                        } else if invalidation == 1 || cached.as_ref().is_some_and(|(_, install)| {
                            install.map_resources() != resources.as_ref()
                        }) {
                            // An import can add files to an existing folder without
                            // changing the sidecar. Rebuild the map view on explicit
                            // refresh, including its loose-file index and thumbnails.
                            let install = if reuse_base_revision {
                                cached.as_ref().unwrap().1.reconfigure_map_resources_reusing_base_revision(resources, &cancelled)?
                            } else if invalidation == 1 {
                                cached.as_ref().unwrap().1.reconfigure_map_resources(resources, &cancelled)?
                            } else if preloaded_for_request {
                                cached.as_ref().unwrap().1.reconfigure_map_resources_reusing_base_revision(resources, &cancelled)?
                            } else {
                                Install::open_with_resources(&directory, resources, &cancelled)?
                            };
                            cached = Some((directory.clone(), install));
                            previous=None; previous_gpu=None;
                        }
                        invalidation = 0;
                        timings.preloaded_install_reused = preloaded_for_request;
                        prewarmed = false;
                        timings.resources_ms = started.elapsed().as_secs_f64()*1000.;
                        decoding = Some(Instant::now());
                        stage(crate::i18n::source!(workspace.parsing_map_terrain_images));
                        let install=&mut cached.as_mut().unwrap().1;
                        let recovery_dialect = new_map.as_ref().and_then(|creation|match creation { MapCreation::PreparedSnapshot {reads_ares,..} => *reads_ares, _=>None });
                        let scene = if let Some(options) = new_map {
                            let bytes = match options {
                                MapCreation::Blank(options, _) => {
                                    stage(crate::i18n::source!(workspace.generating_blank_map));
                                    options.bytes()?
                                },
                                MapCreation::Random(options, _) => ra2_map_scene::random_map::generate(install, &options, &cancelled, &stage)?,
                                MapCreation::PreparedSnapshot { bytes, .. } => bytes.to_vec(),
                            };
                            load_scene_bytes_interactive_controlled(install, &name, crate::i18n::source!(map.new_map).into(), bytes, Instant::now(),profile,&cancelled)?
                        } else if let Some(snapshot)=snapshot {
                            let attempt = if let Some((old,before,old_profile))=&previous {
                                if *old_profile==profile {
                                    update_records_planned(old,before,&snapshot,install,profile,&cancelled)?
                                } else {
                                    let plan = SceneUpdatePlan {
                                        fallback_reason: Some("lighting_profile_changed"),
                                        ..Default::default()
                                    };
                                    ra2_map_scene::work::PlannedSceneUpdate {
                                        plan,
                                        scene: None,
                                        serialized_bytes: None,
                                        snapshot_serialize_ms: 0.,
                                    }
                                }
                            } else {
                                ra2_map_scene::work::PlannedSceneUpdate {
                                    plan: SceneUpdatePlan::default(),
                                    scene: None,
                                    serialized_bytes: None,
                                    snapshot_serialize_ms: 0.,
                                }
                            };
                            timings.update_plan = Some(attempt.plan.clone());
                            if let Some(scene)=attempt.scene {
                                timings.incremental_scene=true;
                                timings.visual_reused=previous.as_ref().is_some_and(|(old,_,_)|Arc::ptr_eq(&old.visual,&scene.visual));
                                scene
                            } else {
                                let mut snapshot_serialize_ms = attempt.snapshot_serialize_ms;
                                let bytes = if let Some(bytes) = attempt.serialized_bytes {
                                    bytes
                                } else {
                                    let serializing = Instant::now();
                                    let bytes = snapshot.bytes()?;
                                    snapshot_serialize_ms = serializing.elapsed().as_secs_f64() * 1000.;
                                    bytes
                                };
                                let mut scene = load_scene_bytes_interactive_controlled(install,&name,crate::i18n::source!(workspace.editing_snapshot).into(),bytes,Instant::now(),profile,&cancelled)?;
                                scene.refresh_metrics.snapshot_serialize_ms = snapshot_serialize_ms;
                                scene
                            }
                        } else {
                            let input = input.as_ref().context(tr!(workspace.map_input_missing))?;
                            load_scene_input_interactive_controlled(install, input, &cancelled)?
                        };
                        anyhow::ensure!(
                            recovery_dialect.is_none_or(|ares| ares == scene.source.reads_ares),
                            tr!(workspace.recovery_ini_dialect_differs_active)
                        );
                        timings.scene_refresh = scene.refresh_metrics;
                        Ok(scene)
                    })();
                    // Keep elapsed decode time for failed loads too; there is
                    // no scene object to carry per-stage detail on this path.
                    timings.decode_ms = decoding.map_or(0., |started: Instant| {
                        started.elapsed().as_secs_f64() * 1000.
                    });
                    // A newer request cancels publication and expensive GPU work
                    // at this seam; an in-progress core decode is allowed to finish.
                    if current.load(Ordering::Acquire) != generation {continue;}
                    let prepared = result.as_ref().ok().filter(|scene|!scene.images.is_empty()).and_then(|scene| {
                        let state = gpu.as_ref()?;
                        timings.pipelines_reused = pipelines.is_some();
                        if timings.visual_reused && let Some(gpu)=&previous_gpu {
                            capture_gpu_stats(&mut timings, gpu, true);
                            return Some(Ok(gpu.clone()));
                        }
                        stage(crate::i18n::source!(workspace.preparing_terrain_atlases_gpu_pipelines));
                        let preparing = Instant::now();
                        let updated = previous_gpu.as_ref().filter(|_|timings.incremental_scene && previous.as_ref().is_some_and(|(old,_,_)| old.resolved_terrain_is_shared(scene))).and_then(|gpu|gpu.updated_records(&state.device,&state.queue,scene));
                        let prepared = if let Some(gpu)=updated {
                            timings.incremental_gpu=true; Ok(gpu)
                        } else { TerrainGpu::new_cached(&state.device,&state.queue,state.target_format,scene,&mut pipelines,previous_gpu.as_deref().filter(|_|timings.incremental_scene)) };
                        if let Ok(gpu)=&prepared {capture_gpu_stats(&mut timings, gpu, false);}
                        // Flush staging on this worker instead of deferring all
                        // allocations/copies to the first UI render submission.
                        state.queue.submit([]);
                        timings.gpu_prepare_ms = preparing.elapsed().as_secs_f64()*1000.;
                        Some(prepared)
                    });
                    timings.total_ms = started.elapsed().as_secs_f64()*1000.;
                    if current.load(Ordering::Acquire) != generation {continue;}
                    if let Ok(scene) = &result {
                        log::info!("Map {name}: resources {:.1} ms (preloaded install reused={}), first-scene decode {:.1} ms (scenario cache={}, map sprites {:.1} ms for {} object types / {} overlay frames), GPU preparation {:.1} ms (worker, pipelines reused={})", timings.resources_ms, timings.preloaded_install_reused, timings.decode_ms, scene.refresh_metrics.scenario_catalog_reused, scene.refresh_metrics.sprite_prepare_ms, scene.refresh_metrics.planned_object_types, scene.refresh_metrics.planned_overlay_frames, timings.gpu_prepare_ms, timings.pipelines_reused);
                    } else {
                        log::info!("Map {name}: resources {:.1} ms (preloaded install reused={}), decode {:.1} ms, GPU preparation {:.1} ms (worker, pipelines reused={})",timings.resources_ms,timings.preloaded_install_reused,timings.decode_ms,timings.gpu_prepare_ms,timings.pipelines_reused);
                    }
                    previous_gpu=prepared.as_ref().and_then(|r|r.as_ref().ok()).cloned();
                    if let Ok(scene)=&result {
                        let snapshot=saved_snapshot.or_else(||scene.source.edit_base.as_ref().ok().map(|base|crate::document::MapDocument::new(base.clone()).snapshot()));
                        previous=snapshot.map(|snapshot|(scene.clone(),snapshot,profile));
                    }
                    let complete_sprites = result.as_ref().ok().and_then(|scene| {
                        (!scene.sprites.complete && scene.resolved_terrain().is_some())
                            .then(|| (scene.catalog.clone(), scene.sprites.clone()))
                    });
                    if tx.send(MapResult { generation, directory, resources: applied_resources, result, gpu: prepared, timings, preview, created }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                    if let Some((catalog, map_sprites)) = complete_sprites {
                        if current.load(Ordering::Acquire) != generation {
                            continue;
                        }
                        let Some((_, install)) = cached.as_ref() else {
                            continue;
                        };
                        let preparing = Instant::now();
                        match install.complete_sprite_palette_controlled(&catalog, &map_sprites, &cancelled) {
                            Ok(sprites)
                                if sprites.complete
                                    && current.load(Ordering::Acquire) == generation =>
                            {
                                let elapsed_ms = preparing.elapsed().as_secs_f64() * 1000.;
                                if let Some((scene, _, _)) = previous.as_mut()
                                    && Arc::ptr_eq(&scene.catalog, &catalog)
                                {
                                    scene.sprites = sprites.clone();
                                }
                                log::info!("Map {name}: background sprite library ready in {:.1} ms ({} previews, {} overlay frames, {} object sprites)", elapsed_ms, sprites.entries.len(), sprites.overlay_frames.len(), sprites.objects.len());
                                if sprite_tx.send(SpriteResult {
                                    generation,
                                    catalog,
                                    result: Ok(sprites),
                                    elapsed_ms,
                                }).is_err() {
                                    break;
                                }
                                ctx.request_repaint();
                            }
                            Ok(_) => {}
                            Err(error) if current.load(Ordering::Acquire) == generation => {
                                log::warn!("Map {name}: background sprite library preparation failed: {error:#}");
                                let elapsed_ms = preparing.elapsed().as_secs_f64() * 1000.;
                                if sprite_tx.send(SpriteResult {
                                    generation,
                                    catalog,
                                    result: Err(format!("{error:#}")),
                                    elapsed_ms,
                                }).is_err() {
                                    break;
                                }
                                ctx.request_repaint();
                            }
                            Err(_) => {}
                        }
                    }
                }
            })?;
        Ok(Self {
            refresh,
            requests,
            results,
            progress,
            sprite_results,
            preload_results,
            latest,
            preload_generation,
        })
    }
    pub fn preload_resources(&self, directory: PathBuf) -> Result<()> {
        let generation = self.preload_generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.requests
            .send(LoaderRequest::Preload {
                generation,
                directory,
            })
            .context(tr!(workspace.map_loader_stopped))
    }
    pub fn cancel_resource_preload(&self) {
        self.preload_generation.fetch_add(1, Ordering::AcqRel);
    }
    pub fn invalidate_resources(&self) {
        self.cancel_resource_preload();
        self.refresh.store(2, Ordering::Release);
    }
    pub fn invalidate_map_resources(&self) {
        self.cancel_resource_preload();
        self.refresh.fetch_max(1, Ordering::AcqRel);
    }
    pub fn cancel(&self, generation: u64) {
        self.cancel_resource_preload();
        self.latest.store(generation, Ordering::Release);
    }
    #[cfg(test)]
    pub fn request(&self, generation: u64, directory: PathBuf, name: String) -> Result<()> {
        self.request_input(generation, directory, Self::input_for_name(name))
    }
    /// Compatibility entry points classify syntax, never disk existence.
    pub(crate) fn input_for_name(name: String) -> MapInput {
        let path = std::path::Path::new(&name);
        if path.is_absolute() || name.contains(['/', '\\', ':']) {
            MapInput::Disk { path: name.into() }
        } else if vera20k_core::map::source::bundled_map_bytes(&name).is_some() {
            MapInput::Bundled { name }
        } else {
            MapInput::Archive { name }
        }
    }
    pub fn request_input(
        &self,
        generation: u64,
        directory: PathBuf,
        input: MapInput,
    ) -> Result<()> {
        input.validate()?;
        let name = input.name();
        self.cancel_resource_preload();
        self.latest.store(generation, Ordering::Release);
        self.requests
            .send(LoaderRequest::Map(Box::new(MapRequest {
                language: crate::i18n::selected_language(),
                generation,
                directory,
                name,
                input: Some(input),
                snapshot: None,
                new_map: None,
                profile: Default::default(),
                reuse_base_revision: false,
            })))
            .context(tr!(workspace.map_loader_stopped))
    }
    pub fn preview_profile(
        &self,
        generation: u64,
        directory: PathBuf,
        name: String,
        snapshot: crate::document::Snapshot,
        profile: ra2_map_document::lighting::Profile,
    ) -> Result<()> {
        self.preview_profile_inner(generation, directory, name, snapshot, profile, false)
    }
    pub fn preview_profile_reusing_base_revision(
        &self,
        generation: u64,
        directory: PathBuf,
        name: String,
        snapshot: crate::document::Snapshot,
        profile: ra2_map_document::lighting::Profile,
    ) -> Result<()> {
        self.preview_profile_inner(generation, directory, name, snapshot, profile, true)
    }
    fn preview_profile_inner(
        &self,
        generation: u64,
        directory: PathBuf,
        name: String,
        snapshot: crate::document::Snapshot,
        profile: ra2_map_document::lighting::Profile,
        reuse_base_revision: bool,
    ) -> Result<()> {
        self.cancel_resource_preload();
        self.latest.store(generation, Ordering::Release);
        self.requests
            .send(LoaderRequest::Map(Box::new(MapRequest {
                language: crate::i18n::selected_language(),
                generation,
                directory,
                input: Some(Self::input_for_name(name.clone())),
                name,
                snapshot: Some(snapshot),
                new_map: None,
                profile,
                reuse_base_revision,
            })))
            .context(tr!(workspace.map_loader_stopped))
    }
    pub fn create(
        &self,
        generation: u64,
        directory: PathBuf,
        name: String,
        options: MapCreation,
    ) -> Result<()> {
        options.validate()?;
        self.cancel_resource_preload();
        self.latest.store(generation, Ordering::Release);
        self.requests
            .send(LoaderRequest::Map(Box::new(MapRequest {
                language: crate::i18n::selected_language(),
                generation,
                directory,
                name,
                input: None,
                snapshot: None,
                new_map: Some(options),
                profile: Default::default(),
                reuse_base_revision: false,
            })))
            .context(tr!(workspace.map_loader_stopped))
    }
}

impl Drop for MapLoader {
    fn drop(&mut self) {
        self.latest.fetch_add(1, Ordering::AcqRel);
        self.cancel_resource_preload();
    }
}

#[cfg(test)]
mod tests;
