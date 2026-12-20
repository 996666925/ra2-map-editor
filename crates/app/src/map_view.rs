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
#[cfg(test)]
mod layout_tests;
mod map_management;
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
        if self.editor.dirty() || self.editor.saving {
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
        if map_resources_only {
            self.loader.invalidate_map_resources();
            self.map_resources_refresh = true;
        } else {
            self.loader.invalidate_resources();
            self.map_resources_refresh = false;
        }
        self.directory = directory.clone();
        self.editor.set_directory(directory);
        self.editor.require_structural_refresh();
        self.editor.refresh = true;
        self.status = tr!(workspace.refreshing_assets_map_edits_history_retained).into();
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
        if self.editor.dirty() || self.editor.saving {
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
        self.workbench.flat_view.invalidate();
        self.workbench.size_guide.invalidate();
        self.workbench.canvas_pan = false;
        self.workbench.cancel_secondary = false;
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
            self.workbench.canvas_pan = false;
            self.workbench.mission.base.cancel_drag();
        }
        if let Some((base, meta, path)) = self.editor.restored.take() {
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
            && (self.editor.dirty() || self.editor.saving)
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
                self.name = path.display().to_string();
            }
            if self.leave_after_save && !self.editor.dirty() {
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
            self.publish_loaded_map(message);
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

    pub(crate) fn start_screen(&mut self, ui: &mut egui::Ui, directory: &str) {
        use crate::ui_theme as theme;
        if self.loading {
            self.loading_ui_frames += 1;
        }
        let rect = ui.available_rect_before_wrap();
        let width = rect.width().min(300.);
        let height = if self.loading { 76. } else { 184. };
        egui::ScrollArea::vertical()
            .id_salt("empty-map")
            .show(ui, |ui| {
                ui.add_space(((rect.height() - height) * 0.5).max(0.));
                ui.vertical_centered(|ui| {
                    if self.loading {
                        ui.spinner();
                        ui.strong(tr!(workspace.preparing_map));
                        ui.label(egui::RichText::new(self.stage_label()).color(theme::MUTED));
                        return;
                    }
                    if let Some(error) = &self.error {
                        ui.colored_label(ui.visuals().error_fg_color, tr!(common.loading_failed))
                            .on_hover_text(error);
                    }
                    let mut action = |title: &str, shortcut: &str| {
                        ui.add_sized(
                            [width, 32.],
                            egui::Button::new(title).shortcut_text(shortcut),
                        )
                        .accessible_name(title)
                        .clicked()
                    };
                    if action(tr!(workspace.new_map), "Ctrl+N") {
                        self.show_new_map();
                    }
                    if action(tr!(workspace.open_map), "Ctrl+O") {
                        self.pick_map(directory);
                    }
                    if action(tr!(common.new_random_map), "") {
                        self.show_random_map();
                    }
                    if action(tr!(workspace.choose_assets_map), "") {
                        self.show_project_settings();
                    }
                    ui.add_space(4.);
                    ui.label(
                        egui::RichText::new(tr!(workspace.also_drop_map_yrm_file_into))
                            .size(12.)
                            .color(theme::MUTED),
                    );
                });
            });
    }

    fn canvas_inner(&mut self, ui: &mut egui::Ui, state: Option<&egui_wgpu::RenderState>) {
        use crate::ui_theme as theme;
        let Some(scene) = &self.scene else {
            return;
        };
        if self.scene_preparing() {
            self.loading_ui_frames += 1;
        }
        let editing = ui.is_enabled() && !self.editing_blocked();
        if editing {
            self.editor.shortcuts(ui.ctx(), scene);
        }
        let flat_supported = matches!(
            self.editor.tool,
            crate::editing::Tool::Select
                | crate::editing::Tool::Terrain
                | crate::editing::Tool::Pick
                | crate::editing::Tool::Tunnel
        ) && !self.workbench.management.open
            && !self.workbench.mission.open
            && !self.workbench.mission.picking();
        if self.editor.flat_view && !flat_supported {
            crate::flat_view::set_enabled(&mut self.editor, scene, &mut self.center, false);
        }
        let mut flat = self.editor.flat_view;
        let mut framework = self.editor.framework;
        let mut start_management = false;
        let mut start_layout_editor = false;
        let loading_stage = self.loading.then(|| self.stage_label());
        egui::Frame::new()
            .fill(theme::PANEL)
            .inner_margin(egui::Margin::symmetric(6, 2))
            .show(ui, |ui| {
                theme::toolbar_style(ui);
                let toolbar_width = ui.available_width();
                egui::ScrollArea::horizontal()
                    .id_salt("map-canvas-header-scroll")
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.set_width(toolbar_width);
                        ui.horizontal(|ui| {
                            if self.workbench.management.open {
                                self.workbench.management.toolbar(ui);
                            } else {
                                start_management = ui
                                    .add_enabled(
                                        editing && !self.loading && !self.editor.gesture_active(),
                                        egui::Button::new(tr!(common.multiple_maps)),
                                    )
                                    .clicked();
                                ui.separator();
                                ui.add_enabled_ui(editing && !self.editor.gesture_active(), |ui| {
                                    if ui
                                        .toggle_value(&mut framework, tr!(workspace.framework))
                                        .on_hover_text(tr!(
                                            workspace.ctrl_f_framework_view_simplifies_cliffs
                                        ))
                                        .changed()
                                        && framework
                                    {
                                        flat = false;
                                    }
                                    if ui
                                        .toggle_value(&mut flat, tr!(workspace.value_2d_terrain))
                                        .on_hover_text(tr!(
                                            workspace.f2_flatten_terrain_align_cliffs_disables
                                        ))
                                        .changed()
                                        && flat
                                    {
                                        framework = false;
                                    }
                                    start_layout_editor = ui
                                        .add_enabled(
                                            !self.loading,
                                            egui::Button::new(tr!(workspace.map_interface)),
                                        )
                                        .on_hover_text(tr!(
                                            workspace.edit_map_game_interface_components
                                        ))
                                        .clicked();
                                });
                            }
                            if ui.available_width() > 240. {
                                ui.add_sized(
                                    [ui.available_width() - 195., 20.],
                                    egui::Label::new(
                                        egui::RichText::new(if scene.source.title.is_empty() {
                                            tr!(workspace.map_view)
                                        } else {
                                            &scene.source.title
                                        })
                                        .size(12.)
                                        .color(theme::MUTED),
                                    )
                                    .truncate(),
                                );
                            }
                            ui.allocate_ui_with_layout(
                                egui::vec2(
                                    ui.available_width().max(160.),
                                    ui.spacing().interact_size.y,
                                ),
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button(tr!(workspace.fit_map)).clicked() {
                                        self.fit = true;
                                    }
                                    if ui.button("1:1").clicked() {
                                        self.zoom = 1. / ui.ctx().pixels_per_point();
                                        self.fit = false;
                                    }
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{:.0}%",
                                            self.zoom * ui.ctx().pixels_per_point() * 100.
                                        ))
                                        .monospace()
                                        .size(11.)
                                        .color(theme::MUTED),
                                    );
                                    if let Some(stage) = loading_stage
                                        && !self.workbench.management.open
                                    {
                                        ui.spinner().on_hover_text(stage);
                                        if ui.available_width() > 180. {
                                            ui.label(stage);
                                        }
                                    }
                                },
                            );
                        });
                    });
            });
        if start_management
            && let Some(doc) = self.editor.document()
            && let Err(error) = self.workbench.management.prepare(doc, self.name.clone())
        {
            self.status = format!("{error:#}");
        }
        if start_layout_editor
            && self.editor.check_property_draft()
            && let Some(doc) = self.editor.document()
        {
            self.workbench.map_settings.enter_layout_workspace(doc);
        }
        if scene.images.is_empty() {
            ui.centered_and_justified(|ui| {
                ui.label(tr!(workspace.no_terrain_preview_available_check));
            });
            return;
        }
        if self.workbench.management.presenting_layers() {
            flat = false;
            framework = false;
        }
        let (rect, response) = ui.allocate_exact_size(
            ui.available_size().max(egui::vec2(1., 1.)),
            egui::Sense::click_and_drag(),
        );
        self.workbench.canvas_extent = Some(rect.size());
        self.workbench.canvas_rect = Some(rect);
        let keyboard = ui.is_enabled()
            && (editing || self.workbench.management.open)
            && !ui.ctx().text_edit_focused()
            && !crate::form_edit::popup_open(ui.ctx());
        if keyboard
            && !self.workbench.management.open
            && !self.editor.gesture_active()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::F))
        {
            framework = !framework;
            if framework {
                flat = false;
            }
        }
        if keyboard
            && !self.workbench.management.open
            && !self.editor.gesture_active()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F2))
        {
            flat = !flat;
            if flat {
                framework = false;
            }
        }
        if framework {
            flat = false;
        }
        if flat && !flat_supported {
            self.editor.activate_tool(crate::editing::Tool::Terrain);
        }
        presentation::set_mode(&mut self.editor, scene, &mut self.center, flat, framework);
        self.workbench.flat_view.prepare(scene);
        let map_bounds = if self.workbench.management.presenting_layers() {
            self.workbench
                .management
                .world_bounds()
                .translate(self.workbench.management.presentation_shift())
                .union(scene.bounds.translate(
                    -map_management::translation(self.workbench.management.published_shift)
                        + self.workbench.management.presentation_shift(),
                ))
        } else if self.editor.flat_view {
            self.workbench.flat_view.bounds
        } else {
            scene.bounds
        };
        if keyboard && (response.hovered() || response.has_focus()) {
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Home) {
                    self.fit = true;
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::Num1) {
                    self.zoom = 1. / ui.ctx().pixels_per_point();
                    self.fit = false;
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::F) {
                    let at = self
                        .editor
                        .selected
                        .and_then(|id| self.editor.records().get(&id))
                        .and_then(|r| r.cell());
                    let cell = at
                        .and_then(|at| scene.cells.iter().find(|c| [c.rx, c.ry] == at))
                        .or_else(|| self.selected.and_then(|n| scene.cells.get(n)));
                    if let Some(c) = cell {
                        self.center = ra2_map_scene::radar::current_cell_position(
                            scene,
                            self.editor.document(),
                            [c.rx, c.ry],
                            self.editor.flat_view,
                        )
                        .unwrap_or(self.center);
                        self.fit = false;
                    }
                }
            });
        }
        let (
            primary_press,
            primary_down,
            primary_release,
            secondary_press,
            secondary_release,
            space,
        ) = ui.input(|i| {
            (
                i.pointer.button_pressed(egui::PointerButton::Primary),
                i.pointer.button_down(egui::PointerButton::Primary),
                i.pointer.button_released(egui::PointerButton::Primary),
                i.pointer.button_pressed(egui::PointerButton::Secondary),
                i.pointer.button_released(egui::PointerButton::Secondary),
                i.key_down(egui::Key::Space),
            )
        });
        if primary_press && response.contains_pointer() {
            response.request_focus();
            if keyboard && space && !self.editor.gesture_active() {
                self.workbench.canvas_pan = true;
            }
        }
        let panning = self.workbench.canvas_pan;
        if secondary_press
            && response.contains_pointer()
            && editing
            && (self.editor.gesture_active()
                || matches!(
                    self.editor.tool,
                    crate::editing::Tool::Paste
                        | crate::editing::Tool::RegionMove
                        | crate::editing::Tool::Clone
                        | crate::editing::Tool::Move
                        | crate::editing::Tool::Place
                        | crate::editing::Tool::Pick
                        | crate::editing::Tool::Tunnel
                ))
        {
            self.editor.cancel_operation(scene);
            self.workbench.cancel_secondary = true;
        }
        if self.fit {
            let camera = crate::camera::MapCamera::fit(map_bounds, rect.size());
            self.center = camera.center;
            self.zoom = camera.zoom;
            self.fit = false;
        }
        if response.dragged_by(egui::PointerButton::Middle)
            || response.dragged_by(egui::PointerButton::Secondary)
            || panning && response.dragged_by(egui::PointerButton::Primary)
        {
            self.center -= response.drag_delta() / self.zoom;
        }
        if response.hovered() {
            let delta = ui.input(|i| {
                if i.modifiers.ctrl || i.modifiers.command {
                    // egui consumes Ctrl+wheel as a zoom gesture rather than
                    // exposing it through smooth_scroll_delta.
                    i.events
                        .iter()
                        .filter_map(|event| {
                            if let egui::Event::MouseWheel { unit, delta, .. } = event {
                                Some(
                                    delta.y
                                        * match unit {
                                            egui::MouseWheelUnit::Point => 1.,
                                            egui::MouseWheelUnit::Line => 50.,
                                            egui::MouseWheelUnit::Page => rect.height(),
                                        },
                                )
                            } else {
                                None
                            }
                        })
                        .sum()
                } else {
                    i.smooth_scroll_delta.y
                }
            });
            let next = (self.zoom * (delta * 0.003).exp()).clamp(0.01, 8.);
            if let Some(pointer) = response.hover_pos() {
                let mut camera = crate::camera::MapCamera {
                    center: self.center,
                    zoom: self.zoom,
                };
                camera.zoom_at(rect, pointer, next);
                self.center = camera.center;
            }
            self.zoom = next;
        }
        let camera = crate::camera::MapCamera {
            center: self.center,
            zoom: self.zoom,
        };
        let world =
            camera
                .world_rect(rect)
                .translate(if self.workbench.management.presenting_layers() {
                    map_management::translation(self.workbench.management.published_shift)
                        - self.workbench.management.presentation_shift()
                } else {
                    egui::Vec2::ZERO
                });
        let size = [
            (rect.width() * ui.ctx().pixels_per_point()).round().max(1.) as u32,
            (rect.height() * ui.ctx().pixels_per_point())
                .round()
                .max(1.) as u32,
        ];
        if self.workbench.management.presenting_layers() {
            if let Some(state) = state {
                self.workbench.management.bind_gpu(state);
                if let Err(error) = self
                    .workbench
                    .management
                    .poll_layers(ui.ctx(), &self.directory)
                {
                    self.status = format!("{error:#}");
                }
            }
            if self.workbench.management.open {
                self.workbench
                    .management
                    .canvas(ui, scene, rect, &response, &camera, panning);
            }
            if self.workbench.management.draw_layers(
                &ui.painter().with_clip_rect(rect),
                rect,
                &camera,
                size,
                self.editor.view_options(),
            ) {
                // Draw the guide over the resident layers without handling input twice.
                if self.workbench.management.open {
                    self.workbench.management.outline(
                        &ui.painter().with_clip_rect(rect),
                        rect,
                        &camera,
                    );
                }
                if primary_release || !primary_down {
                    self.workbench.canvas_pan = false;
                }
                return;
            }
        }
        let mut terrain_slot = None;
        if self.editor.flat_view {
            self.workbench.flat_view.draw(
                &ui.painter().with_clip_rect(rect),
                scene,
                &self.editor,
                rect,
                &camera,
            );
        } else if let (Some(gpu), Some(state)) = (&self.gpu, state) {
            if self.target.as_ref().is_none_or(|t| t.size != size) {
                self.target = Some(gpu.target(&state.device, size));
            }
            let target = self.target.as_ref().unwrap();
            if self.workbench.management.presenting_layers() {
                ui.painter().add(gpu.callback(
                    rect,
                    target.clone(),
                    world,
                    self.editor.view_options(),
                ));
            } else {
                // Keep the shared terrain/depth pass beneath the preview guides,
                // while using the cut geometry from this frame's pointer sample.
                terrain_slot = Some((ui.painter().add(egui::Shape::Noop), gpu, state, target));
            }
        }
        if self.workbench.management.presenting_layers() {
            if self.workbench.management.open {
                self.workbench.management.outline(
                    &ui.painter().with_clip_rect(rect),
                    rect,
                    &camera,
                );
            }
            if primary_release || !primary_down {
                self.workbench.canvas_pan = false;
            }
            return;
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(if panning {
                egui::CursorIcon::Grabbing
            } else if space && keyboard {
                egui::CursorIcon::Grab
            } else if self.editor.tool == crate::editing::Tool::Select {
                egui::CursorIcon::Default
            } else {
                egui::CursorIcon::Crosshair
            });
        }
        let continuing_drag = editing
            && !panning
            && self.editor.tracks_projected_drag()
            && !primary_press
            && (primary_down || primary_release);
        let drag_pos = continuing_drag
            .then(|| ui.input(|i| i.pointer.interact_pos()))
            .flatten()
            .filter(|&pos| !self.editor.fill_brushing() || rect.contains(pos));
        let mut pick = |p| {
            let world = camera.world_point(rect, p);
            if self.editor.flat_view {
                self.workbench.flat_view.pick(world)
            } else if let Some(at) = self.editor.flatten_hover(scene, world) {
                self.workbench.flat_view.prepare(scene);
                self.workbench.flat_view.cell_index(at)
            } else {
                scene.pick(world)
            }
        };
        self.hover = response.hover_pos().and_then(&mut pick);
        let drag_hit = if response.hover_pos().is_some() {
            self.hover
        } else {
            drag_pos.and_then(pick)
        };
        let cliff_polyline = self.editor.cliff_polyline_selected();
        let projected_cliff_start = cliff_polyline && !self.editor.gesture_active();
        // Keep the projection plane fixed for off-map cliff vertices so
        // returning to the first point still closes a draft over uneven land.
        if let Some(index) = drag_hit
            && (!cliff_polyline || projected_cliff_start)
            && (continuing_drag || primary_press && response.contains_pointer())
        {
            self.workbench.drag_level = scene.cells[index].z;
        }
        if response.clicked() && !panning {
            self.selected = self.hover;
        }
        let painter = ui.painter().with_clip_rect(rect);
        if self.editor.map_boundaries {
            self.workbench
                .size_guide
                .draw(&painter, scene, self.editor.flat_view, rect, &camera);
        }
        let at = self.hover.map(|i| [scene.cells[i].rx, scene.cells[i].ry]);
        // Ongoing gestures and cliff polyline starts also accept points on
        // empty canvas. Picking for selection still uses actual terrain.
        let drag_at = drag_hit.map(|i| [scene.cells[i].rx, scene.cells[i].ry]);
        let pointer_at = drag_at.or_else(|| {
            let draft_pos = (editing
                && !panning
                && (projected_cliff_start || self.editor.tracks_projected_hover()))
            .then(|| response.hover_pos())
            .flatten();
            let mut world = camera.world_point(rect, drag_pos.or(draft_pos)?);
            if !self.editor.flat_view {
                let level = if projected_cliff_start {
                    let flat = self.editor.projected_drag_cell(world)?;
                    self.editor.cliff_polyline_reference_level(scene, flat)
                } else {
                    self.workbench.drag_level
                };
                world.y += f32::from(level as i8) * vera20k_core::map::terrain::HEIGHT_STEP;
                if projected_cliff_start && primary_press && response.contains_pointer() {
                    self.workbench.drag_level = level;
                }
            }
            self.editor.projected_drag_cell(world)
        });
        self.editor.brush_modifiers(ui.input(|i| i.modifiers));
        if keyboard
            && !panning
            && response.hovered()
            && !self.editor.gesture_active()
            && self.editor.tool == crate::editing::Tool::Terrain
            && self.editor.terrain_mode == ra2_map_scene::terrain_tools::TerrainMode::Flatten
            && let Some(at) = at
        {
            let direction = ui.input_mut(|i| {
                if i.modifiers.ctrl || i.modifiers.command || i.modifiers.alt {
                    return 0;
                }
                let mods = i.modifiers;
                i8::from(i.consume_key(mods, egui::Key::ArrowUp))
                    - i8::from(i.consume_key(mods, egui::Key::ArrowDown))
            });
            if direction != 0 {
                self.editor.nudge_flatten_height(scene, at, direction > 0);
            }
        }
        let cut_preview = &mut self.cut_preview;
        let mut draw_terrain_preview =
            |editor: &mut crate::editing::Editor, labels: &mut crate::editing::MarkerLabels| {
                if let Some((slot, gpu, state, target)) = terrain_slot {
                    let patch = if let Some(plan) = editor.cut_terrain_preview(scene, pointer_at) {
                        if cut_preview.as_ref().is_none_or(|cached| {
                            cached.plan.as_ptr() != Arc::as_ptr(&plan)
                                || cached.target.as_ptr() != Arc::as_ptr(target)
                        }) {
                            *cut_preview = scene
                                .visual
                                .terrain_preview(&scene.palette, &plan.edits)
                                .and_then(|preview| {
                                    gpu.prepare_terrain_preview(
                                        &state.device,
                                        &state.queue,
                                        target,
                                        preview,
                                    )
                                    .ok()
                                })
                                .map(|gpu| CutPreview {
                                    plan: Arc::downgrade(&plan),
                                    target: Arc::downgrade(target),
                                    gpu,
                                });
                        }
                        cut_preview.as_ref().map(|cached| cached.gpu.clone())
                    } else {
                        if !editor.gesture_active() {
                            *cut_preview = None;
                        }
                        None
                    };
                    let replaced = patch.is_some();
                    painter.set(
                        slot,
                        gpu.preview_callback(
                            rect,
                            target.clone(),
                            world,
                            editor.view_options(),
                            patch,
                        ),
                    );
                    if replaced {
                        editor.draw_terrain_preview(
                            &painter, scene, labels, &camera, pointer_at, true,
                        );
                        return;
                    }
                }
                editor.draw_terrain_preview(&painter, scene, labels, &camera, pointer_at, false);
            };
        // These guides need the press or drag sample from the current frame.
        let preview_after_pointer = self.editor.tool == crate::editing::Tool::Erase
            || self.editor.rectangular_plateau_cut_selected()
            || self.editor.fill_brushing()
            || (self.editor.tool == crate::editing::Tool::Terrain
                && matches!(
                    self.editor.terrain_mode,
                    ra2_map_scene::terrain_tools::TerrainMode::ShoreRepair
                        | ra2_map_scene::terrain_tools::TerrainMode::CliffRepair
                ));
        let mut labels = crate::editing::MarkerLabels::new(rect);
        if self.editor.flat_view {
            if !preview_after_pointer {
                draw_terrain_preview(&mut self.editor, &mut labels);
            }
            let tunnels = self
                .editor
                .prepare_tunnels(&painter, scene, &mut labels, &camera);
            for &cell in self.editor.feedback() {
                painter.add(egui::Shape::closed_line(
                    crate::flat_view::points(cell, rect, &camera).to_vec(),
                    egui::Stroke::new(1., egui::Color32::LIGHT_GREEN),
                ));
            }
            if editing && !panning && !self.workbench.cancel_secondary {
                self.editor.pointer(
                    scene,
                    pointer_at,
                    primary_press && response.contains_pointer(),
                    primary_down,
                    primary_release,
                    None,
                );
            }
            if preview_after_pointer {
                draw_terrain_preview(&mut self.editor, &mut labels);
            }
            for (index, color) in [
                (self.hover, egui::Color32::YELLOW),
                (self.selected, egui::Color32::LIGHT_BLUE),
            ] {
                if let Some(c) = index.and_then(|i| scene.cells.get(i)) {
                    painter.add(egui::Shape::closed_line(
                        crate::flat_view::points([c.rx, c.ry], rect, &camera).to_vec(),
                        egui::Stroke::new(2., color),
                    ));
                }
            }
            if let Some(at) = at
                && let Some(doc) = self.editor.document()
            {
                let v = ra2_map_scene::terrain_tools::value(doc, scene, at);
                if let Some(hint) = crate::editing::MarkerLabels::caption(
                    &painter,
                    rect.shrink(10.),
                    egui::Align2::LEFT_BOTTOM,
                    &tr!(
                        workspace.value_2d_height_template,
                        arg0 = at[0],
                        arg1 = at[1],
                        arg2 = v.level as i8,
                        arg3 = scene
                            .palette
                            .raw_ids
                            .get(&v.tile)
                            .copied()
                            .map_or(v.tile, i32::from),
                        arg4 = v.sub
                    ),
                    egui::Color32::LIGHT_BLUE,
                ) {
                    labels.reserve(hint);
                }
            }
            tunnels.paint(&painter, &mut labels);
            if primary_release || !primary_down {
                self.workbench.canvas_pan = false;
            }
            if secondary_release {
                self.workbench.cancel_secondary = false;
            }
            return;
        }
        if !preview_after_pointer {
            draw_terrain_preview(&mut self.editor, &mut labels);
        }
        let tunnels = self
            .editor
            .prepare_tunnels(&painter, scene, &mut labels, &camera);
        self.workbench
            .mission
            .base
            .prepare(&self.editor, &mut labels, &camera);
        let tasks = self
            .workbench
            .task_overlay
            .prepare(&self.editor, &mut labels, &camera);
        labels.begin_guides(&painter);
        let marker =
            self.editor
                .draw_markers(&painter, scene, &mut labels, &camera, response.hover_pos());
        let selecting_marker = self.editor.tool == crate::editing::Tool::Select && marker.is_some();
        if selecting_marker && editing && !panning && !space {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let task_hit = tasks.draw(&painter, &mut labels, response.hover_pos());
        tunnels.paint(&painter, &mut labels);
        if let Some(mark) = task_hit {
            response.clone().on_hover_ui_at_pointer(|ui| {
                ui.strong(&mark.description);
                ui.weak(tr!(workspace.ctrl_click_mission_marker_edit_trigger));
            });
        }
        let task_navigation = !self.workbench.mission.picking()
            && editing
            && !self.editor.gesture_active()
            && task_hit.is_some()
            && response.contains_pointer()
            && ui.input(|i| i.modifiers.ctrl);
        if task_navigation && !panning {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if task_navigation
            && ui.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary))
            && let Some(mark) = task_hit
        {
            let (kind, id) = mark.target();
            self.workbench
                .mission
                .open_map_logic(&self.editor, kind, id);
        }
        let (press, down, release) = (primary_press, primary_down, primary_release);
        let parameter_pick = self.workbench.mission.picking();
        self.workbench.mission.base.canvas(
            &painter,
            &mut self.editor,
            scene,
            &mut labels,
            &camera,
            response.hover_pos(),
            at,
            press && response.contains_pointer(),
            down,
            release,
            self.workbench.mission.open && !panning && response.contains_pointer(),
        );
        if task_hit.is_none()
            && !panning
            && let Some(description) = response
                .hover_pos()
                .and_then(|p| self.workbench.mission.base.badge_description(p))
        {
            if self.workbench.mission.base.active {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            response.clone().on_hover_text_at_pointer(description);
        }
        if parameter_pick
            && !self.workbench.mission.base.active
            && press
            && response.contains_pointer()
            && let Some(at) =
                at.or_else(|| marker.and_then(|id| self.editor.records().get(&id)?.cell()))
        {
            if self.workbench.mission.binding_pick() {
                self.workbench
                    .mission
                    .bind_canvas(&mut self.editor, scene, at, marker);
            } else {
                self.workbench.mission.pick_canvas(&self.editor, at, marker);
            }
        }
        if editing
            && !task_navigation
            && !parameter_pick
            && !panning
            && !self.workbench.cancel_secondary
        {
            if press && response.contains_pointer() {
                self.editor.region_modifiers(ui.input(|i| i.modifiers));
            }
            self.editor.pointer(
                scene,
                pointer_at,
                press && response.contains_pointer(),
                down,
                release,
                marker,
            );
        }
        if preview_after_pointer {
            draw_terrain_preview(&mut self.editor, &mut labels);
        }
        if editing && !panning && !self.workbench.cancel_secondary && !self.editor.gesture_active()
        {
            if response.secondary_clicked() && marker.is_some() {
                self.editor.select_from_canvas(marker);
            }
            response.context_menu(|ui| self.editor.context_actions(ui, scene));
        }
        if primary_release || !primary_down {
            self.workbench.canvas_pan = false;
        }
        if secondary_release {
            self.workbench.cancel_secondary = false;
        }
        self.editor
            .draw_region_preview(&painter, scene, &mut labels, &camera, at);
        // A number or a sprite can sit over a different tile than its anchor.
        // Don't highlight the incidental cell beneath a marker being picked.
        for (index, color) in [
            (
                self.hover
                    .filter(|_| !selecting_marker && !self.editor.over_move_pickup(at)),
                egui::Color32::YELLOW,
            ),
            (
                self.selected.filter(|_| {
                    self.editor.selected.is_none() && !self.workbench.mission.base.active
                }),
                egui::Color32::from_rgb(70, 230, 250),
            ),
        ] {
            if let Some(c) = index.and_then(|i| scene.cells.get(i)) {
                let origin = egui::pos2(c.screen_x, c.screen_y);
                let points = [[30., 0.], [60., 15.], [30., 30.], [0., 15.], [30., 0.]]
                    .map(|p| rect.min + (origin + egui::vec2(p[0], p[1]) - world.min) * self.zoom);
                labels.guide(
                    &painter,
                    egui::Shape::line(points.to_vec(), egui::Stroke::new(1.5, color)),
                );
            }
        }
        labels.finish_guides(&painter);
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
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() {
            return;
        }
        use crate::ui_theme as theme;

        let mut choice = 0;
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
                            egui::Label::new(
                                egui::RichText::new(tr!(workspace.unsaved_map_changes))
                                    .size(19.)
                                    .strong(),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(tr!(
                                    workspace.discarding_lose_edits_since_last_save
                                ))
                                .color(theme::MUTED),
                            )
                            .wrap(),
                        );
                    });
                });
                if self.editor.saving || !self.editor.status.is_empty() {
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
                self.editor.save(false);
                self.leave_after_save = self.editor.saving;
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
