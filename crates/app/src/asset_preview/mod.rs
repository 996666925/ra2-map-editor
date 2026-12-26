//! Read-only resource workbench. Draft text, committed requests and displayed pixels
//! have separate identities; a response never publishes into a different source.
mod aircraft_placement;
mod audio;
mod audio_output;
mod building_activity_executor;
mod building_timeline;
mod camera;
mod context_worker;
mod controls;
mod export;
mod game_model3d;
mod image_playback;
mod image_settings;
mod layout;
mod library;
mod media_controls;
mod model3d;
mod model_animation;
mod native3d;
mod native_context;
mod object_preview;
mod placed_object_worker;
mod placed_objects;
mod scene_controls;
mod scene_inspection;
#[cfg(feature = "smoke-test")]
#[path = "smoke_support/smoke.rs"]
mod smoke;
#[cfg(feature = "smoke-test")]
#[path = "smoke_support/smoke_aircraft.rs"]
mod smoke_aircraft;
#[cfg(feature = "smoke-test")]
#[path = "smoke_support/smoke_aircraft_placement.rs"]
mod smoke_aircraft_placement;
#[cfg(feature = "smoke-test")]
#[path = "smoke_support/smoke_model_compare.rs"]
mod smoke_model_compare;
#[cfg(feature = "smoke-test")]
#[path = "smoke_support/smoke_vehicle.rs"]
mod smoke_vehicle;
mod thumbnails;
mod vehicle_preview;
mod video;
mod video_output;
mod video_worker;
mod view3d;
mod viewer;
mod voxel_playback;

use crate::{i18n::tr, ui_theme as theme};
use anyhow::{Context, Result, ensure};
use eframe::egui;
use ra2_map_assets::{
    assets::{AssetSelection, DecodedImage},
    preview::{
        self, AssetKind, CatalogSource, PaletteSelection, PictureView, PreviewAction,
        PreviewCatalog, PreviewMetadata, PreviewOptions, PreviewOutput, PreviewRequest,
        PreviewSelection, PreviewService, PreviewSource,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    map_source: bool,
    theater: String,
    name: String,
    palette: String,
    fps: f32,
    native_timing: bool,
    checkerboard: bool,
    file_list: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            map_source: true,
            theater: "TEMPERATE".into(),
            name: "gi.shp".into(),
            palette: String::new(),
            fps: 8.,
            native_timing: true,
            checkerboard: true,
            file_list: false,
        }
    }
}

struct Displayed {
    image: Arc<DecodedImage>,
    texture: egui::TextureHandle,
    metadata: PreviewMetadata,
    canvas: [u32; 2],
}

#[derive(Default)]
struct VideoInitialization {
    #[cfg(feature = "smoke-test")]
    submitted: Option<Instant>,
    logic_polls: u64,
    ui_polls: u64,
    responses: u64,
    rejected_id: u64,
    rejected_source: u64,
}

