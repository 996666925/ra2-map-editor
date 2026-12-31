//! Switching libraries discards the selection. Selecting another item in the
//! same library keeps the search, and changing a frame keeps the camera.
use super::*;

/// The active library owns its list state. Aircraft and vehicles both use
/// the file renderer, but only one Rules identity can own a model.
#[derive(Default)]
pub(super) enum PreviewMode {
    #[default]
    Files,
    Infantry(object_preview::ObjectView),
    Aircraft(object_preview::AircraftView),
    Vehicle(vehicle_preview::VehicleView),
    Placed(Box<placed_objects::PlacedView>),
}

impl PreviewMode {
    pub(super) fn aircraft(&self) -> Option<&object_preview::AircraftView> {
        match self {
            Self::Aircraft(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn aircraft_mut(&mut self) -> Option<&mut object_preview::AircraftView> {
        match self {
            Self::Aircraft(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn vehicle(&self) -> Option<&vehicle_preview::VehicleView> {
        match self {
            Self::Vehicle(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn vehicle_mut(&mut self) -> Option<&mut vehicle_preview::VehicleView> {
        match self {
            Self::Vehicle(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn infantry(&self) -> Option<&object_preview::ObjectView> {
        match self {
            Self::Infantry(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn infantry_mut(&mut self) -> Option<&mut object_preview::ObjectView> {
        match self {
            Self::Infantry(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn placed(&self) -> Option<&placed_objects::PlacedView> {
        match self {
            Self::Placed(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn placed_mut(&mut self) -> Option<&mut placed_objects::PlacedView> {
        match self {
            Self::Placed(view) => Some(view),
            _ => None,
        }
    }
}

/// Transport belongs to decoded media, independent of the selected file
/// while a worker is still loading it.
#[derive(Default)]
pub(super) enum MediaView {
    #[default]
    None,
    Audio(Box<audio::AudioView>),
    Video(video::VideoView),
}

impl MediaView {
    pub(super) fn audio(&self) -> Option<&audio::AudioView> {
        match self {
            Self::Audio(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn audio_mut(&mut self) -> Option<&mut audio::AudioView> {
        match self {
            Self::Audio(view) => Some(view),
            _ => None,
        }
    }

    pub(super) fn video(&self) -> Option<&video::VideoView> {
        match self {
            Self::Video(view) => Some(view),
            _ => None,
        }
    }
}

impl Browser {
    pub(crate) fn hide(&mut self) {
        // The map calls this every frame. Cancel once per visible -> hidden
        // transition, or once if an explicit off-screen request was queued.
        if self.preview_visible || self.request_id.is_some() {
            self.thumbnails.suspend();
            self.suspended_request = self.finish_primary();
            self.service.cancel();
        }
        self.preview_visible = false;
        self.pause();
    }

    pub(crate) fn pause(&mut self) {
        self.suspend_placed();
        self.native_context.invalidate();
        if let Some(view) = self.media.video() {
            view.pause();
        }
        self.pause_audio();
        self.playing = false;
        self.export_draw3d = None;
    }

    pub(super) fn submit(&mut self, action: PreviewAction, refresh: bool, preserve_view: bool) {
        self.suspended_request = None;
        self.finish_primary();
        if preserve_view {
            self.clear_native_context();
            self.error = None;
            self.notice = None;
        } else {
            self.clear_content();
        }
        let Some(source) = self.source.clone() else {
            return;
        };
        if let PreviewAction::Scene3d(selection) = &action {
            self.selection3d = Some(selection.clone());
        }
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
            }
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                self.playing = false;
            }
        }
    }

    pub(super) fn finish_primary(&mut self) -> Option<PreviewRequest> {
        self.request_id = None;
        self.pending_image_metadata = None;
        self.pending_request.take()
    }

    pub(super) fn cancel_primary(&mut self) {
        self.finish_primary();
        self.suspended_request = None;
        self.service.cancel();
    }

    pub(super) fn game_model_pending(&self) -> bool {
        self.pending_request
            .as_ref()
            .is_some_and(|request| matches!(request.action, PreviewAction::GameModel3d(_)))
    }

    /// Discard the current output without losing the selection needed for a
    /// retry. A native voxel raster can share a live 3D scene with the viewer.
    fn clear_content(&mut self) {
        self.media = MediaView::None;
        if let Some(playback) = &self.audio_playback {
            playback.clear();
        }
        self.clear_native_context();
        self.selection3d = None;
        self.displayed = None;
        self.view3d = None;
        self.native3d = Default::default();
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.export_status = None;
        self.playing = false;
        self.error = None;
        self.notice = None;
        self.canvas_rect = None;
        self.camera.reset_fit();
    }

    pub(super) fn clear_selection(&mut self) {
        self.cancel_primary();
        self.selection = None;
        self.clear_content();
    }

    pub(super) fn switch_mode(&mut self, next: PreviewMode) {
        if matches!(self.mode, PreviewMode::Placed(_))
            && let Some(service) = &self.placed_service
        {
            service.cancel();
        }
        self.mode = next;
        self.list_rect = None;
        self.clear_selection();
    }
}
