use crate::i18n::tr;
use crate::{
    map::MapScene,
    map_loader::{LoadTimings, MapCreation, MapLoader},
    terrain_gpu::{Target, TerrainGpu, TerrainPreviewGpu},
};
#[cfg(feature = "smoke-test")]
use anyhow::ensure;
use anyhow::{Context, Result};
use eframe::{egui, egui_wgpu};
use ra2_map_document::source::MapInput;
#[cfg(feature = "smoke-test")]
use std::sync::atomic::Ordering;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
pub(crate) mod agent;
mod analysis;
mod canvas;
mod home;
#[cfg(test)]
mod layout_tests;
mod map_management;
mod navigation;
mod pan_capture;
pub(crate) use pan_capture::PanCapture;
#[cfg(feature = "smoke-test")]
mod p2_smoke;
#[cfg(feature = "smoke-test")]
mod p3_smoke;
mod presentation;
mod random_map_ui;
#[cfg(feature = "smoke-test")]
mod ui_smoke;
mod ui_view_agent;
mod workbench;

fn theater_label(theater: &str) -> &str {
    crate::new_map::THEATERS
        .into_iter()
        .find(|(id, _)| id.eq_ignore_ascii_case(theater))
        .map_or(theater, |(_, label)| crate::i18n::text(label))
}

pub struct MapView {
    workbench: workbench::Workbench,
    #[cfg(feature = "smoke-test")]
    p2: p2_smoke::P2Smoke,
    #[cfg(feature = "smoke-test")]
    ui_smoke: ui_smoke::UiSmoke,
    #[cfg(feature = "smoke-test")]
    pub p2_playtest: bool,
    pub editor: crate::editing::Editor,
    pending: Option<Leave>,
    leave_after_save: bool,
    allow_close: bool,
    loader: MapLoader,
    generation: u64,
    pub loading: bool,
    sprite_library_pending: bool,
    map_resources_refresh: bool,
    resource_committing: bool,
    pub error: Option<String>,
    pub name: String,
    pub scene: Option<MapScene>,
    preview_directory: PathBuf,
    preview_resources: Option<ra2_map_assets::map_resources::MapResources>,
    gpu: Option<Arc<TerrainGpu>>,
    target: Option<Arc<Target>>,
    cut_preview: Option<CutPreview>,
    zoom: f32,
    center: egui::Pos2,
    fit: bool,
    selected: Option<usize>,
    hover: Option<usize>,
    status: String,
    #[cfg(feature = "smoke-test")]
    verified: bool,
    #[cfg(feature = "smoke-test")]
    screenshot_requested: bool,
    #[cfg(feature = "smoke-test")]
    started: Instant,
    // Keep the source key while a job is running. The user can switch languages mid-load.
    stage: &'static str,
    timings: LoadTimings,
    loading_ticks: usize,
    last_loading_tick: Option<Instant>,
    max_loading_gap_ms: f64,
    max_poll_ms: f64,
    loading_ui_frames: usize,
    directory: PathBuf,
    #[cfg(feature = "smoke-test")]
    smoke_loads: Vec<serde_json::Value>,
    create_save_path: Option<PathBuf>,
}
struct CutPreview {
    plan: std::sync::Weak<ra2_map_scene::cliff_tools::PlateauPlan>,
    target: std::sync::Weak<Target>,
    gpu: Arc<TerrainPreviewGpu>,
}