pub(crate) struct Browser {
    service: PreviewService,
    preview_visible: bool,
    pending_request: Option<PreviewRequest>,
    video_initialization: VideoInitialization,
    suspended_request: Option<PreviewRequest>,
    audio_view: Option<audio::AudioView>,
    video_view: Option<video::VideoView>,
    audio_layout: Option<preview::audio::BagLayout>,
    audio_playback: Option<audio_output::Playback>,
    preferences: Preferences,
    options: PreviewOptions,
    source: Option<PreviewSource>,
    followed_map: Option<PreviewSource>,
    applied_objects: Option<object_preview::AppliedObjects>,
    applied_scene: Option<placed_objects::AppliedScene>,
    placed_view: Option<placed_objects::PlacedView>,
    placed_service: Option<placed_object_worker::Service>,
    object_view: Option<object_preview::ObjectView>,
    aircraft_view: Option<object_preview::AircraftView>,
    vehicle_view: Option<vehicle_preview::VehicleView>,
    catalog: Option<Arc<PreviewCatalog>>,
    request_id: Option<u64>,
    game_model_pending: bool,
    selection: Option<PreviewSelection>,
    displayed: Option<Displayed>,
    pending_image_metadata: Option<PreviewMetadata>,
    view3d: Option<view3d::View3d>,
    native3d: native3d::NativeView,
    native_context: native_context::NativeContext,
    context_gpu: Option<eframe::egui_wgpu::RenderState>,
    selection3d: Option<preview::scene3d::Selection3d>,
    renderer3d: Option<Arc<ra2_map_render::asset_preview3d::Renderer3d>>,
    renderer3d_error: Option<String>,
    options3d: view3d::Options3d,
    device3d: Option<wgpu::Device>,
    pending_export3d: Option<PathBuf>,
    export_draw3d: Option<(u64, egui::PaintCallback)>,
    camera: camera::Camera,
    filters: library::Filters,
    thumbnails: thumbnails::Thumbnails,
    mix: preview::MixRequest,
    source_counts: std::collections::BTreeMap<CatalogSource, usize>,
    palette_draft: String,
    manual_index: usize,
    filtered: Vec<usize>,
    keyboard_row: Option<usize>,
    file_scroll: Option<library::ScrollAnchor>,
    filter_key: Option<library::Filters>,
    error: Option<String>,
    notice: Option<String>,
    playing: bool,
    presented_at: Instant,
    exporter: export::Exporter,
    export_status: Option<String>,
    canvas_rect: Option<egui::Rect>,
    list_rect: Option<egui::Rect>,
}

fn preview_service(ctx: egui::Context) -> Result<PreviewService> {
    PreviewService::with_picture_factory(
        ctx,
        preview::PreviewLimits::default(),
        Arc::new(ra2_map_io::picture_process::PictureProcessFactory::current_editor()?),
    )
}

impl Browser {
    pub(crate) fn new(
        ctx: egui::Context,
        storage: Option<&dyn eframe::Storage>,
        legacy: &AssetSelection,
    ) -> Result<Self> {
        let mut preferences: Preferences = storage
            .and_then(|s| eframe::get_value(s, "asset-browser-v1"))
            .unwrap_or_else(|| Preferences {
                name: legacy.shp_name.clone(),
                ..Default::default()
            });
        if !preferences.fps.is_finite() {
            preferences.fps = 8.;
        }
        preferences.fps = preferences.fps.clamp(1., 30.);
        preferences.theater = preferences.theater.trim().to_ascii_uppercase();
        if !["TEMPERATE", "SNOW", "URBAN", "NEWURBAN", "DESERT", "LUNAR"]
            .contains(&preferences.theater.as_str())
        {
            preferences.theater = "TEMPERATE".into();
        }
        Ok(Self {
            palette_draft: preferences.palette.clone(),
            manual_index: legacy.frame,
            service: preview_service(ctx)?,
            preview_visible: true,
            pending_request: None,
            video_initialization: VideoInitialization::default(),
            suspended_request: None,
            audio_view: None,
            video_view: None,
            audio_layout: None,
            audio_playback: None,
            preferences,
            options: Default::default(),
            source: None,
            followed_map: None,
            applied_objects: None,
            applied_scene: None,
            placed_view: None,
            placed_service: None,
            object_view: None,
            aircraft_view: None,
            vehicle_view: None,
            catalog: None,
            request_id: None,
            game_model_pending: false,
            selection: None,
            displayed: None,
            pending_image_metadata: None,
            view3d: None,
            native3d: Default::default(),
            native_context: Default::default(),
            context_gpu: None,
            selection3d: None,
            renderer3d: None,
            renderer3d_error: None,
            options3d: Default::default(),
            device3d: None,
            pending_export3d: None,
            export_draw3d: None,
            camera: Default::default(),
            filters: Default::default(),
            thumbnails: Default::default(),
            mix: Default::default(),
            source_counts: Default::default(),
            filtered: Vec::new(),
            keyboard_row: None,
            file_scroll: None,
            filter_key: None,
            error: None,
            notice: None,
            playing: false,
            presented_at: Instant::now(),
            exporter: Default::default(),
            export_status: None,
            canvas_rect: None,
            list_rect: None,
        })
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        let mut preferences = self.preferences.clone();
        // Member IDs and private names only make sense in the selected archive.
        if self.mix.member.is_some() {
            preferences.name.clear();
        }
        eframe::set_value(storage, "asset-browser-v1", &preferences);
    }

