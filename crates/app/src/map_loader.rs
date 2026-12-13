//! Application worker: compose resource decode, scene construction and GPU preparation.
use anyhow::{Context, Result};
use eframe::{egui, egui_wgpu};
use ra2_map_assets::assets::Install;
use ra2_map_assets::map_resources::MapResources;
use ra2_map_render::terrain_gpu::{TerrainGpu, TerrainPipelines};
use ra2_map_scene::{
    map::{MapScene, SceneRefreshMetrics, load_scene_bytes_controlled, load_scene_controlled},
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
    time::Instant,
};

#[derive(Clone)]
pub(crate) enum MapCreation {
    Blank(crate::new_map::NewMapOptions, Option<MapResources>),
    Random(
        ra2_map_document::random_map::RandomMapOptions,
        Option<MapResources>,
    ),
}
impl MapCreation {
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Blank(options, _) => options.validate(),
            Self::Random(options, _) => options.validate(),
        }
    }
    fn resources(&self) -> Option<&MapResources> {
        match self {
            Self::Blank(_, resources) | Self::Random(_, resources) => resources.as_ref(),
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
    pub decode_ms: f64,
    pub gpu_prepare_ms: f64,
    pub total_ms: f64,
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

pub struct MapLoader {
    refresh: Arc<AtomicU8>,
    requests: mpsc::Sender<MapRequest>,
    pub results: mpsc::Receiver<MapResult>,
    pub progress: mpsc::Receiver<LoadProgress>,
    latest: Arc<AtomicU64>,
}
struct MapRequest {
    generation: u64,
    directory: PathBuf,
    name: String,
    snapshot: Option<crate::document::Snapshot>,
    new_map: Option<MapCreation>,
    profile: ra2_map_document::lighting::Profile,
    reuse_base_revision: bool,
}
impl MapLoader {
    #[cfg(test)]
    pub fn new(ctx: egui::Context) -> Result<Self> {
        Self::start(ctx, None)
    }
    pub fn with_gpu(ctx: egui::Context, gpu: egui_wgpu::RenderState) -> Result<Self> {
        Self::start(ctx, Some(gpu))
    }
    fn start(ctx: egui::Context, gpu: Option<egui_wgpu::RenderState>) -> Result<Self> {
        let (requests, rx) = mpsc::channel::<MapRequest>();
        let (tx, results) = mpsc::channel();
        let (progress_tx, progress) = mpsc::channel();
        let latest = Arc::new(AtomicU64::new(0));
        let current = latest.clone();
        let refresh = Arc::new(AtomicU8::new(0));
        let refresh_worker = refresh.clone();
        std::thread::Builder::new()
            .name("map-loader".into())
            .spawn(move || {
                let mut cached: Option<(PathBuf, Install)> = None;
                let mut pipelines: Option<Arc<TerrainPipelines>> = None;
                let mut previous: Option<(MapScene,crate::document::Snapshot,ra2_map_document::lighting::Profile)> = None;
                let mut previous_gpu: Option<Arc<TerrainGpu>> = None;
                while let Ok(mut request) = rx.recv() {
                    for newer in rx.try_iter() {
                        request = newer;
                    }
                    let MapRequest {generation, directory, name, snapshot, new_map,profile,reuse_base_revision} = request;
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
                    stage("读取游戏资源…");
                    let mut applied_resources = None;
                    let mut decoding = None;
                    let result = (|| {
                        let invalidation = refresh_worker.swap(0, Ordering::AcqRel);
                        if invalidation == 2 { cached = None; previous=None; previous_gpu=None; }
                        let resources = if let Some(creation) = new_map.as_ref() {
                            creation.resources().cloned()
                        } else {
                            MapResources::read(std::path::Path::new(&name))?
                        };
                        applied_resources = resources.clone();
                        if cached.as_ref().is_none_or(|(path, _)| path != &directory) {
                            cached = None; previous=None; previous_gpu=None;
                            let install = Install::open_with_resources(&directory, resources, &cancelled)?;
                            cached = Some((directory.clone(), install));
                        } else if invalidation == 1 && cached.as_ref().is_some_and(|(_, install)| {
                            install.map_resources() == resources.as_ref()
                        }) {
                            // The save button may be pressed without changing
                            // the sidecar. Keep the current install and scene.
                        } else if invalidation == 1 || cached.as_ref().is_some_and(|(_, install)| {
                            install.map_resources() != resources.as_ref()
                        }) {
                            let install = if reuse_base_revision {
                                cached.as_ref().unwrap().1.reconfigure_map_resources_reusing_base_revision(resources, &cancelled)?
                            } else if invalidation == 1 {
                                cached.as_ref().unwrap().1.reconfigure_map_resources(resources, &cancelled)?
                            } else {
                                Install::open_with_resources(&directory, resources, &cancelled)?
                            };
                            cached = Some((directory.clone(), install));
                            previous=None; previous_gpu=None;
                        }
                        timings.resources_ms = started.elapsed().as_secs_f64()*1000.;
                        decoding = Some(Instant::now());
                        stage("解析地图与地形图像…");
                        let install=&mut cached.as_mut().unwrap().1;
                        let scene = if let Some(options) = new_map {
                            let bytes = match options {
                                MapCreation::Blank(options, _) => {
                                    stage("生成空白地图…");
                                    options.bytes()?
                                },
                                MapCreation::Random(options, _) => ra2_map_scene::random_map::generate(install, &options, &cancelled, &stage)?,
                            };
                            load_scene_bytes_controlled(install, &name, "新建地图".into(), bytes, Instant::now(),profile,&cancelled)?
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
                                let mut scene = load_scene_bytes_controlled(install,&name,"编辑快照".into(),bytes,Instant::now(),profile,&cancelled)?;
                                scene.refresh_metrics.snapshot_serialize_ms = snapshot_serialize_ms;
                                scene
                            }
                        }else{load_scene_controlled(install, &name,&cancelled)?};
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
                        stage("准备地形图集与 GPU 管线…");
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
                    log::info!("Map {name}: resources {:.1} ms, decode {:.1} ms, GPU preparation {:.1} ms (worker, pipelines reused={})",timings.resources_ms,timings.decode_ms,timings.gpu_prepare_ms,timings.pipelines_reused);
                    previous_gpu=prepared.as_ref().and_then(|r|r.as_ref().ok()).cloned();
                    if let Ok(scene)=&result {
                        let snapshot=saved_snapshot.or_else(||scene.source.edit_base.as_ref().ok().map(|base|crate::document::MapDocument::new(base.clone()).snapshot()));
                        previous=snapshot.map(|snapshot|(scene.clone(),snapshot,profile));
                    }
                    if tx.send(MapResult { generation, directory, resources: applied_resources, result, gpu: prepared, timings, preview, created }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            refresh,
            requests,
            results,
            progress,
            latest,
        })
    }
    pub fn invalidate_resources(&self) {
        self.refresh.store(2, Ordering::Release);
    }
    pub fn invalidate_map_resources(&self) {
        self.refresh.fetch_max(1, Ordering::AcqRel);
    }
    pub fn cancel(&self, generation: u64) {
        self.latest.store(generation, Ordering::Release);
    }
    pub fn request(&self, generation: u64, directory: PathBuf, name: String) -> Result<()> {
        self.latest.store(generation, Ordering::Release);
        self.requests
            .send(MapRequest {
                generation,
                directory,
                name,
                snapshot: None,
                new_map: None,
                profile: Default::default(),
                reuse_base_revision: false,
            })
            .context("地图线程已退出")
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
        self.latest.store(generation, Ordering::Release);
        self.requests
            .send(MapRequest {
                generation,
                directory,
                name,
                snapshot: Some(snapshot),
                new_map: None,
                profile,
                reuse_base_revision,
            })
            .context("地图线程已退出")
    }
    pub fn create(
        &self,
        generation: u64,
        directory: PathBuf,
        name: String,
        options: MapCreation,
    ) -> Result<()> {
        options.validate()?;
        self.latest.store(generation, Ordering::Release);
        self.requests
            .send(MapRequest {
                generation,
                directory,
                name,
                snapshot: None,
                new_map: Some(options),
                profile: Default::default(),
                reuse_base_revision: false,
            })
            .context("地图线程已退出")
    }
}

#[cfg(test)]
mod tests;