enum Leave {
    Open(PathBuf, MapInput),
    New(PathBuf, Box<MapCreation>, Option<PathBuf>),
    Close,
    Restore(PathBuf),
}
impl MapView {
    fn stage_label(&self) -> &'static str {
        crate::i18n::text(self.stage)
    }

    pub(crate) fn apply_profile_preferences(&mut self, profile: &ra2_map_assets::profile::Profile) {
        if let Some(executable) = &profile.playtest_exe {
            self.editor.executable = executable.display().to_string();
        }
    }
    /// Only expose the resource configuration belonging to the published scene.
    /// Settings drafts and failed/in-flight reloads must not relabel old pixels.
    pub(crate) fn asset_preview_source(&self) -> Option<ra2_map_assets::preview::PreviewSource> {
        let scene = self.scene.as_ref()?;
        Some(ra2_map_assets::preview::PreviewSource {
            directory: self.preview_directory.clone(),
            resources: self.preview_resources.clone(),
            theater: scene.source.header.theater.clone(),
            bundled_ice: scene.source.bundled_ice,
            revision: scene.revision.id(),
        })
    }

    #[cfg(feature = "smoke-test")]
    pub fn close_smoke(&mut self, ctx: &egui::Context) {
        self.allow_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
    pub fn new(
        ctx: egui::Context,
        state: egui_wgpu::RenderState,
        data_root: PathBuf,
    ) -> Result<Self> {
        Ok(Self {
            workbench: Default::default(),
            #[cfg(feature = "smoke-test")]
            p2: Default::default(),
            #[cfg(feature = "smoke-test")]
            ui_smoke: Default::default(),
            #[cfg(feature = "smoke-test")]
            p2_playtest: false,
            editor: crate::editing::Editor::new(ctx.clone(), data_root)?,
            pending: None,
            leave_after_save: false,
            allow_close: false,
            loader: MapLoader::with_gpu(ctx, state)?,
            generation: 0,
            loading: false,
            sprite_library_pending: false,
            map_resources_refresh: false,
            resource_committing: false,
            error: None,
            name: String::new(),
            scene: None,
            preview_directory: PathBuf::new(),
            preview_resources: None,
            gpu: None,
            target: None,
            cut_preview: None,
            zoom: 1.,
            center: egui::Pos2::ZERO,
            fit: true,
            selected: None,
            hover: None,
            status: String::new(),
            #[cfg(feature = "smoke-test")]
            verified: false,
            #[cfg(feature = "smoke-test")]
            screenshot_requested: false,
            #[cfg(feature = "smoke-test")]
            started: Instant::now(),
            stage: "",
            timings: Default::default(),
            loading_ticks: 0,
            last_loading_tick: None,
            max_loading_gap_ms: 0.,
            max_poll_ms: 0.,
            loading_ui_frames: 0,
            directory: PathBuf::new(),
            #[cfg(feature = "smoke-test")]
            smoke_loads: Vec::new(),
            create_save_path: None,
        })
    }
    pub(crate) fn preload_resources(&self, directory: PathBuf) -> Result<()> {
        if directory.as_os_str().is_empty() {
            return Ok(());
        }
        self.loader.preload_resources(directory)
    }
    pub(crate) fn cancel_resource_preload(&self) {
        self.loader.cancel_resource_preload();
    }
    pub(crate) fn can_preload_resources(&self) -> bool {
        !self.loading && self.scene.is_none()
    }
    pub fn open(&mut self, directory: PathBuf, name: String) {
        self.open_input(directory, MapLoader::input_for_name(name));
    }
    pub fn open_input(&mut self, directory: PathBuf, input: MapInput) {
        if self.resource_committing {
            return;
        }
        if !self.workbench.map_settings.allow_leave()
            || !self.workbench.mission.allow_leave()
            || !self.editor.check_property_draft()
        {
            return;
        }
        if self.editor.gesture_active()
            && let Some(scene) = &self.scene
        {
            self.editor.pointer(scene, None, false, false, true, None);
        }
        if self.has_unsaved_work() {
            self.pending = Some(Leave::Open(directory, input));
            self.leave_after_save = false;
            return;
        }
        self.open_input_now(directory, input);
    }
    pub(crate) fn refresh_resources(&mut self, directory: PathBuf) {
        self.refresh_resources_with_mode(directory, false);
    }
    pub(crate) fn refresh_map_resources(&mut self, directory: PathBuf) {
        self.refresh_resources_with_mode(directory, true);
    }
    fn refresh_resources_with_mode(&mut self, directory: PathBuf, map_resources_only: bool) {
        if self.resource_committing
            || self.loading
            || self.editor.gesture_active()
            || !self.workbench.map_settings.allow_leave()
            || !self.workbench.mission.allow_leave()
            || !self.editor.check_property_draft()
        {
            return;
        }
        if self.editor.document().is_none() {
            self.status = tr!(workspace.open_create_map_first).into();
            return;
        }
        self.directory = directory.clone();
        self.editor.set_directory(directory);
        self.queue_resource_refresh(map_resources_only);
        self.status = tr!(workspace.refreshing_assets_map_edits_history_retained).into();
    }
    fn queue_resource_refresh(&mut self, map_resources_only: bool) {
        self.workbench.analysis.retry();
        if map_resources_only {
            self.loader.invalidate_map_resources();
        } else {
            self.loader.invalidate_resources();
        }
        self.map_resources_refresh = map_resources_only;
        self.editor.require_structural_refresh();
        self.editor.refresh = true;
    }
    pub fn create(&mut self, directory: PathBuf, options: crate::new_map::NewMapOptions) {
        self.create_map(
            directory,
            MapCreation::Blank(options, self.current_map_resources()),
            None,
        );
    }
    pub fn create_at(
        &mut self,
        directory: PathBuf,
        options: crate::new_map::NewMapOptions,
        save_path: PathBuf,
    ) {
        self.create_map(
            directory,
            MapCreation::Blank(options, self.current_map_resources()),
            Some(save_path),
        );
    }
    fn current_map_resources(&self) -> Option<ra2_map_assets::map_resources::MapResources> {
        self.editor
            .target()
            .and_then(|path| {
                ra2_map_assets::map_resources::MapResources::read(path)
                    .ok()
                    .flatten()
            })
            .or_else(|| self.preview_resources.clone())
    }
    fn create_map(&mut self, directory: PathBuf, options: MapCreation, save_path: Option<PathBuf>) {
        if self.resource_committing {
            return;
        }
        if !self.workbench.map_settings.allow_leave()
            || !self.workbench.mission.allow_leave()
            || !self.editor.check_property_draft()
        {
            return;
        }
        if let Err(e) = options.validate() {
            self.status = e.to_string();
            return;
        }
        if self.editor.gesture_active()
            && let Some(scene) = &self.scene
        {
            self.editor.pointer(scene, None, false, false, true, None);
        }
        if self.has_unsaved_work() {
            self.pending = Some(Leave::New(directory, Box::new(options), save_path));
            self.leave_after_save = false;
            return;
        }
        let name = save_path.as_ref().map_or_else(
            || "Untitled.yrm".to_owned(),
            |path| path.display().to_string(),
        );
        self.create_save_path = save_path;
        self.load_now(directory, name, Some(options), None);
    }
    #[cfg(any(test, feature = "smoke-test"))]
    fn open_now(&mut self, directory: PathBuf, name: String) {
        self.open_input_now(directory, MapLoader::input_for_name(name));
    }
    fn open_input_now(&mut self, directory: PathBuf, input: MapInput) {
        self.create_save_path = None;
        self.load_now(directory, input.name(), None, Some(input));
    }
    fn load_now(
        &mut self,
        directory: PathBuf,
        name: String,
        new_map: Option<MapCreation>,
        input: Option<MapInput>,
    ) {
        self.workbench.management = Default::default();
        self.workbench.reset_scene_panels();
        self.workbench.flat_view.invalidate();
        self.workbench.size_guide.invalidate();
        self.workbench.canvas_drag = Default::default();
        self.editor.prepare_document_load(directory.clone());
        self.generation += 1;
        self.loading = true;
        self.sprite_library_pending = false;
        self.error = None;
        self.scene = None;
        self.gpu = None;
        self.target = None;
        self.selected = None;
        self.hover = None;
        self.status.clear();
        self.name = name;
        #[cfg(feature = "smoke-test")]
        {
            self.verified = false;
            self.screenshot_requested = false;
            self.started = Instant::now();
        }
        self.stage = crate::i18n::source!(workspace.waiting_map_loading);
        self.timings = Default::default();
        self.loading_ticks = 0;
        self.last_loading_tick = None;
        self.max_loading_gap_ms = 0.;
        self.max_poll_ms = 0.;
        self.loading_ui_frames = 0;
        self.directory = directory.clone();
        #[cfg(feature = "smoke-test")]
        self.smoke_loads.clear();
        let request = if let Some(options) = new_map {
            self.loader
                .create(self.generation, directory, self.name.clone(), options)
        } else {
            self.loader.request_input(
                self.generation,
                directory,
                input.expect("open has explicit input"),
            )
        };
        if let Err(e) = request {
            self.loading = false;
            self.create_save_path = None;
            self.error = Some(format!("{e:#}"));
        }
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(message) = self.loader.preload_results.try_recv() {
            match message.result {
                Ok(_) => {}
                Err(error) => {
                    log::debug!(
                        "Background resource preload unavailable for {}: {error}",
                        message.directory.display()
                    );
                }
            }
        }
        if self.loading
            && !self.workbench.management.open
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.generation += 1;
            self.loader.cancel(self.generation);
            self.loading = false;
            self.sprite_library_pending = false;
            self.create_save_path = None;
            self.stage = crate::i18n::source!(workspace.loading_canceled);
            self.status = tr!(workspace.canceled_editing_data_retained_refresh).into();
        }
        self.editor.poll(ctx);
        self.poll_nearby_assets(ctx);
        self.poll_map_management(ctx);
        if let Some(scene) = &self.scene {
            self.workbench
                .map_settings
                .finish_edits(ctx, &mut self.editor, scene);
            self.editor.finish_property_edit(ctx, scene);
            self.workbench
                .mission
                .finish_edit(ctx, &mut self.editor, scene);
        }
        if ctx.input(|i| {
            i.events
                .iter()
                .any(|e| matches!(e, egui::Event::WindowFocused(false)))
        }) {
            if let Some(scene) = &self.scene {
                self.editor.cancel_active(scene);
            }
            self.workbench.canvas_drag = Default::default();
            self.workbench.mission.base.cancel_drag();
        }
        if let Some((base, meta, path)) = self.editor.restored.take() {
            self.workbench.canvas_drag = Default::default();
            self.workbench.management = Default::default();
            self.workbench.flat_view.invalidate();
            self.workbench.size_guide.invalidate();
            self.directory = meta.directory.clone();
            self.name = meta.name.clone();
            self.editor.restore(base, meta, path);
            self.scene = None;
            self.gpu = None;
            self.target = None;
            self.selected = None;
            self.hover = None;
            self.fit = true;
            self.error = None;
        }
        let mission_can_leave = !self.resource_committing
            && (!ctx.input(|i| i.viewport().close_requested())
                || self.allow_close
                || self.workbench.map_settings.allow_leave()
                    && self.workbench.mission.allow_leave()
                    && self.editor.check_property_draft());
        if !mission_can_leave {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && mission_can_leave
            && self.has_unsaved_work()
        {
            if self.editor.gesture_active()
                && let Some(scene) = &self.scene
            {
                self.editor.pointer(scene, None, false, false, true, None);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.pending.is_none() {
                self.pending = Some(Leave::Close);
                self.leave_after_save = false;
            }
        }
        if self.editor.saved {
            self.editor.saved = false;
            if let Some(path) = self.editor.target() {
                self.workbench
                    .home
                    .remember(MapInput::Disk { path: path.clone() });
            }
            if let Some(path) = self.editor.target() {
                self.name = path.display().to_string();
            }
            if self.leave_after_save && !self.editor.dirty() && !self.editor.sketch.dirty() {
                self.leave_after_save = false;
                if let Some(action) = self.pending.take() {
                    self.leave(action, ctx);
                }
            }
        }
        // A deferred path has no provisional document writes. Keep it while
        // refreshing a published candidate, including a newer retained draft.
        let refresh_allowed = !self.editor.gesture_active()
            || (!self.editor.structural_refresh_pending()
                && self.editor.terrain_path_candidate_allowed());
        if self.editor.refresh && !self.workbench.management.open && refresh_allowed {
            self.editor.refresh = false;
            self.generation += 1;
            self.loading = true;
            self.sprite_library_pending = false;
            self.stage = crate::i18n::source!(workspace.updating_editor_preview);
            self.error = None;
            // Keep drawing the published scene while the worker prepares its
            // replacement. The worker never mutates callback-bound buffers.
            let preview = self
                .editor
                .document()
                .map(|doc| self.workbench.map_settings.preview_snapshot(doc))
                .unwrap_or_else(|| Err(anyhow::anyhow!(tr!(common.no_map_document))));
            let map_resources_refresh = std::mem::take(&mut self.map_resources_refresh);
            let request = preview.and_then(|(snapshot, profile)| {
                if map_resources_refresh {
                    self.loader.preview_profile_reusing_base_revision(
                        self.generation,
                        self.directory.clone(),
                        self.name.clone(),
                        snapshot,
                        profile,
                    )
                } else {
                    self.loader.preview_profile(
                        self.generation,
                        self.directory.clone(),
                        self.name.clone(),
                        snapshot,
                        profile,
                    )
                }
            });
            if let Err(e) = request {
                self.loading = false;
                self.sprite_library_pending = false;
                self.error = Some(format!("{e:#}"));
            }
        }
        let started = Instant::now();
        if self.scene_preparing() {
            self.loading_ticks += 1;
            if let Some(last) = self.last_loading_tick.replace(started) {
                self.max_loading_gap_ms = self
                    .max_loading_gap_ms
                    .max(last.elapsed().as_secs_f64() * 1000.);
            }
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        for progress in self.loader.progress.try_iter() {
            if progress.generation == self.generation {
                self.stage = progress.stage;
            }
        }
        while !self.workbench.management.dragging() {
            let message = match self.loader.results.try_recv() {
                Ok(message) => message,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if self.loading {
                        self.loading = false;
                        self.create_save_path = None;
                        self.error = Some(
                            tr!(workspace.map_loader_ended_unexpectedly_restart_editor).into(),
                        );
                    }
                    break;
                }
            };
            if message.generation != self.generation {
                continue;
            }
            self.loading = false;
            if let Some(identity) = message.preview
                && self
                    .editor
                    .document()
                    .is_none_or(|doc| (doc.id, doc.state_id) != identity)
            {
                self.editor.refresh = true;
                continue;
            }
            let check_folder =
                message.preview.is_none() && !message.created && message.resources.is_none();
            self.publish_loaded_map(message);
            if check_folder && self.error.is_none() {
                self.discover_nearby(ctx, false);
            }
        }
        // A map result can be held back while the management canvas is being
        // dragged. Keep its completion queued until that map is published.
        while !self.loading {
            let message = match self.loader.sprite_results.try_recv() {
                Ok(message) => message,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.sprite_library_pending = false;
                    break;
                }
            };
            if message.generation != self.generation {
                continue;
            }
            let Some(scene) = self.scene.as_mut() else {
                continue;
            };
            if !Arc::ptr_eq(&scene.catalog, &message.catalog) {
                continue;
            }
            self.sprite_library_pending = false;
            let sprites = match message.result {
                Ok(sprites) if sprites.complete => sprites,
                Ok(_) => continue,
                Err(error) => {
                    self.error = Some(tr!(
                        workspace.could_not_prepare_full_asset_library,
                        error = error
                    ));
                    continue;
                }
            };
            if Arc::ptr_eq(&scene.sprites, &sprites) {
                continue;
            }
            scene.sprites = sprites;
            self.timings.sprite_library_ms = message.elapsed_ms;
            // Refresh only derived library/placement lookups. Never attach the
            // scene here: the document may have advanced since first paint.
            self.editor.cache(scene);
            log::info!(
                "Map {}: completed material library attached to the live editor in {:.1} ms",
                self.name,
                message.elapsed_ms
            );
        }
        self.max_poll_ms = self
            .max_poll_ms
            .max(started.elapsed().as_secs_f64() * 1000.);
    }
    /// Publish an already prepared scene through the same path used by UI loading.
    fn publish_loaded_map(&mut self, message: crate::map_loader::MapResult) {
        self.timings = message.timings;
        match message.result {
            Ok(scene) => {
                if !self.workbench.management.preserve_view
                    && self.scene.as_ref().is_some_and(|old| {
                        old.source.header.width != scene.source.header.width
                            || old.source.header.height != scene.source.header.height
                    })
                {
                    self.selected = None;
                    self.hover = None;
                    self.center = scene.bounds.center();
                    self.fit = true;
                }
                let visual_reused = self
                    .scene
                    .as_ref()
                    .is_some_and(|old| Arc::ptr_eq(&old.visual, &scene.visual));
                match message.gpu {
                    Some(Ok(gpu)) => {
                        // Rebind when atlases/instances change. Mission-only
                        // edits retain the same GPU and its viewport target.
                        if self.gpu.as_ref().is_none_or(|old| !Arc::ptr_eq(old, &gpu)) {
                            self.target = None;
                        }
                        self.gpu = Some(gpu);
                    }
                    Some(Err(e)) => {
                        self.sprite_library_pending = false;
                        self.error = Some(tr!(
                            workspace.terrain_upload_failed_original_source_still,
                            e = format!("{:#}", e)
                        ));
                        return;
                    }
                    None => {
                        self.target = None;
                        self.gpu = None;
                    }
                }
                if message.preview.is_none() {
                    self.editor.attach(&scene);
                    if !message.created
                        && let Some(input) = &scene.source.input
                    {
                        self.workbench.home.remember(input.clone());
                    }
                    let recipe =
                        ra2_map_document::random_map::RandomMapOptions::from_source(&scene.source);
                    if message.created {
                        self.editor.mark_new();
                        let auto_saved = if let Some(path) = self.create_save_path.take() {
                            self.editor.save_to(path);
                            true
                        } else {
                            false
                        };
                        if !auto_saved && let Some(recipe) = &recipe {
                            self.editor.status = tr!(
                                workspace.random_map_generated_seed_ctrl_s,
                                arg0 = recipe.terrain.seed
                            );
                        }
                    }
                    if let Some(recipe) = recipe {
                        self.workbench.random_dialog.previous = Some(recipe.clone());
                        self.workbench.random_options = recipe;
                    }
                    self.center = scene.bounds.center();
                    self.fit = true;
                } else {
                    self.editor.clear_completed_feedback();
                    self.editor
                        .update_resource_profile(Some(scene.revision.id()));
                    if !visual_reused {
                        self.editor.cache(&scene);
                    }
                }
                self.editor.sync_ice_tool(&scene);
                self.editor.finish_structural_refresh();
                self.workbench.management.preserve_view = false;
                self.workbench.management.published_shift = [0, 0];
                self.workbench
                    .overview_scene_changed(self.scene.as_ref(), &scene);
                self.preview_directory = message.directory;
                self.preview_resources = message.resources;
                self.sprite_library_pending =
                    scene.resolved_terrain().is_some() && !scene.sprites.complete;
                self.scene = Some(scene);
            }
            Err(e) => {
                self.sprite_library_pending = false;
                self.create_save_path = None;
                self.error = Some(format!("{e:#}"));
            }
        }
    }
    pub(crate) fn workspace_canvas(
        &mut self,
        ui: &mut egui::Ui,
        state: Option<&egui_wgpu::RenderState>,
    ) {
        self.canvas_inner(ui, state);
    }

    fn leave(&mut self, action: Leave, ctx: &egui::Context) {
        if self.resource_committing {
            return;
        }
        match action {
            Leave::Open(directory, input) => self.open_input_now(directory, input),
            Leave::New(directory, options, save_path) => {
                let name = save_path.as_ref().map_or_else(
                    || "Untitled.yrm".to_owned(),
                    |path| path.display().to_string(),
                );
                self.create_save_path = save_path;
                self.load_now(directory, name, Some(*options), None)
            }
            Leave::Close => {
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Leave::Restore(path) => {
                let _ = self.editor.io.send(crate::editor_io::Job::Restore(path));
            }
        }
    }
    fn has_unsaved_work(&self) -> bool {
        self.editor.dirty() || self.editor.saving || self.editor.sketch.dirty()
    }

    pub fn dialogs(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() {
            return;
        }
        use crate::ui_theme as theme;

        let mut choice = 0;
        let sketch_dirty = self.editor.sketch.dirty();
        let (title, explanation) = if !sketch_dirty {
            (
                tr!(workspace.unsaved_map_changes),
                tr!(workspace.discarding_lose_edits_since_last_save),
            )
        } else if self.editor.dirty() || self.editor.saving {
            (
                tr!(terrain.sketch_both_dirty),
                tr!(terrain.sketch_both_hint),
            )
        } else {
            (tr!(terrain.sketch_dirty), tr!(terrain.sketch_unsaved_hint))
        };
        let modal = theme::modal(ctx, "unsaved-map", |ui| {
            egui::Frame::new().inner_margin(8).show(ui, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.).clamp(1., 416.));
                ui.horizontal_top(|ui| {
                    let (icon, _) =
                        ui.allocate_exact_size(egui::vec2(36., 36.), egui::Sense::hover());
                    let center = icon.center();
                    ui.painter()
                        .circle_filled(center, 18., theme::WARNING.gamma_multiply(0.16));
                    ui.painter().line_segment(
                        [center + egui::vec2(0., -7.), center + egui::vec2(0., 2.)],
                        egui::Stroke::new(2.5, theme::WARNING),
                    );
                    ui.painter()
                        .circle_filled(center + egui::vec2(0., 7.), 1.5, theme::WARNING);
                    ui.add_space(4.);
                    ui.vertical(|ui| {
                        ui.add(
                            egui::Label::new(egui::RichText::new(title).size(19.).strong()).wrap(),
                        );
                        ui.add(
                            egui::Label::new(egui::RichText::new(explanation).color(theme::MUTED))
                                .wrap(),
                        );
                    });
                });
                if sketch_dirty && let Some(message) = self.editor.sketch.error_message() {
                    ui.colored_label(crate::ui_theme::ERROR, message);
                }
                if self.editor.saving || (!sketch_dirty && !self.editor.status.is_empty()) {
                    ui.add_space(8.);
                    egui::Frame::new()
                        .fill(theme::BACKGROUND)
                        .corner_radius(5)
                        .inner_margin(8)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            egui::ScrollArea::vertical().max_height(64.).show(ui, |ui| {
                                ui.horizontal_top(|ui| {
                                    if self.editor.saving {
                                        ui.spinner();
                                    }
                                    ui.add(egui::Label::new(&self.editor.status).wrap());
                                });
                            });
                        });
                }
                ui.add_space(12.);
                ui.separator();
                ui.add_space(6.);
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 34.),
                    egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(true),
                    |ui| {
                        let save = theme::primary(tr!(workspace.save_continue))
                            .min_size(egui::vec2(110., 34.));
                        if ui.add_enabled(!self.editor.saving, save).clicked() {
                            choice = 1;
                        }
                        if ui
                            .add(
                                egui::Button::new(tr!(common.cancel))
                                    .min_size(egui::vec2(68., 34.)),
                            )
                            .clicked()
                        {
                            choice = 3;
                        }
                        let discard = egui::Button::new(
                            egui::RichText::new(tr!(workspace.discard_changes))
                                .color(ui.visuals().error_fg_color),
                        )
                        .min_size(egui::vec2(96., 34.));
                        if ui.add_enabled(!self.editor.saving, discard).clicked() {
                            choice = 2;
                        }
                    },
                );
            });
        });
        if modal.should_close() {
            choice = 3;
        }
        match choice {
            1 => {
                if sketch_dirty {
                    self.editor.save_sketch(false);
                    // A cancelled picker or failed write must keep both documents open.
                    if self.editor.sketch.dirty() {
                        return;
                    }
                }
                if self.editor.dirty() {
                    self.editor.save(false);
                    self.leave_after_save = self.editor.saving;
                } else if let Some(action) = self.pending.take() {
                    self.leave(action, ctx);
                }
            }
            2 => {
                self.editor.discard_recovery();
                if let Some(action) = self.pending.take() {
                    self.leave(action, ctx);
                }
            }
            3 => {
                self.pending = None;
                self.leave_after_save = false;
            }
            _ => {}
        }
    }
    #[cfg(feature = "smoke-test")]
    pub fn smoke(
        &mut self,
        ctx: &egui::Context,
        state: &egui_wgpu::RenderState,
        output: &Path,
    ) -> Option<Result<()>> {
        if self.started.elapsed() > Duration::from_secs(90) {
            return Some(Err(anyhow::anyhow!("P1 烟测超时")));
        }
        if let Some(error) = &self.error {
            return Some(Err(anyhow::anyhow!(error.clone())));
        }
        if !self.loading
            && self
                .scene
                .as_ref()
                .is_some_and(|scene| scene.images.is_empty())
        {
            return Some(Err(anyhow::anyhow!(
                "没有可显示的地形：P1 烟测需要地图环境对应的完整资源"
            )));
        }
        if self
            .scene
            .as_ref()
            .is_some_and(|scene| scene.resolved_terrain().is_some() && !scene.sprites.complete)
        {
            ctx.request_repaint_after(Duration::from_millis(16));
            return None;
        }
        if !self.loading
            && self
                .gpu
                .as_ref()
                .is_some_and(|gpu| gpu.paints.load(Ordering::Relaxed) >= 2)
            && self.smoke_loads.is_empty()
        {
            // Exercise a real reload in the same process: this must reuse the
            // pipelines and continue servicing UI frames during preparation.
            let sample = self.load_sample();
            self.open(self.directory.clone(), self.name.clone());
            self.smoke_loads.push(sample);
            return None;
        }
        let (Some(scene), Some(gpu)) = (&self.scene, &self.gpu) else {
            ctx.request_repaint_after(Duration::from_millis(16));
            return None;
        };
        if !self.verified {
            if self.smoke_loads.is_empty() {
                ctx.request_repaint_after(Duration::from_millis(16));
                return None;
            }
            self.smoke_loads.push(self.load_sample());
            let result = (|| -> Result<()> {
                std::fs::create_dir_all(output)?;
                let checks = gpu.verify(&state.device, &state.queue, scene, output)?;
                let shared_scene = gpu.verify_scene(&state.device, &state.queue, scene, output)?;
                let copy = output.join(format!(
                    "roundtrip-{}-{}.map",
                    std::process::id(),
                    self.generation
                ));
                scene.source.export_new(&copy)?;
                let exported = std::fs::read(&copy)?;
                ensure!(exported == scene.source.bytes(), "原文往返不一致");
                let (reopened, _) = crate::map::SourceMap::parse(
                    "roundtrip.map".into(),
                    copy.display().to_string(),
                    exported,
                )?;
                ensure!(
                    reopened.header.width == scene.source.header.width
                        && reopened.header.height == scene.source.header.height,
                    "重开地图头不一致"
                );
                let info = state.adapter.get_info();
                ensure!(self.timings.pipelines_reused, "重复加载未复用 GPU 管线");
                let report = serde_json::json!({"phase":"P1","passed":false,"map":scene.source.name,"source":scene.source.origin,"source_bytes":scene.source.bytes().len(),"roundtrip_file":copy,"roundtrip_bytes_equal":true,"reopen":true,"cells":scene.cells.len(),"tile_images":scene.images.len(),"load_ms":scene.elapsed_ms,"diagnostics":scene.diagnostics,"terrain":checks,"shared_scene":shared_scene,"gpu":{"name":info.name,"backend":format!("{:?}",info.backend)},"device_owner":"eframe","loading":self.smoke_loads,"gpu_preparation_thread":"map-loader","terrain_texture_writes_per_load":2,"scene_atlas_texture_writes_per_page":3});
                std::fs::write(
                    output.join("report.json"),
                    serde_json::to_vec_pretty(&report)?,
                )?;
                Ok(())
            })();
            if let Err(error) = result {
                return Some(Err(error));
            }
            self.verified = true;
        }
        if gpu.paints.load(Ordering::Relaxed) >= 2 && !self.screenshot_requested {
            self.screenshot_requested = true;
            crate::screen_capture::request(ctx);
        }
        let capture = crate::screen_capture::take(ctx);
        if let Some(image) = capture {
            return Some((|| -> Result<()> {
                let bytes: Vec<_> = image.pixels().iter().flat_map(|c| c.to_array()).collect();
                image::save_buffer(
                    output.join("window.png"),
                    &bytes,
                    image.resolution()[0] as u32,
                    image.resolution()[1] as u32,
                    image::ColorType::Rgba8,
                )?;
                let path = output.join("report.json");
                let mut report: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&path)?).context("读取烟测报告")?;
                report["passed"] = true.into();
                report["ui_callback_draws"] = gpu.paints.load(Ordering::Relaxed).into();
                report["window_capture"] = serde_json::json!(image.resolution());
                std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
                println!("P1 smoke passed: {}", output.display());
                Ok(())
            })());
        }
        ctx.request_repaint_after(Duration::from_millis(16));
        None
    }
    #[cfg(feature = "smoke-test")]
    fn load_sample(&self) -> serde_json::Value {
        serde_json::json!({"generation":self.generation,"timings":self.timings,"scene_refresh":self.scene.as_ref().map(|scene|&scene.refresh_metrics),"ui_logic_ticks_while_loading":self.loading_ticks,"ui_frames_while_loading":self.loading_ui_frames,"max_ui_tick_gap_ms":self.max_loading_gap_ms,"max_ui_poll_ms":self.max_poll_ms})
    }

    fn scene_preparing(&self) -> bool {
        self.loading || self.sprite_library_pending
    }
}

#[cfg(test)]
pub(crate) mod test_support;