    pub(crate) fn hide(&mut self) {
        // The map calls this every frame. Cancel once per visible -> hidden
        // transition, or once if an explicit off-screen request was queued.
        if self.preview_visible || self.request_id.is_some() {
            self.thumbnails.suspend();
            self.suspended_request = self.pending_request.take();
            self.service.cancel();
            self.request_id = None;
            self.pending_image_metadata = None;
            self.game_model_pending = false;
        }
        self.preview_visible = false;
        self.pause();
    }

    pub(crate) fn pause(&mut self) {
        self.suspend_placed();
        self.native_context.invalidate();
        if let Some(view) = &mut self.video_view {
            view.pause();
        }
        self.pause_audio();
        self.playing = false;
        self.export_draw3d = None;
    }

    fn cancel_primary(&mut self) {
        self.pending_request = None;
        self.suspended_request = None;
        self.service.cancel();
    }

    fn submit(&mut self, action: PreviewAction, refresh: bool, preserve_view: bool) {
        self.suspended_request = None;
        self.pending_request = None;
        self.pending_image_metadata = None;
        self.clear_native_context();
        let Some(source) = self.source.clone() else {
            return;
        };
        self.error = None;
        self.notice = None;
        if !preserve_view {
            self.clear_audio();
            self.clear_video();
            self.export_draw3d = None;
            self.pending_export3d = None;
            self.view3d = None;
            self.native3d = Default::default();
            self.selection3d = None;
            if let Some(renderer) = &self.renderer3d {
                renderer.clear();
            }
            self.displayed = None;
            self.camera.reset_fit();
            self.playing = false;
        }
        if let PreviewAction::Scene3d(selection) = &action {
            self.selection3d = Some(selection.clone());
        }
        let game_model = matches!(&action, PreviewAction::GameModel3d(_));
        self.game_model_pending = false;
        let request = PreviewRequest {
            mix: preview::MixRequest {
                file: self.mix.file.clone(),
                member: self.selection.as_ref().and(self.mix.member.clone()),
            },
            source,
            refresh,
            action,
        };
        #[cfg(feature = "smoke-test")]
        let video_initialization = VideoInitialization {
            submitted: matches!(&request.action, PreviewAction::Video(_)).then(Instant::now),
            ..Default::default()
        };
        #[cfg(not(feature = "smoke-test"))]
        let video_initialization = VideoInitialization::default();
        self.video_initialization = video_initialization;
        match self.service.request(request.clone()) {
            Ok(id) => {
                self.request_id = Some(id);
                self.pending_request = Some(request);
                self.game_model_pending = game_model;
            }
            Err(error) => {
                self.request_id = None;
                self.error = Some(format!("{error:#}"));
                self.playing = false;
            }
        }
    }

    fn unmount(&mut self) {
        self.pending_request = None;
        self.suspended_request = None;
        self.pending_image_metadata = None;
        self.clear_video();
        self.audio_layout = None;
        self.clear_audio();
        self.clear_placed();
        self.clear_aircraft();
        self.object_view = None;
        self.cancel_primary();
        self.options3d.hva.clear();
        self.options3d.art_section.clear();
        self.game_model_pending = false;
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.source = None;
        self.followed_map = None;
        self.clear_catalog();
        self.view3d = None;
        self.native3d = Default::default();
        self.selection3d = None;
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
        self.displayed = None;
        self.selection = None;
        self.request_id = None;
        self.error = None;
        self.notice = None;
        self.playing = false;
        self.camera.reset_fit();
    }

