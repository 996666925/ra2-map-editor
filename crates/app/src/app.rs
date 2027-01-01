use crate::i18n::tr;
mod agent;
use std::path::PathBuf;
use std::sync::Arc;
#[cfg(feature = "smoke-test")]
use std::sync::Mutex;
#[cfg(feature = "smoke-test")]
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use eframe::{egui, egui_wgpu};

use crate::assets::AssetSelection;
#[cfg(feature = "smoke-test")]
use crate::assets::{AssetLoader, DecodedImage, PreviewAssets};
#[cfg(feature = "smoke-test")]
use crate::gpu::{GpuImage, PreviewRenderer};

#[cfg(feature = "smoke-test")]
mod smoke;

#[cfg(feature = "smoke-test")]
pub type SmokeOutcome = Arc<Mutex<Option<Result<(), String>>>>;

#[derive(Default)]
pub struct LaunchOptions {
    #[cfg(feature = "smoke-test")]
    pub p2_smoke: bool,
    pub playtest_exe: Option<PathBuf>,
    pub game_dir: Option<PathBuf>,
    pub map: Option<String>,
    pub new_map: Option<crate::new_map::NewMapOptions>,
    pub tmp: Option<String>,
    pub shp: Option<String>,
    pub sub_tile: Option<usize>,
    pub frame: Option<usize>,
    pub font: Option<PathBuf>,
    #[cfg(feature = "smoke-test")]
    pub smoke_output: Option<PathBuf>,
}

fn show_workbench_menu(
    ui: &mut egui::Ui,
    show_map: &mut bool,
    view: &mut crate::map_view::MapView,
    directory: &str,
    workspace: &mut crate::workspace::Workspace,
    updater: Option<&mut crate::update::Updater>,
    agent_open: &mut bool,
) {
    use crate::ui_theme as theme;
    egui::Panel::top("workbench-menu")
        .frame(
            egui::Frame::new()
                .fill(theme::CHROME)
                .inner_margin(egui::Margin::symmetric(8, 3)),
        )
        .show(ui, |ui| {
            theme::toolbar_style(ui);
            // Leave room for both recovery and update actions in the compact layout.
            if ui.available_width() < 960. {
                ui.spacing_mut().button_padding.x = 4.;
            }
            ui.horizontal(|ui| {
                let wide = ui.available_width() >= 1040.;
                if wide {
                    theme::mark(ui, 21.);
                    ui.add_space(5.);
                }
                for (map, title, glyph) in [
                    (true, tr!(workspace.map_editor), theme::Glyph::Map),
                    (false, tr!(workspace.asset_preview), theme::Glyph::Assets),
                ] {
                    if theme::page_tab(ui, glyph, title, *show_map == map).clicked() {
                        agent::set_page(show_map, map);
                    }
                }
                if *show_map && !view.layout_workspace_active() {
                    ui.separator();
                    view.toolbar(ui, directory);
                }
                theme::right_to_left(ui, |ui| {
                    let agent = if wide {
                        egui::Button::new((
                            theme::Glyph::Agent.atom(theme::MINT),
                            tr!(workspace.agent),
                        ))
                    } else {
                        egui::Button::new(tr!(workspace.agent))
                    };
                    if ui.add(agent).clicked() {
                        *agent_open = true;
                    }
                    if *show_map {
                        workspace.menu(ui, view);
                    }
                    if let Some(updater) = updater {
                        updater.button(ui);
                    }
                    if *show_map && ui.available_width() > 50. {
                        ui.separator();
                        view.document_name(ui);
                    }
                });
            });
        });
}

/// Both normal use and smoke tests render the same resource workbench.
/// Do not add smoke-only page chrome: GPU readbacks are an offscreen check.
fn show_main_panel(ui: &mut egui::Ui, content: impl FnOnce(&mut egui::Ui)) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(crate::ui_theme::BACKGROUND))
        .show(ui, content);
}

#[cfg(test)]
#[path = "app_layout_tests.rs"]
mod layout_tests;

#[cfg(test)]
#[path = "app_smoke_report_tests.rs"]
#[cfg(feature = "smoke-test")]
mod smoke_report_tests;

#[cfg(feature = "smoke-test")]
struct Loaded {
    assets: PreviewAssets,
    tile: Arc<GpuImage>,
    sprite: Arc<GpuImage>,
}

