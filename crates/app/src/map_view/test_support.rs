//! Shared CPU-only MapView fixture.
use super::*;

pub(crate) fn set_canvas_size(view: &mut MapView, size: egui::Vec2) {
    view.workbench.canvas_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size));
}

pub(crate) fn view() -> (MapView, PathBuf) {
    let (editor, ctx, root) = crate::test_support::editor();
    let view = MapView {
        workbench: Default::default(),
        #[cfg(feature = "smoke-test")]
        p2: Default::default(),
        #[cfg(feature = "smoke-test")]
        ui_smoke: Default::default(),
        #[cfg(feature = "smoke-test")]
        p2_playtest: false,
        editor,
        pending: None,
        leave_after_save: false,
        allow_close: false,
        loader: MapLoader::new(ctx).unwrap(),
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
    };
    (view, root)
}