    fn apply_source_mode(&mut self, directory: &str, map: Option<&PreviewSource>) {
        // Revoke first, even when the destination is blank or unavailable.
        // Otherwise a mode label could describe the previous map's pixels.
        self.unmount();
        if self.preferences.map_source {
            if let Some(source) = map {
                self.followed_map = Some(source.clone());
                self.preferences.theater = source.theater.clone();
                self.mount(source.clone(), false);
            }
        } else if !directory.trim().is_empty() {
            self.mount(
                PreviewSource {
                    directory: PathBuf::from(directory.trim()),
                    resources: None,
                    theater: self.preferences.theater.clone(),
                    bundled_ice: false,
                    revision: String::new(),
                },
                false,
            );
        }
    }

    fn mount(&mut self, mut source: PreviewSource, refresh: bool) {
        self.clear_placed();
        self.clear_vehicle();
        self.object_view = None;
        if self.source.as_ref() != Some(&source) {
            self.options3d.hva.clear();
            self.options3d.art_section.clear();
        }
        source.theater = source.theater.trim().to_ascii_uppercase();
        let file = self.mix.file.take().filter(|_| {
            self.source.as_ref().is_some_and(|previous| {
                previous.directory == source.directory
                    && previous.resources == source.resources
                    && previous.revision == source.revision
            })
        });
        self.source = Some(source);
        self.clear_catalog();
        self.mix.file = file;
        self.selection = None;
        self.submit(PreviewAction::Catalog, refresh, false);
    }

    fn frame_delay(&self) -> Duration {
        let native = self
            .displayed
            .as_ref()
            .filter(|d| d.metadata.kind == AssetKind::Picture)
            .and_then(|d| d.metadata.frame_duration_ms);
        if self.preferences.native_timing
            && let Some(ms) = native
        {
            // A zero-duration animation must not become a busy loop.
            Duration::from_millis(u64::from(ms.max(10)))
        } else {
            Duration::from_secs_f32(1. / self.preferences.fps.clamp(1., 30.))
        }
    }

    fn palette(&self, kind: AssetKind, resource_name: &str) -> PaletteSelection {
        self.file_palette(
            kind,
            resource_name,
            self.mix.member.as_ref().map(|(archive, _)| archive),
        )
    }

    fn file_palette(
        &self,
        kind: AssetKind,
        resource_name: &str,
        member: Option<&Arc<str>>,
    ) -> PaletteSelection {
        let name = self.preferences.palette.trim();
        if !name.is_empty() {
            PaletteSelection::Named(name.to_owned())
        } else if kind == AssetKind::Shp
            && resource_name
                .rsplit(['/', '\\'])
                .next()
                .is_some_and(|leaf| leaf.eq_ignore_ascii_case("mouse.sha"))
        {
            PaletteSelection::Named("mousepal.pal".into())
        } else if kind == AssetKind::Shp
            && let Some(catalog) = &self.catalog
            && library::uses_cameo_palette(catalog, resource_name, member)
        {
            PaletteSelection::Named("cameo.pal".into())
        } else if kind == AssetKind::Tmp {
            PaletteSelection::Iso
        } else {
            PaletteSelection::Unit
        }
    }

    /// Manual and restored selections share the same capability decision.
    /// Unsupported names revoke old pixels and in-flight work, not just change a label.
    pub(super) fn open_name(&mut self, name: String, index: usize) {
        self.clear_video();
        self.clear_audio();
        self.clear_placed();
        self.object_view = None;
        self.clear_aircraft();
        let name = name.trim().to_owned();
        if let Some(kind) = kind_for_name(&name) {
            self.select_at(
                name,
                kind,
                if kind == AssetKind::Palette { 0 } else { index },
            );
            return;
        }
        self.cancel_primary();
        self.request_id = None;
        self.game_model_pending = false;
        self.options3d.art_section.clear();
        self.selection = None;
        self.export_draw3d = None;
        self.pending_export3d = None;
        self.view3d = None;
        self.native3d = Default::default();
        self.selection3d = None;
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
        self.displayed = None;
        self.playing = false;
        self.error = None;
        self.camera.reset_fit();
        self.notice = Some(match preview::format_for_name(&name) {
            Some(format) => tr!(
                preview.recognized_format_preview_not_implemented,
                format = format.label
            ),
            None => tr!(preview.unrecognized_file_format_enter_full_resource).into(),
        });
        self.preferences.name = name;
    }