pub struct EditorApp {
    agent: crate::map_view::agent::AgentUi,
    agent_surface: agent::Surface,
    ctx: egui::Context,
    map: crate::map_view::MapView,
    pan_capture: crate::map_view::PanCapture,
    show_map: bool,
    workspace: crate::workspace::Workspace,
    browser: crate::asset_preview::Browser,
    selection: AssetSelection,
    directory_text: String,
    resource_preload_enabled: bool,
    preload_directory: PathBuf,
    #[cfg(feature = "smoke-test")]
    loader: AssetLoader,
    #[cfg(feature = "smoke-test")]
    generation: u64,
    #[cfg(feature = "smoke-test")]
    loading: bool,
    #[cfg(feature = "smoke-test")]
    loaded: Option<Loaded>,
    #[cfg(feature = "smoke-test")]
    error: Option<String>,
    #[cfg(feature = "smoke-test")]
    renderer: Arc<PreviewRenderer>,
    gpu: egui_wgpu::RenderState,
    #[cfg(feature = "smoke-test")]
    smoke: smoke::SmokeRunner,
    updater: Option<crate::update::Updater>,
}

impl EditorApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        options: LaunchOptions,
        #[cfg(feature = "smoke-test")] outcome: SmokeOutcome,
    ) -> Result<Self> {
        #[cfg(feature = "smoke-test")]
        let smoke_mode = options.smoke_output.is_some();
        #[cfg(not(feature = "smoke-test"))]
        let smoke_mode = false;
        crate::i18n::restore(&cc.egui_ctx, if !smoke_mode { cc.storage } else { None });
        let _language = crate::i18n::enter(crate::i18n::selected(&cc.egui_ctx));
        install_font(&cc.egui_ctx, options.font)?;
        crate::ui_theme::install(&cc.egui_ctx);
        let gpu = cc
            .wgpu_render_state
            .clone()
            .context(tr!(workspace.editor_requires_wgpu_backend))?;
        log::info!(
            "GPU: {:?}, target: {:?}",
            gpu.adapter.get_info(),
            gpu.target_format
        );
        #[cfg(feature = "smoke-test")]
        let renderer = Arc::new(PreviewRenderer::new(&gpu.device, gpu.target_format));
        let mut selection: AssetSelection = if !smoke_mode {
            cc.storage
                .and_then(|s| eframe::get_value(s, "asset-selection"))
                .unwrap_or_default()
        } else {
            AssetSelection::default()
        };
        if let Some(directory) = options.game_dir {
            selection.directory = directory;
        } else if selection.directory.as_os_str().is_empty()
            && let Some(directory) = std::env::var_os("RA2_DIR")
        {
            selection.directory = directory.into();
        }
        if let Some(name) = options.tmp {
            selection.tmp_name = name;
        }
        if let Some(name) = options.shp {
            selection.shp_name = name;
        }
        if let Some(index) = options.sub_tile {
            selection.sub_tile = index;
        }
        if let Some(index) = options.frame {
            selection.frame = index;
        }
        let initial_map = options.map;
        let initial_new_map = options.new_map.is_some();
        let resource_preload_enabled = !smoke_mode && initial_map.is_none() && !initial_new_map;
        let show_map = initial_map.is_some() || options.new_map.is_some() || !smoke_mode;
        #[cfg(feature = "smoke-test")]
        let smoke = smoke::SmokeRunner::new(
            options.smoke_output.clone(),
            options.p2_smoke,
            show_map,
            initial_map.as_deref(),
            outcome,
        )?;
        #[cfg(feature = "smoke-test")]
        let editor_data = options
            .smoke_output
            .as_ref()
            .map(|p| p.join("editor-data"))
            .unwrap_or_else(crate::editor_io::data_root);
        #[cfg(not(feature = "smoke-test"))]
        let editor_data = crate::editor_io::data_root();
        let mut app = Self {
            agent: crate::map_view::agent::AgentUi::new(&editor_data).with_gpu(gpu.clone()),
            agent_surface: agent::Surface::default(),
            ctx: cc.egui_ctx.clone(),
            map: crate::map_view::MapView::new(cc.egui_ctx.clone(), gpu.clone(), editor_data)?,
            // Scripted smoke gestures should never grab the user's mouse.
            pan_capture: crate::map_view::PanCapture::new(if smoke_mode {
                None
            } else {
                cc.winit_window()
            }),
            show_map,
            workspace: crate::workspace::Workspace::restore(if !smoke_mode {
                cc.storage
            } else {
                None
            }),
            browser: crate::asset_preview::Browser::new(
                cc.egui_ctx.clone(),
                if !smoke_mode { cc.storage } else { None },
                &selection,
            )?
            .with_renderer3d(&gpu.device, gpu.target_format)
            .with_context_gpu(gpu.clone()),
            directory_text: selection.directory.to_string_lossy().into_owned(),
            resource_preload_enabled,
            preload_directory: PathBuf::new(),
            selection,
            #[cfg(feature = "smoke-test")]
            loader: AssetLoader::new(cc.egui_ctx.clone())?,
            #[cfg(feature = "smoke-test")]
            generation: 0,
            #[cfg(feature = "smoke-test")]
            loading: false,
            #[cfg(feature = "smoke-test")]
            loaded: None,
            #[cfg(feature = "smoke-test")]
            error: None,
            #[cfg(feature = "smoke-test")]
            renderer,
            gpu,
            updater: if !smoke_mode {
                Some(crate::update::Updater::new(cc))
            } else {
                None
            },
            #[cfg(feature = "smoke-test")]
            smoke,
        };
        #[cfg(feature = "smoke-test")]
        ensure!(
            app.smoke.preview_glb.is_none() || app.smoke.preview_soak.is_none(),
            "GLB native smoke and RA2_EDITOR_PREVIEW_SOAK_SECONDS are independent gates; run separately"
        );
        #[cfg(feature = "smoke-test")]
        ensure!(
            app.smoke.preview_building.is_none()
                || (app.smoke.preview_vehicle.is_none()
                    && app.smoke.preview_aircraft.is_none()
                    && app.smoke.preview_glb.is_none()
                    && app.smoke.preview_soak.is_none()
                    && !app.smoke.p2_smoke),
            "Building smoke is an independent gate; do not combine smoke modes"
        );
        #[cfg(feature = "smoke-test")]
        ensure!(
            (app.smoke.preview_video_long.is_none() && app.smoke.preview_video_transport.is_none())
                || (app.smoke.preview_glb.is_none()
                    && app.smoke.preview_soak.is_none()
                    && app.smoke.preview_building.is_none()
                    && app.smoke.preview_vehicle.is_none()
                    && app.smoke.preview_aircraft.is_none()
                    && !(app.smoke.preview_video_long.is_some()
                        && app.smoke.preview_video_transport.is_some())
                    && !app.smoke.p2_smoke),
            "Independent video smoke modes cannot be combined; do not combine smoke modes"
        );
        if !smoke_mode && let Some(storage) = cc.storage {
            app.map.restore_recent(storage);
            app.map.editor.restore_playtest_settings(storage);
        }
        if let Some(exe) = options.playtest_exe {
            app.map.editor.executable = exe.display().to_string();
            #[cfg(feature = "smoke-test")]
            {
                app.map.p2_playtest = options.p2_smoke;
            }
        }
        if let Some(options) = options.new_map {
            app.map.create(app.selection.directory.clone(), options);
        } else if let Some(name) = initial_map {
            app.map.open(app.selection.directory.clone(), name);
        }
        #[cfg(feature = "smoke-test")]
        if app.smoke.preview_video_transport.is_some() {
            app.smoke_begin_transport_video()?;
        } else if app.smoke.preview_video_long.is_some() {
            app.smoke_begin_long_video()?;
        } else if app.smoke.smoke_output.is_some()
            && !app.show_map
            && !app.selection.directory.as_os_str().is_empty()
        {
            app.load_smoke_assets(true);
        }
        Ok(app)
    }

    #[cfg(feature = "smoke-test")]
    fn load_smoke_assets(&mut self, refresh: bool) {
        self.generation += 1;
        self.loading = true;
        self.error = None;
        // Never show old assets under a newly requested directory/name.
        self.loaded = None;
        self.selection.directory = PathBuf::from(self.directory_text.trim());
        if let Err(error) = self
            .loader
            .request(self.generation, self.selection.clone(), refresh)
        {
            self.error = Some(format!("{error:#}"));
            self.loading = false;
        }
    }

    #[cfg(feature = "smoke-test")]
    fn poll_loader(&mut self) {
        loop {
            let message = match self.loader.results.try_recv() {
                Ok(message) => message,
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if self.loading {
                        self.loading = false;
                        self.error =
                            Some(tr!(workspace.asset_loader_ended_unexpectedly_restart).into());
                    }
                    break;
                }
            };
            if message.generation != self.generation {
                continue;
            }
            self.loading = false;
            let result = message.result.and_then(|assets| {
                let tile = self
                    .renderer
                    .upload(&self.gpu.device, &self.gpu.queue, &assets.tile)?;
                let sprite =
                    self.renderer
                        .upload(&self.gpu.device, &self.gpu.queue, &assets.sprite)?;
                Ok(Loaded {
                    assets,
                    tile,
                    sprite,
                })
            });
            match result {
                Ok(loaded) => {
                    self.loaded = Some(loaded);
                }
                Err(error) => {
                    log::error!("Asset load failed: {error:#}");
                    self.error = Some(format!("{error:#}"));
                }
            }
        }
    }
}