    pub(super) fn select_at(&mut self, name: String, kind: AssetKind, index: usize) {
        let member = match &self.filters.source {
            Some(CatalogSource::Mix(archive)) => {
                let leaf = self
                    .catalog
                    .as_ref()
                    .and_then(|catalog| catalog.mixes.get(archive))
                    .and_then(|entries| {
                        entries
                            .iter()
                            .find(|entry| entry.name.eq_ignore_ascii_case(&name))
                    })
                    .and_then(|entry| match &entry.source {
                        CatalogSource::Mix(source) => Some(source),
                        CatalogSource::Loose => None,
                    })
                    .unwrap_or(archive);
                Some((leaf.clone(), name.clone()))
            }
            _ => None,
        };
        self.set_member(member);
        self.select_resource(name, kind, index, false);
    }

    fn set_member(&mut self, member: Option<(Arc<str>, String)>) {
        if self.mix.member != member {
            self.audio_layout = None;
            self.options3d.art_section.clear();
            self.options3d.hva.clear();
            self.mix.member = member;
        }
    }

    fn select_resource(
        &mut self,
        name: String,
        kind: AssetKind,
        index: usize,
        keep_aircraft: bool,
    ) {
        if self
            .selection
            .as_ref()
            .is_none_or(|selection| !selection.name.eq_ignore_ascii_case(name.trim()))
        {
            self.audio_layout = None;
        }
        self.clear_placed();
        if !keep_aircraft {
            self.clear_aircraft();
        }
        self.object_view = None;
        if kind != AssetKind::Model
            || self
                .selection
                .as_ref()
                .is_none_or(|s| !s.name.eq_ignore_ascii_case(name.trim()))
        {
            self.options3d.art_section.clear();
        }
        if kind == AssetKind::Vxl
            && self
                .selection
                .as_ref()
                .is_none_or(|s| !s.name.eq_ignore_ascii_case(name.trim()))
        {
            // HVA is file-specific; do not silently apply the last model's override.
            self.options3d.hva.clear();
        }
        let name = name.trim().to_owned();
        if keep_aircraft {
            self.mix.member = None;
        }
        self.preferences.name.clone_from(&name);
        let selection = PreviewSelection {
            kind,
            palette: self.palette(kind, &name),
            name,
            index,
            options: self.options.clone(),
        };
        self.selection = Some(selection.clone());
        self.submit_selection(selection, false);
    }

    fn frame(&mut self, index: usize) {
        if let Some(view) = &mut self.view3d {
            if view.active_game().is_some() {
                // ART parts own their frame indices and are edited individually.
                return;
            }
            if view.scene.model.is_some() {
                view.model_seek_frame(index);
            } else {
                view.frame = index.min(view.scene.frame_count.saturating_sub(1));
            }
            if let Some(selection) = &mut self.selection {
                selection.index = view.frame;
            }
            self.manual_index = view.frame;
            self.presented_at = Instant::now();
            return;
        }
        if let Some(mut selection) = self.selection.clone() {
            selection.index = index;
            self.selection = Some(selection.clone());
            self.submit(PreviewAction::Decode(selection), false, true);
        }
    }

    fn accepts(&self, response: &preview::PreviewResponse) -> bool {
        self.request_id == Some(response.id) && self.source.as_ref() == Some(&response.source)
    }

    fn pending_video_initialization(&self) -> bool {
        self.request_id.is_some()
            && self
                .pending_request
                .as_ref()
                .is_some_and(|request| matches!(&request.action, PreviewAction::Video(_)))
    }

    /// Logic-only frames receive the initial movie and autonomous owner errors.
    /// Do not call the general poll here: its image branch uploads textures.
    pub(crate) fn poll_video_logic(&mut self, ctx: &egui::Context) {
        if self.pending_video_initialization() {
            self.video_initialization.logic_polls += 1;
            let response = self.service.try_recv();
            self.receive_video_initialization(ctx, response);
        }
        self.poll_video(ctx);
    }