impl eframe::App for EditorApp {
    fn output_hook(&mut self, _: &egui::Context, _: &mut egui::FullOutput) {
        if !self.show_map || !self.map.pan_active() {
            self.pan_capture.release();
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        #[cfg(feature = "smoke-test")]
        {
            if let Some(audio) = self
                .smoke
                .preview_glb
                .as_mut()
                .and_then(|smoke| smoke.audio.as_mut())
            {
                audio.input(&self.browser, ctx, raw_input);
            }
            if self
                .smoke
                .preview_glb
                .as_ref()
                .is_some_and(|smoke| smoke.include_video)
                && (78..=86).contains(&self.smoke.browser_capture)
                || self.smoke.preview_video_long.is_some()
                || self.smoke.preview_video_transport.is_some()
            {
                self.browser.smoke_video_input(ctx, raw_input);
            }
            if self.smoke.p2_smoke {
                self.map.smoke_input(raw_input);
            }
            if let Some(glb) = &mut self.smoke.preview_glb
                && glb.configured
                && matches!(self.smoke.browser_capture, 47 | 48)
                && self.browser.smoke_glb_input(
                    self.smoke.browser_capture,
                    glb.input_step,
                    raw_input,
                )
            {
                glb.input_step = glb.input_step.saturating_add(1);
            }
            if self.smoke.preview_building.is_some() {
                self.browser.smoke_building_input(ctx, raw_input);
            }
        }
        if self.show_map {
            self.map.pan_input(&mut self.pan_capture, ctx, raw_input);
        } else {
            self.pan_capture.release();
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let _language = crate::i18n::enter(crate::i18n::selected(ctx));
        if let Some(updater) = &mut self.updater {
            updater.poll(ctx);
        }
        #[cfg(feature = "smoke-test")]
        self.poll_loader();
        self.map.poll(ctx);
        self.map.editor.refresh_play_displays(frame);
        self.agent_surface.expire_ui_image(ctx);
        let previous_directory = self.map.editor.directory().to_owned();
        self.agent.poll(&mut self.map, ctx);
        if self.map.editor.directory() != previous_directory {
            self.directory_text = self.map.editor.directory().display().to_string();
            self.selection.directory = self.map.editor.directory().to_owned();
        }
        if let Some(pending) = self.agent.take_application_request() {
            if pending.call.tool == "editor_map_ui_view_image" {
                self.agent_surface
                    .start_ui_image(pending, &self.map, self.show_map, ctx);
            } else {
                let result = if matches!(
                    pending.call.tool.as_str(),
                    "editor_composition_state" | "editor_composition_edit"
                ) {
                    self.agent_surface.handle_composition(
                        &pending.call,
                        &mut self.map,
                        &mut self.show_map,
                        ctx,
                    )
                } else if matches!(
                    pending.call.tool.as_str(),
                    "editor_map_ui_view_state" | "editor_map_ui_view_edit"
                ) {
                    self.agent_surface.handle_map_ui_view(
                        &pending.call,
                        &mut self.map,
                        &mut self.show_map,
                        ctx,
                    )
                } else if matches!(
                    pending.call.tool.as_str(),
                    "editor_mission_graph_state" | "editor_mission_graph_edit"
                ) {
                    self.agent_surface
                        .handle_graph(&pending.call, &mut self.map, ctx)
                } else if matches!(
                    pending.call.tool.as_str(),
                    "editor_map_view_state" | "editor_map_view_edit"
                ) {
                    self.agent_surface
                        .handle_view(&pending.call, &mut self.map, ctx)
                } else {
                    Err(anyhow::anyhow!("Unknown map presentation command"))
                }
                .unwrap_or_else(|error| {
                    ra2_map_mcp::failure("application_rejected", format!("{error:#}"))
                });
                self.agent.finish_application_request(pending, result);
            }
        }
        if self.resource_preload_enabled && self.map.can_preload_resources() {
            let directory = PathBuf::from(self.directory_text.trim());
            if directory != self.preload_directory {
                self.preload_directory = directory.clone();
                self.map.cancel_resource_preload();
                if directory.is_dir()
                    && let Err(error) = self.map.preload_resources(directory.clone())
                {
                    log::debug!(
                        "Could not schedule background resource preload for {}: {error:#}",
                        directory.display()
                    );
                }
            }
        }
        // Native logic-only passes receive pending movies and transport errors.
        // Playback advances independently; resource uploads remain in UI passes.
        // Switching back to the map remains an explicit pause boundary.
        if self.show_map {
            self.browser.hide();
        } else {
            self.browser.poll_video_logic(ctx);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        #[cfg(feature = "smoke-test")]
        {
            // The independent gate must never fall through to ordinary map smoke.
            if self.smoke.preview_video_long.is_some()
                || self.smoke.preview_video_transport.is_some()
            {
                if self.show_map || dropped.is_some() {
                    self.finish_smoke(
                        ctx,
                        Err(anyhow::anyhow!(
                            "Navigation invalidated independent-video acceptance"
                        )),
                    );
                } else if self
                    .smoke
                    .smoke_outcome
                    .lock()
                    .expect("smoke outcome")
                    .is_none()
                {
                    if self.smoke.preview_video_transport.is_some() {
                        self.smoke_transport_video(ctx);
                    } else {
                        self.smoke_long_video(ctx);
                    }
                }
                return;
            }
        }
        if let Some(path) = dropped {
            self.show_map = true;
            self.map.open(
                PathBuf::from(self.directory_text.trim()),
                path.to_string_lossy().into_owned(),
            );
        }
        #[cfg(feature = "smoke-test")]
        {
            if self
                .smoke
                .smoke_outcome
                .lock()
                .expect("smoke outcome")
                .is_some()
            {
                return;
            }
            if self.smoke.preview_building.is_some() {
                self.smoke_building(ctx);
                return;
            }
            if self.smoke.preview_vehicle.is_some() {
                self.smoke_vehicle(ctx);
                return;
            }
            if self.smoke.preview_aircraft.is_some() {
                self.smoke_aircraft(ctx);
                return;
            }
            if self.show_map {
                if let Some(output) = self.smoke.smoke_output.clone()
                    && let Some(result) = if self.smoke.p2_smoke {
                        self.map.smoke_p2(ctx, &self.gpu, &output)
                    } else {
                        self.map.smoke(ctx, &self.gpu, &output)
                    }
                {
                    self.finish_smoke(ctx, result);
                }
            } else {
                self.smoke(ctx);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let _language = crate::i18n::enter(crate::i18n::selected(ui.ctx()));
        self.agent.windows(&mut self.map, ui.ctx());
        use crate::ui_theme as theme;
        self.map
            .settings_windows(ui.ctx(), &mut self.directory_text, frame);
        self.map.dialogs(ui.ctx());
        show_workbench_menu(
            ui,
            &mut self.show_map,
            &mut self.map,
            &self.directory_text,
            &mut self.workspace,
            self.updater.as_mut(),
            &mut self.agent.open,
        );
        if self.show_map {
            if self.map.scene.is_some() {
                self.map.nearby_assets_prompt(ui);
                egui::Panel::top("document-actions")
                    .frame(theme::action_frame())
                    .show(ui, |ui| {
                        if self.map.layout_workspace_active() {
                            self.map.layout_toolbar(ui);
                        } else {
                            self.map.action_bar(ui, &self.directory_text);
                        }
                    });
            }
            egui::Panel::bottom("workbench-status")
                .frame(
                    egui::Frame::new()
                        .fill(theme::CHROME)
                        .inner_margin(egui::Margin::symmetric(10, 2)),
                )
                .show(ui, |ui| self.map.status_bar(ui));
        }
        show_main_panel(ui, |ui| {
            if self.show_map {
                self.browser.hide();
                if self.map.scene.is_some() {
                    self.workspace.show(ui, &mut self.map, Some(&self.gpu));
                } else {
                    self.map.clear_workspace_rects();
                    self.map.start_screen(ui, &self.directory_text);
                }
                return;
            }
            self.map.clear_workspace_rects();
            let map_source = self.map.asset_preview_source();
            #[cfg(feature = "smoke-test")]
            let smoke_source = self.smoke.smoke_source.clone();
            #[cfg(not(feature = "smoke-test"))]
            let smoke_source = None;
            self.browser
                .set_applied_scene(map_source.clone().and_then(|source| {
                    let scene = self.map.scene.as_ref()?;
                    let baseline = scene.source.edit_base.as_ref().ok()?.clone();
                    smoke_source.is_none().then_some((source, scene, baseline))
                }));
            self.browser.set_applied_objects(
                smoke_source
                    .is_none()
                    .then(|| {
                        map_source
                            .clone()
                            .zip(self.map.scene.as_ref().map(|scene| scene.catalog.clone()))
                    })
                    .flatten(),
            );
            self.browser
                .show(ui, &mut self.directory_text, smoke_source.or(map_source));
            #[cfg(feature = "smoke-test")]
            {
                if self.smoke.preview_building.is_some() {
                    self.browser.smoke_building_ui(ui.ctx(), ui.layer_id());
                }
                if self
                    .smoke
                    .preview_glb
                    .as_ref()
                    .is_some_and(|smoke| smoke.include_audio)
                    && (72..=77).contains(&self.smoke.browser_capture)
                {
                    self.browser.smoke_audio_ui(ui.ctx(), ui.layer_id());
                }
                if self
                    .smoke
                    .preview_glb
                    .as_ref()
                    .is_some_and(|smoke| smoke.include_video)
                    && (78..=85).contains(&self.smoke.browser_capture)
                    || self.smoke.preview_video_long.is_some()
                    || self.smoke.preview_video_transport.is_some()
                {
                    self.browser.smoke_video_ui(ui.ctx(), ui.layer_id());
                }
            }
        });
        if self.show_map {
            self.map.finish_save(ui.ctx());
        }
        if let Some(updater) = &mut self.updater {
            updater.dialog(ui.ctx());
        }
        self.agent_surface
            .poll_ui_image(&self.map, self.show_map && !self.agent.open, ui.ctx());
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        #[cfg(feature = "smoke-test")]
        let should_persist = self.smoke.smoke_output.is_none();
        #[cfg(not(feature = "smoke-test"))]
        let should_persist = true;
        if should_persist {
            self.selection.directory = PathBuf::from(self.directory_text.trim());
            eframe::set_value(storage, "asset-selection", &self.selection);
            self.map.save_recent(storage);
            self.map.editor.save_playtest_settings(storage);
            self.workspace.save(storage);
            self.browser.save(storage);
            crate::i18n::save(&self.ctx, storage);
            #[cfg(windows)]
            if let Some(updater) = &self.updater {
                updater.save(storage);
            }
        }
    }
}

fn install_font(ctx: &egui::Context, explicit: Option<PathBuf>) -> Result<()> {
    // eframe's system_fonts provider discovers fallback fonts on every native
    // platform. An explicit override remains first in both font families.
    if let Some(path) = explicit {
        ensure!(
            path.is_file(),
            tr!(workspace.font_not_found_path, path = path.display())
        );
        let bytes = std::fs::read(&path)
            .with_context(|| tr!(workspace.could_not_read_font_path, path = path.display()))?;
        let mut fonts = egui::FontDefinitions::default();
        fonts
            .font_data
            .insert("user".into(), Arc::new(egui::FontData::from_owned(bytes)));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .insert(0, "user".into());
        }
        ctx.set_fonts(fonts);
    }
    Ok(())
}

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/model_compare.rs"]
mod preview_model_compare_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/art.rs"]
mod preview_art_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/audio.rs"]
mod preview_audio_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/video.rs"]
mod preview_video_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/aircraft.rs"]
mod preview_aircraft_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/vehicle.rs"]
mod preview_vehicle_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/building.rs"]
mod preview_building_smoke;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/video_long.rs"]
mod preview_video_long;

#[cfg(feature = "smoke-test")]
#[path = "app/smoke_support/video_transport.rs"]
mod preview_video_transport;