    fn receive_video_initialization(
        &mut self,
        ctx: &egui::Context,
        response: Result<Option<preview::PreviewResponse>>,
    ) {
        if !self.pending_video_initialization() {
            return;
        }
        let response = match response {
            Ok(Some(response)) => response,
            Ok(None) => return,
            Err(error) => {
                self.request_id = None;
                self.pending_request = None;
                self.game_model_pending = false;
                self.error = Some(format!("{error:#}"));
                self.playing = false;
                return;
            }
        };
        self.video_initialization.responses += 1;
        if !self.accepts(&response) {
            if self.request_id != Some(response.id) {
                self.video_initialization.rejected_id += 1;
            } else {
                self.video_initialization.rejected_source += 1;
            }
            return;
        }
        self.request_id = None;
        self.pending_request = None;
        self.pending_image_metadata = None;
        self.game_model_pending = false;
        // A movie request must never reach the generic Loaded/image uploader,
        // even if a malformed same-identity response carries another variant.
        match response.result {
            Ok(PreviewOutput::Video(resource)) => {
                self.accept_catalog(response.catalog);
                self.accept_video(*resource, ctx);
            }
            Err(error) => {
                self.accept_catalog(response.catalog);
                self.error = Some(format!("{error:#}"));
                self.playing = false;
            }
            Ok(_) => {
                self.error = Some(tr!(preview.video_request_returned_non_video_response).into());
                self.playing = false;
            }
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.sync_native_aircraft_request();
        if self.pending_video_initialization() {
            self.video_initialization.ui_polls += 1;
        }
        loop {
            let response = match self.service.try_recv() {
                Ok(Some(response)) => response,
                Ok(None) => break,
                Err(error) => {
                    if self.request_id.take().is_some() {
                        self.pending_request = None;
                        self.game_model_pending = false;
                        self.error = Some(format!("{error:#}"));
                        self.playing = false;
                    }
                    break;
                }
            };
            if self.pending_video_initialization() {
                self.receive_video_initialization(ctx, Ok(Some(response)));
                continue;
            }
            if !self.accepts(&response) {
                continue;
            }
            self.request_id = None;
            self.pending_request = None;
            self.pending_image_metadata = None;
            let game_model = std::mem::take(&mut self.game_model_pending);
            self.accept_catalog(response.catalog);
            let native_result = matches!(&response.result, Ok(PreviewOutput::VxlRaster(_)));
            match response.result {
                Ok(PreviewOutput::Thumbnail(_)) => unreachable!("thumbnails use their own service"),
                Ok(PreviewOutput::Catalog(_)) => {
                    if let Some(path) = &self.mix.file {
                        self.filters.source =
                            Some(CatalogSource::Mix(path.to_string_lossy().into()));
                    } else if !self.preferences.name.trim().is_empty()
                        && !self.preferences.name.starts_with('#')
                    {
                        let name = self.preferences.name.clone();
                        self.open_name(name, 0);
                    }
                }
                Ok(PreviewOutput::Video(resource)) => self.accept_video(*resource, ctx),
                Ok(PreviewOutput::Audio(resource)) => {
                    self.accept_audio(*resource, ctx);
                }
                Ok(PreviewOutput::Scene3d(scene)) => {
                    if game_model {
                        self.publish_game_model(scene);
                        continue;
                    }
                    self.displayed = None;
                    let requested = self.selection.as_ref().map_or(0, |s| s.index);
                    let mut view = view3d::View3d::new(scene);
                    view.frame = requested.min(view.scene.frame_count.saturating_sub(1));
                    self.manual_index = view.frame;
                    if let Some(selection) = &mut self.selection {
                        selection.index = view.frame;
                    }
                    self.view3d = Some(view);
                    self.presented_at = Instant::now();
                    let aircraft_glb = self.aircraft_view.as_ref().and_then(|aircraft| {
                        self.current_objects()
                            .and_then(|objects| objects.catalog.aircraft_appearance(&aircraft.id))
                            .filter(|appearance| {
                                appearance.model_source
                                    == ra2_map_assets::mission_resources::AircraftModelSource::Glb
                            })
                            .map(|appearance| (aircraft.id.clone(), appearance.art_section.clone()))
                    });
                    let vehicle_glb = self.vehicle_view.as_ref().and_then(|view| {
                        self.current_objects()
                            .and_then(|o| o.catalog.vehicle_appearance(&view.id))
                            .map(|a| (view.id.clone(), Some(a.art_section.clone())))
                    });
                    if let Some((id, section)) = aircraft_glb.or(vehicle_glb) {
                        if let Some(section) = section {
                            self.options3d.art_section = section;
                            self.request_game_model();
                        } else {
                            self.error = Some(format!(
                                "{}: {}",
                                id,
                                tr!(preview.rules_glb_no_art_section_identity)
                            ));
                        }
                    }
                }
                Ok(PreviewOutput::Loaded(loaded) | PreviewOutput::VxlRaster(loaded)) => {
                    let result = (|| -> Result<Displayed> {
                        let info = loaded.image.info;
                        let width = loaded.image.width;
                        let height = loaded.image.height;
                        let max = ctx.input(|i| i.max_texture_side);
                        ensure!(
                            width > 0
                                && height > 0
                                && width as usize <= max
                                && height as usize <= max,
                            tr!(preview.image_exceeds_texture_size_limit_max, max = max)
                        );
                        ensure!(
                            loaded.image.rgba.len() as u64
                                == u64::from(width) * u64::from(height) * 4,
                            tr!(common.invalid_decoded_image_length)
                        );
                        let color = egui::ColorImage::from_rgba_unmultiplied(
                            [width as usize, height as usize],
                            &loaded.image.rgba,
                        );
                        let texture =
                            ctx.load_texture("asset-preview", color, egui::TextureOptions::NEAREST);
                        let image = Arc::new(DecodedImage {
                            model_remap_gain: None,
                            info,
                            indices: loaded.indices,
                            rgba: loaded.image.rgba,
                        });
                        Ok(Displayed {
                            image,
                            texture,
                            metadata: loaded.metadata,
                            canvas: loaded.canvas,
                        })
                    })();
                    match result {
                        Ok(displayed) => {
                            if native_result {
                                self.native3d.accept(&displayed.metadata);
                            } else if self.object_view.is_none() {
                                if let Some(selection) = &mut self.selection {
                                    selection.index = displayed.metadata.index;
                                }
                                self.manual_index = displayed.metadata.index;
                            }
                            self.displayed = Some(displayed);
                            self.presented_at = Instant::now();
                        }
                        Err(error) => {
                            self.error = Some(format!("{error:#}"));
                            self.playing = false;
                        }
                    }
                }
                Err(error) => {
                    self.error = Some(format!("{error:#}"));
                    self.playing = false;
                }
            }
        }
        if let Some(result) = self.exporter.poll() {
            self.export_status = Some(match result {
                Ok(path) => tr!(preview.exported_path, path = path.display()),
                Err(error) => tr!(common.export_failed, error = error),
            });
        }
    }

    fn sync_source(&mut self, directory: &str, map_source: Option<&PreviewSource>) {
        if self.preferences.map_source && map_source.is_none() && self.followed_map.take().is_some()
        {
            self.unmount();
        }
        // Follow only a successfully published map, never a settings draft.
        if self.preferences.map_source
            && let Some(source) = map_source
            && self.followed_map.as_ref() != Some(source)
        {
            self.preferences.theater = source.theater.clone();
            self.followed_map = Some(source.clone());
            self.mount(source.clone(), false);
        }
        if self.source.is_none()
            && (!self.preferences.map_source || map_source.is_none())
            && !directory.trim().is_empty()
        {
            self.mount(
                PreviewSource {
                    directory: PathBuf::from(directory.trim()),
                    resources: None,
                    theater: self.preferences.theater.clone(),
                    bundled_ice: false,
                    revision: String::new(),
                },
                false,
            );
        }
    }
    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        directory: &mut String,
        map_source: Option<PreviewSource>,
    ) {
        self.preview_visible = true;
        if self
            .export_draw3d
            .as_ref()
            .is_some_and(|(frame, _)| *frame != ui.ctx().cumulative_frame_nr())
        {
            self.export_draw3d = None;
        }
        self.poll(ui.ctx());
        self.poll_placed(ui.ctx());
        self.sync_source(directory, map_source.as_ref());
        if let Some(request) = self.suspended_request.take()
            && self.request_id.is_none()
            && self.source.as_ref() == Some(&request.source)
        {
            self.submit(request.action, request.refresh, true);
        }
        egui::Panel::top("asset-browser-toolbar")
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 4)),
            )
            .show(ui, |ui| {
                self.toolbar(ui, directory, map_source.as_ref());
            });
        if self.source.is_none()
            && self.selection.is_none()
            && self.error.is_none()
            && self.notice.is_none()
        {
            self.canvas_rect = None;
            self.list_rect = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(theme::BACKGROUND))
                .show(ui, |ui| self.choose_source(ui, directory));
            return;
        }
        egui::Panel::left("asset-browser-list")
            .default_size(260.)
            .min_size(220.)
            .max_size(420.)
            .resizable(true)
            .frame(theme::panel_frame())
            .show(ui, |ui| {
                if self.placed_view.is_some() {
                    self.placed_library(ui);
                } else if self.object_view.is_some() {
                    self.object_library(ui);
                } else if self.vehicle_view.is_some() {
                    self.vehicle_library(ui);
                } else if self.aircraft_view.is_some() {
                    self.aircraft_library(ui);
                } else {
                    self.library(ui);
                }
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().inner_margin(8).fill(theme::BACKGROUND))
            .show(ui, |ui| {
                self.preview(ui);
            });
        if self.playing && self.request_id.is_none() && !self.native3d.enabled {
            let delay = self.frame_delay();
            let mut next_3d_frame = None;
            if let Some(view) = &mut self.view3d {
                if view.active_game().is_some() {
                    if view.game_can_play() {
                        if self.presented_at.elapsed() >= delay {
                            view.game_advance(1);
                            self.presented_at = Instant::now();
                        }
                    } else {
                        self.playing = false;
                    }
                } else if view.scene.model.is_some() {
                    view.model_advance(self.presented_at.elapsed().as_secs_f32());
                    self.presented_at = Instant::now();
                    ui.ctx().request_repaint_after(Duration::from_millis(16));
                } else if self.presented_at.elapsed() >= delay {
                    next_3d_frame = Some((view.frame + 1) % view.scene.frame_count.max(1));
                }
                ui.ctx()
                    .request_repaint_after(delay.saturating_sub(self.presented_at.elapsed()));
            }
            if let Some(next) = next_3d_frame {
                self.frame(next);
            }
            if let Some(displayed) = &self.displayed {
                if self.presented_at.elapsed() >= delay {
                    let indices = &displayed.metadata.available_indices;
                    if let Some(next) = neighbor(indices, displayed.metadata.index, 1, true) {
                        self.frame(next);
                    }
                } else {
                    ui.ctx()
                        .request_repaint_after(delay.saturating_sub(self.presented_at.elapsed()));
                }
            }
        }
        if self.exporter.busy() {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }
}

fn kind_for_name(name: &str) -> Option<AssetKind> {
    AssetKind::from_name(name)
}
fn neighbor(indices: &[usize], index: usize, direction: i32, wrap: bool) -> Option<usize> {
    if indices.len() < 2 {
        return None;
    }
    if direction > 0 {
        indices
            .iter()
            .copied()
            .find(|next| *next > index)
            .or_else(|| wrap.then(|| indices[0]))
    } else {
        indices
            .iter()
            .rev()
            .copied()
            .find(|previous| *previous < index)
            .or_else(|| wrap.then(|| indices[indices.len() - 1]))
    }
}
fn nearest_index(indices: &[usize], index: usize) -> usize {
    indices
        .iter()
        .copied()
        .min_by_key(|candidate| candidate.abs_diff(index))
        .unwrap_or(index)
}
fn export_filename(metadata: &PreviewMetadata) -> String {
    let safe: String = metadata
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("{safe}-{:04}.png", metadata.index)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[cfg(feature = "smoke-test")]
mod video_initialization_tests;
