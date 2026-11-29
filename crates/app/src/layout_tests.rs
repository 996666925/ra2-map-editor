//! Exercise the production forms without a native window or game installation.
use super::*;
use crate::{editing::tests::terrain_scene, ui_theme as theme};
use egui_kittest::kittest::Queryable as _;

fn setup(ctx: &egui::Context) {
    theme::install(ctx);
    ctx.add_font_provider(Arc::new(
        egui_system_font_provider::SystemFontProvider::new(),
    ));
}

pub(super) fn view() -> (MapView, PathBuf) {
    let (editor, ctx, root) = crate::editing::tests::editor();
    let view = MapView {
        workbench: Default::default(),
        p2: Default::default(),
        ui_smoke: Default::default(),
        p2_playtest: false,
        editor,
        pending: None,
        leave_after_save: false,
        allow_close: false,
        loader: MapLoader::new(ctx).unwrap(),
        generation: 0,
        loading: false,
        map_resources_refresh: false,
        error: None,
        name: String::new(),
        scene: None,
        gpu: None,
        target: None,
        cut_preview: None,
        zoom: 1.,
        center: egui::Pos2::ZERO,
        fit: true,
        selected: None,
        hover: None,
        status: String::new(),
        verified: false,
        screenshot_requested: false,
        started: Instant::now(),
        stage: "",
        timings: Default::default(),
        loading_ticks: 0,
        last_loading_tick: None,
        max_loading_gap_ms: 0.,
        max_poll_ms: 0.,
        loading_ui_frames: 0,
        directory: PathBuf::new(),
        smoke_loads: Vec::new(),
    };
    (view, root)
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn mission_refresh_preserves_gpu_and_viewport_bindings_through_history() {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let config = egui_wgpu::WgpuConfiguration::default();
    let mut future = std::pin::pin!(egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        Default::default()
    ));
    let state = loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => break result.expect("GPU adapter"),
            std::task::Poll::Pending => std::thread::park(),
        }
    };
    let fixture = crate::test_support::map_loader_fixture();
    let path = fixture.0.join("gpu.map");
    std::fs::write(
        &path,
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let ctx = egui::Context::default();
    let (mut view, root) = view();
    view.loader = MapLoader::with_gpu(ctx.clone(), state.clone()).unwrap();
    view.open_now(fixture.0.clone(), path.to_string_lossy().into_owned());
    let wait = |view: &mut MapView| {
        let deadline = Instant::now() + Duration::from_secs(20);
        while view.loading || view.editor.refresh {
            view.poll(&ctx);
            assert!(Instant::now() < deadline, "preview worker timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(view.error.is_none(), "{:?}", view.error);
    };
    wait(&mut view);
    let gpu = view.gpu.as_ref().unwrap().clone();
    let target = gpu.target(&state.device, [128, 128]);
    view.target = Some(target.clone());
    view.editor
        .doc
        .as_mut()
        .unwrap()
        .set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    view.editor.commit(view.scene.as_ref().unwrap(), "event");
    for action in 0..3 {
        if action > 0 {
            view.editor
                .history(action == 2, view.scene.as_ref().unwrap());
        }
        wait(&mut view);
        assert!(view.timings.visual_reused);
        assert_eq!(view.timings.uploaded_instance_bytes, 0);
        assert_eq!(view.timings.gpu_prepare_ms, 0.);
        assert!(Arc::ptr_eq(view.gpu.as_ref().unwrap(), &gpu));
        assert!(Arc::ptr_eq(view.target.as_ref().unwrap(), &target));
    }
    view.editor
        .doc
        .as_mut()
        .unwrap()
        .set_ini("Lighting", "Ambient", Some(b"0.5".to_vec()))
        .unwrap();
    view.editor.commit(view.scene.as_ref().unwrap(), "lighting");
    wait(&mut view);
    assert!(!view.timings.visual_reused);
    assert!(!Arc::ptr_eq(view.gpu.as_ref().unwrap(), &gpu));
    assert!(view.target.is_none());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

fn flat_authoring_view() -> (MapView, MapScene, PathBuf) {
    flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_authoring())
}

fn authoring_fixture_with_pickable_ground() -> ra2_map_assets::test_support::Fixture {
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    // The default fixture uses a tiny TMP. Use a full diamond so the 3D
    // terrain picker can hit the original cell centers.
    let mut tmp: Vec<u8> = [1u32, 1, 60, 30, 20]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    tmp.resize(72, 0);
    tmp.resize(72 + 900, 1);
    std::fs::write(fixture.0.join("clear01.tem"), tmp).unwrap();
    fixture
}

fn flat_authoring_view_with(
    fixture: ra2_map_assets::test_support::Fixture,
) -> (MapView, MapScene, PathBuf) {
    let (mut view, root) = view();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "flat.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    view.editor.attach(&scene);
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Plateau);
    view.editor.flat_view = true;
    view.center = crate::flat_view::position([35, 35]);
    view.zoom = 1.;
    view.fit = false;
    view.scene = Some(scene.clone());
    (view, scene, root)
}

#[test]
fn map_canvas_double_click_keeps_camera_and_home_fits_map() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let (mut view, root) = view();
    let scene = terrain_scene();
    let bounds = scene.bounds;
    view.editor.attach(&scene);
    view.editor.activate_tool(crate::editing::Tool::Select);
    view.scene = Some(scene);
    let center = bounds.center() + egui::vec2(10., 20.);
    let zoom = 2.;
    view.center = center;
    view.zoom = zoom;
    view.fit = false;

    let frame = |view: &mut MapView, time, events| {
        crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
    };
    frame(&mut view, 0., vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let pos = rect.center();
    for (time, pressed) in [(0.1, true), (0.12, false), (0.2, true), (0.22, false)] {
        frame(
            &mut view,
            time,
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
        );
    }
    assert_eq!(view.center, center);
    assert_eq!(view.zoom, zoom);

    frame(
        &mut view,
        0.3,
        vec![egui::Event::Key {
            key: egui::Key::Home,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }],
    );
    assert_eq!(view.center, bounds.center());
    assert_ne!(view.zoom, zoom);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flatten_canvas_routes_arrows_to_height_and_keeps_wheel_zoom_without_terrain_edits() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let (mut view, _, root) = flat_authoring_view();
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Flatten);
    view.editor.smooth_heights = false;
    view.editor.auto_lat = false;
    flat_frame(&mut view, &ctx, None, None, None);
    flat_frame(
        &mut view,
        &ctx,
        Some([35, 35]),
        None,
        Some(egui::Key::ArrowUp),
    );
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .terrain([35, 35])
            .unwrap()
            .level,
        5
    );
    assert_eq!(view.zoom, 1.);
    let wheel = |view: &mut MapView, modifiers| {
        let rect = view.workbench.canvas_rect.unwrap();
        let camera = crate::camera::MapCamera {
            center: view.center,
            zoom: view.zoom,
        };
        let pos = rect.min
            + (crate::flat_view::position([35, 35]) - camera.world_rect(rect).min) * camera.zoom;
        crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events: vec![
                    egui::Event::ModifiersChanged(modifiers),
                    egui::Event::PointerMoved(pos),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0., 120.),
                        modifiers,
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                    },
                ],
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
    };
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    wheel(&mut view, egui::Modifiers::NONE);
    assert!(view.zoom > 1.);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    let zoom = view.zoom;
    wheel(&mut view, egui::Modifiers::CTRL);
    assert!(view.zoom > zoom);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

fn flat_frame(
    view: &mut MapView,
    ctx: &egui::Context,
    at: Option<[u16; 2]>,
    button: Option<bool>,
    key: Option<egui::Key>,
) {
    flat_frame_button(
        view,
        ctx,
        at,
        button.map(|pressed| (egui::PointerButton::Primary, pressed)),
        key,
    );
}

fn flat_frame_button(
    view: &mut MapView,
    ctx: &egui::Context,
    at: Option<[u16; 2]>,
    button: Option<(egui::PointerButton, bool)>,
    key: Option<egui::Key>,
) {
    canvas_frame_button(view, ctx, at.map(|at| (at, 0)), button, key);
}

fn canvas_frame_button(
    view: &mut MapView,
    ctx: &egui::Context,
    at: Option<([u16; 2], u8)>,
    button: Option<(egui::PointerButton, bool)>,
    key: Option<egui::Key>,
) {
    let mut events = Vec::new();
    if let Some((at, level)) = at {
        let rect = view.workbench.canvas_rect.unwrap();
        let camera = crate::camera::MapCamera {
            center: view.center,
            zoom: view.zoom,
        };
        let world = crate::flat_view::position(at)
            - egui::vec2(
                0.,
                f32::from(level) * vera20k_core::map::terrain::HEIGHT_STEP,
            );
        let pos = rect.min + (world - camera.world_rect(rect).min) * camera.zoom;
        events.push(egui::Event::PointerMoved(pos));
        if let Some((button, pressed)) = button {
            events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers: Default::default(),
            });
        }
    }
    if let Some(key) = key {
        events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        });
        events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed: false,
            repeat: false,
            modifiers: Default::default(),
        });
    }
    crate::test_support::run_ui(
        ctx,
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            events,
            ..Default::default()
        },
        |ui| view.canvas_inner(ui, None),
    );
}

#[test]
fn waypoint_canvas_click_move_cancel_history_and_reopen_preserve_identity() {
    use crate::editing::Tool;

    fn frame(view: &mut MapView, ctx: &egui::Context, events: Vec<egui::Event>) {
        crate::test_support::run_ui(
            ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
    }
    fn button(pos: egui::Pos2, button: egui::PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: Default::default(),
        }
    }
    let (mut view, scene, root) = flat_authoring_view();
    view.editor.flat_view = false;
    view.editor.activate_tool(Tool::Select);
    view.editor.waypoint = 7; // Moving the clicked waypoint must ignore this palette index.
    let origin = [35, 35];
    let destination = [40, 37];
    let doc = view.editor.doc.as_mut().unwrap();
    doc.waypoint(42, origin).unwrap();
    doc.set_ini("ScriptTypes", "0", Some(b"route".to_vec()))
        .unwrap();
    doc.set_ini("route", "0", Some(b"3,42".to_vec())).unwrap();
    view.editor.commit(&scene, "fixture waypoint and route");
    let id = view
        .editor
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let ctx = egui::Context::default();
    frame(&mut view, &ctx, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let camera = crate::camera::MapCamera {
        center: view.center,
        zoom: view.zoom,
    };
    let marker = view
        .editor
        .marker_cache
        .markers
        .iter()
        .find(|m| m.id == id)
        .unwrap();
    let start = rect.min + (marker.origin - camera.world_rect(rect).min) * camera.zoom;
    let cell = scene
        .cells
        .iter()
        .find(|c| [c.rx, c.ry] == destination)
        .unwrap();
    // The fixture's TMP is only a few pixels wide; use one of its visible texels.
    let target_world = scene.cell_rect(cell).unwrap().min + egui::vec2(1., 0.);
    assert_eq!(
        scene
            .pick(target_world)
            .map(|i| [scene.cells[i].rx, scene.cells[i].ry]),
        Some(destination)
    );
    let target = rect.min + (target_world - camera.world_rect(rect).min) * camera.zoom;

    // Cancel through both production input paths; hovering and release never write.
    for cancel_with_escape in [true, false] {
        frame(
            &mut view,
            &ctx,
            vec![
                egui::Event::PointerMoved(start),
                button(start, egui::PointerButton::Primary, true),
            ],
        );
        assert_eq!(view.editor.selected, Some(id));
        assert_eq!(view.editor.tool, Tool::Move);
        frame(
            &mut view,
            &ctx,
            vec![button(start, egui::PointerButton::Primary, false)],
        );
        frame(&mut view, &ctx, vec![egui::Event::PointerMoved(target)]);
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        let cancel = if cancel_with_escape {
            vec![
                egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                },
                egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: false,
                    repeat: false,
                    modifiers: Default::default(),
                },
            ]
        } else {
            vec![
                button(target, egui::PointerButton::Secondary, true),
                button(target, egui::PointerButton::Secondary, false),
            ]
        };
        frame(&mut view, &ctx, cancel);
        assert_eq!(view.editor.tool, Tool::Select);
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
    }
    frame(
        &mut view,
        &ctx,
        vec![
            egui::Event::PointerMoved(start),
            button(start, egui::PointerButton::Primary, true),
        ],
    );
    frame(
        &mut view,
        &ctx,
        vec![button(start, egui::PointerButton::Primary, false)],
    );
    frame(&mut view, &ctx, vec![egui::Event::PointerMoved(target)]);
    frame(
        &mut view,
        &ctx,
        vec![button(target, egui::PointerButton::Primary, true)],
    );
    frame(
        &mut view,
        &ctx,
        vec![button(target, egui::PointerButton::Primary, false)],
    );
    assert_eq!(view.editor.tool, Tool::Select);
    assert_eq!(view.editor.selected, Some(id));
    assert_eq!(view.editor.records[&id].cell(), Some(destination));
    assert_eq!(view.editor.records[&id].key, "42");
    assert_eq!(view.editor.waypoint, 7);
    let after = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    assert_ne!(after, before);
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    view.editor.history(true, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    let path = root.join("moved-waypoint.map");
    std::fs::write(&path, &after).unwrap();
    let (source, _) = crate::map::SourceMap::parse(
        "moved.map".into(),
        "test".into(),
        std::fs::read(path).unwrap(),
    )
    .unwrap();
    let reopened = crate::document::MapDocument::new(source.edit_base.unwrap());
    assert_eq!(reopened.ini_text("route", "0"), "3,42");
    assert_eq!(
        reopened
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
            .unwrap()
            .1
            .cell(),
        Some(destination)
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_terrain_canvas_drag_preview_commit_and_history_share_exact_cells() {
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    flat_frame(&mut view, &ctx, Some([30, 30]), Some(true), None);
    flat_frame(&mut view, &ctx, Some([42, 42]), None, Some(egui::Key::F2));
    assert!(view.editor.flat_view, "a drag must not change projection");
    assert_eq!(
        view.hover.map(|i| [scene.cells[i].rx, scene.cells[i].ry]),
        Some([42, 42])
    );
    let plan = view.editor.plateau_preview_plan(&scene, [42, 42]).unwrap();
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    flat_frame(&mut view, &ctx, Some([42, 42]), Some(false), None);
    assert!(
        !view.editor.status.starts_with("本笔未修改"),
        "{}",
        view.editor.status
    );
    for (&at, &value) in &plan.edits {
        assert_eq!(view.editor.doc.as_ref().unwrap().terrain(at), Some(value));
    }
    let after = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    view.editor.history(true, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(!view.editor.flat_view);
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(view.editor.flat_view);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    flat_frame(&mut view, &ctx, Some([30, 30]), Some(true), None);
    flat_frame(
        &mut view,
        &ctx,
        Some([42, 42]),
        None,
        Some(egui::Key::Escape),
    );
    flat_frame(&mut view, &ctx, Some([42, 42]), Some(false), None);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    view.editor.tool = crate::editing::Tool::Region;
    flat_frame(&mut view, &ctx, None, None, None);
    assert!(
        !view.editor.flat_view,
        "region tools must use their own projection"
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_canvas_release_beyond_map_and_viewport_crops_the_full_stroke() {
    use ra2_map_scene::{cliff_authoring, terrain_tools::TerrainMode};

    let (mut view, scene, root) = flat_authoring_view();
    view.editor.activate_terrain_mode(TerrainMode::CliffFront);
    view.center = crate::flat_view::position([49, 49]);
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    let rect = view.workbench.canvas_rect.unwrap();
    let camera = crate::camera::MapCamera {
        center: view.center,
        zoom: view.zoom,
    };
    let start = [47, 47];
    let last_visible = [52, 52];
    let end = [68, 68];
    let end_pos =
        rect.min + (crate::flat_view::position(end) - camera.world_rect(rect).min) * camera.zoom;
    assert!(!rect.contains(end_pos));
    let doc = view.editor.doc.as_ref().unwrap();
    assert!(doc.check_cell(end).is_err());
    let before = doc.snapshot().bytes().unwrap();
    let expected = cliff_authoring::line(doc, &scene, start, end, 4, false).unwrap();
    let short = cliff_authoring::line(doc, &scene, start, last_visible, 4, false).unwrap();
    assert!(expected.interior.iter().any(|at| at[0] + at[1] == 120));
    assert!(expected.edits.len() > short.edits.len());

    flat_frame(&mut view, &ctx, Some(start), None, None);
    flat_frame(&mut view, &ctx, Some(start), Some(true), None);
    flat_frame(&mut view, &ctx, Some(last_visible), None, None);
    assert!(view.editor.stroking);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    flat_frame(&mut view, &ctx, Some(end), Some(false), None);

    assert!(view.hover.is_none());
    assert!(!view.editor.stroking);
    assert_eq!(
        view.editor.feedback,
        expected.edits.keys().copied().collect()
    );
    let doc = view.editor.doc.as_ref().unwrap();
    for (&at, &value) in &expected.edits {
        assert!(doc.check_cell(at).is_ok());
        assert_eq!(doc.terrain(at), Some(value));
    }
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_canvas_crops_each_map_edge_and_supports_cancel_reentry_and_redo() {
    use ra2_map_scene::{cliff_authoring, terrain_tools::TerrainMode};

    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    let start = [40, 40];
    view.center = crate::flat_view::position(start);
    view.zoom = 0.22;
    flat_frame(&mut view, &ctx, None, None, None);
    let bytes = |view: &MapView| {
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    let before = bytes(&view);
    for (side, end) in [[16, 16], [68, 68], [14, 66], [66, 14]]
        .into_iter()
        .enumerate()
    {
        for back in [false, true] {
            view.editor.activate_terrain_mode(if back {
                TerrainMode::CliffBack
            } else {
                TerrainMode::CliffFront
            });
            let doc = view.editor.doc.as_ref().unwrap();
            assert!(doc.check_cell(end).is_err());
            let expected = cliff_authoring::line(doc, &scene, start, end, 4, back).unwrap();
            assert!(expected.interior.iter().any(|&[x, y]| match side {
                0 => x + y == 41,
                1 => x + y == 120,
                2 => y - x == 39,
                3 => x - y == 39,
                _ => unreachable!(),
            }));
            assert!(expected.edits.keys().all(|&at| doc.check_cell(at).is_ok()));
            flat_frame(&mut view, &ctx, Some(start), None, None);
            flat_frame(&mut view, &ctx, Some(start), Some(true), None);
            flat_frame(&mut view, &ctx, Some(end), None, None);
            assert!(view.hover.is_none() && view.editor.stroking);
            assert_eq!(bytes(&view), before);
            flat_frame(&mut view, &ctx, Some(end), Some(false), None);
            assert_eq!(
                view.editor.feedback,
                expected.edits.keys().copied().collect()
            );
            let after = bytes(&view);
            let (reopened, _) =
                crate::map::SourceMap::parse("edge.map".into(), "test".into(), after.clone())
                    .unwrap();
            let reopened = crate::document::MapDocument::new(reopened.edit_base.unwrap());
            for (&at, &value) in &expected.edits {
                assert_eq!(reopened.terrain(at), Some(value), "{at:?}");
            }
            view.editor.history(false, &scene);
            assert_eq!(bytes(&view), before);
            view.editor.history(true, &scene);
            assert_eq!(bytes(&view), after);
            view.editor.history(false, &scene);
        }
    }

    view.editor.activate_terrain_mode(TerrainMode::CliffFront);
    let outside = [68, 68];
    let inside = [48, 48];
    flat_frame(&mut view, &ctx, Some(start), None, None);
    flat_frame(&mut view, &ctx, Some(start), Some(true), None);
    flat_frame(
        &mut view,
        &ctx,
        Some(outside),
        None,
        Some(egui::Key::Escape),
    );
    flat_frame(&mut view, &ctx, Some(outside), Some(false), None);
    assert_eq!(bytes(&view), before);
    assert!(!view.editor.stroking);

    let expected = cliff_authoring::line(
        view.editor.doc.as_ref().unwrap(),
        &scene,
        start,
        inside,
        4,
        false,
    )
    .unwrap();
    flat_frame(&mut view, &ctx, Some(start), None, None);
    flat_frame(&mut view, &ctx, Some(start), Some(true), None);
    flat_frame(&mut view, &ctx, Some(outside), None, None);
    flat_frame(&mut view, &ctx, Some(inside), None, None);
    assert_eq!(
        view.hover.map(|i| [scene.cells[i].rx, scene.cells[i].ry]),
        Some(inside)
    );
    flat_frame(&mut view, &ctx, Some(inside), Some(false), None);
    assert_eq!(
        view.editor.feedback,
        expected.edits.keys().copied().collect()
    );
    view.editor.history(false, &scene);
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn whole_template_canvas_drag_skips_incomplete_edge_placements() {
    use ra2_map_scene::terrain_tools::{self, TerrainMode};

    let (mut view, scene, root) = flat_authoring_view();
    view.editor.activate_terrain_mode(TerrainMode::Template);
    let brush = scene
        .brushes
        .iter()
        .position(|brush| {
            let template = &scene.palette.templates[&(brush.key.tile_id, 0)];
            brush.key.variant == 0
                && brush.key.sub_tile == 0
                && template.cells.iter().flatten().count() > 1
        })
        .unwrap();
    view.editor.brush = brush;
    view.editor.template_level = Some(4);
    view.editor.auto_lat = false;
    let ctx = egui::Context::default();
    view.center = crate::flat_view::position([58, 58]);
    view.zoom = 0.7;
    flat_frame(&mut view, &ctx, None, None, None);

    let start = [52, 52];
    let edge = [60, 60];
    let end = [64, 64];
    let doc = view.editor.doc.as_ref().unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let brush = &scene.brushes[brush];
    let start_stamp =
        terrain_tools::template_placement(doc, &scene, brush, start, Some(4)).unwrap();
    assert!(doc.check_cell(edge).is_ok());
    assert!(
        terrain_tools::footprint(&scene, brush, edge)
            .unwrap()
            .iter()
            .any(|&(cell, _, _)| doc.check_cell(cell).is_err())
    );
    flat_frame(&mut view, &ctx, Some(start), None, None);
    flat_frame(&mut view, &ctx, Some(start), Some(true), None);
    flat_frame(&mut view, &ctx, Some(end), Some(false), None);
    let doc = view.editor.doc.as_ref().unwrap();
    for (at, terrain) in start_stamp {
        assert_eq!(doc.terrain(at), Some(terrain));
    }
    assert!(
        view.editor
            .feedback
            .iter()
            .all(|&at| doc.check_cell(at).is_ok())
    );
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlay_canvas_drag_keeps_tracking_outside_the_map() {
    let (mut view, scene, root) =
        flat_authoring_view_with(authoring_fixture_with_pickable_ground());
    view.editor.activate_tool(crate::editing::Tool::Erase);
    // Erase normally has nothing to remove on a new map. Seed cells that
    // the off-map endpoint, and not the last hovered cell, will reach.
    let start = [54, 54];
    let path = [[54, 54], [55, 55], [60, 60]];
    let doc = view.editor.doc.as_mut().unwrap();
    use crate::document::{Target, Value};
    for at in path {
        doc.set(Target::Overlay(at), Some(Value::Overlay(0, 0)))
            .unwrap();
    }
    doc.commit("overlay fixture");
    view.editor.flat_view = false;
    let project = |[x, y]: [u16; 2]| {
        let (x, y) = vera20k_core::map::terrain::iso_to_screen(x, y, 4);
        egui::pos2(x + 30., y + 15.)
    };
    view.center = project([58, 58]);
    let ctx = egui::Context::default();
    let frame = |view: &mut MapView, events| {
        crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
    };
    frame(&mut view, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let camera = crate::camera::MapCamera {
        center: view.center,
        zoom: view.zoom,
    };
    let screen_pos = |at| rect.min + (project(at) - camera.world_rect(rect).min) * camera.zoom;
    let start_pos = screen_pos(start);
    let end_pos = screen_pos([61, 61]);
    assert!(rect.contains(end_pos));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut view, vec![egui::Event::PointerMoved(start_pos)]);
    frame(&mut view, vec![button(start_pos, true)]);
    frame(&mut view, vec![egui::Event::PointerMoved(end_pos)]);
    assert!(view.hover.is_none());
    assert!(view.editor.stroking);
    frame(&mut view, vec![button(end_pos, false)]);
    for at in path {
        assert_eq!(view.editor.doc.as_ref().unwrap().overlay(at), (255, 0));
    }
    view.editor.history(false, &scene);
    for at in path {
        assert_eq!(view.editor.doc.as_ref().unwrap().overlay(at), (0, 0));
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_polyline_canvas_clicks_preview_close_enter_and_cancel_use_one_transaction() {
    use ra2_map_scene::terrain_tools::TerrainMode;
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    view.editor
        .activate_terrain_mode(TerrainMode::CliffPolyline);
    flat_frame(&mut view, &ctx, None, None, None);
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for closed in [false, true] {
        let path = if closed {
            vec![[30, 30], [44, 30], [44, 44], [30, 44]]
        } else {
            vec![[30, 30], [44, 30], [44, 44]]
        };
        for &at in &path {
            flat_frame(&mut view, &ctx, Some(at), Some(true), None);
            flat_frame(&mut view, &ctx, Some(at), Some(false), None);
            assert!(view.editor.stroking);
            assert_eq!(
                view.editor
                    .doc
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
        }
        let end = if closed {
            path[0]
        } else {
            *path.last().unwrap()
        };
        flat_frame(&mut view, &ctx, Some(end), None, None);
        let p = view.editor.plateau_preview_plan(&scene, end).unwrap();
        assert_eq!(p.interior.is_empty(), !closed);
        if closed {
            flat_frame(&mut view, &ctx, Some(end), Some(true), None);
            flat_frame(&mut view, &ctx, Some(end), Some(false), None);
        } else {
            flat_frame(&mut view, &ctx, Some(end), None, Some(egui::Key::Enter));
        }
        assert!(!view.editor.stroking, "{}", view.editor.status);
        for (&at, &v) in &p.edits {
            assert_eq!(view.editor.doc.as_ref().unwrap().terrain(at), Some(v));
        }
        view.editor.history(false, &scene);
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
    }
    flat_frame(&mut view, &ctx, Some([30, 30]), Some(true), None);
    flat_frame(&mut view, &ctx, Some([30, 30]), Some(false), None);
    flat_frame(
        &mut view,
        &ctx,
        Some([44, 30]),
        None,
        Some(egui::Key::Escape),
    );
    assert!(!view.editor.stroking);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn plateau_cut_rectangle_canvas_tracks_the_original_surface() {
    use ra2_map_scene::{cliff_authoring, cliff_tools, terrain_tools::TerrainMode};
    use vera20k_core::map::terrain::iso_to_screen;

    let (mut view, scene, root) = flat_authoring_view();
    let doc = view.editor.doc.as_mut().unwrap();
    cliff_authoring::reshape(
        doc,
        &scene,
        cliff_tools::rectangle([26, 26], [49, 49]),
        4,
        false,
    )
    .unwrap()
    .apply(doc)
    .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let fixture = authoring_fixture_with_pickable_ground();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "plateau.map",
        "test".into(),
        before.clone(),
        Instant::now(),
    )
    .unwrap();
    view.editor.attach(&scene);
    view.editor.activate_terrain_mode(TerrainMode::PlateauCut);
    view.editor.flat_view = false;
    view.scene = Some(scene.clone());
    view.zoom = 0.75;
    let ctx = egui::Context::default();
    setup(&ctx);
    let frame = |view: &mut MapView, events| {
        crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        )
    };
    frame(&mut view, vec![]);
    let rect = view.workbench.canvas_rect.unwrap();
    let world = crate::camera::MapCamera {
        center: view.center,
        zoom: view.zoom,
    }
    .world_rect(rect);
    let project = |[x, y]: [u16; 2], height| {
        let (x, y) = iso_to_screen(x, y, height);
        rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * 0.75
    };
    let (start, end) = ([38, 34], [53, 53]);
    let (start_pos, end_pos) = (project(start, 8), project(end, 4));
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let marker_at = |output: &egui::FullOutput, pos: egui::Pos2| {
        output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Circle(circle)
                if circle.fill == egui::Color32::YELLOW && circle.center.distance(pos) < 0.01)
        })
    };
    frame(&mut view, vec![egui::Event::PointerMoved(start_pos)]);
    let press = frame(&mut view, vec![button(start_pos, true)]);
    assert!(view.editor.stroking);
    assert!(
        marker_at(&press, start_pos),
        "draw the anchor on the press frame"
    );
    let drag = frame(&mut view, vec![egui::Event::PointerMoved(end_pos)]);
    assert!(marker_at(&drag, start_pos));
    assert!(marker_at(&drag, end_pos));
    assert!(!marker_at(&drag, project(start, 4)));
    assert!(drag.shapes.iter().any(|shape| {
        matches!(&shape.shape, egui::Shape::LineSegment { stroke, .. }
            if stroke.color == egui::Color32::YELLOW)
    }));
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    let plan = view.editor.plateau_preview_plan(&scene, end).unwrap();
    let release = frame(&mut view, vec![button(end_pos, false)]);
    assert!(!marker_at(&release, start_pos));
    assert!(!view.editor.stroking);
    let doc = view.editor.doc.as_ref().unwrap();
    for (&at, &value) in &plan.edits {
        assert_eq!(doc.terrain(at), Some(value), "{at:?}");
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn plateau_cut_canvas_right_click_cancels_before_second_click_commits() {
    use egui_kittest::kittest::Queryable as _;
    use ra2_map_scene::{cliff_authoring, cliff_tools, terrain_tools::TerrainMode};
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    let doc = view.editor.doc.as_mut().unwrap();
    cliff_authoring::reshape(
        doc,
        &scene,
        cliff_tools::rectangle([26, 26], [49, 49]),
        4,
        false,
    )
    .unwrap()
    .apply(doc)
    .unwrap();
    view.editor.commit(&scene, TerrainMode::Plateau.name());
    let bytes = |view: &MapView| {
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    let before = bytes(&view);
    view.editor.activate_terrain_mode(TerrainMode::PlateauCut);
    let mut options = egui_kittest::Harness::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .build_ui(|ui| view.editor.tool_options(ui, &scene));
    options.get_by_label("两点切线").click();
    options.run();
    drop(options);
    view.zoom = 0.4;
    flat_frame(&mut view, &ctx, None, None, None);

    let (start, end) = ([37, 20], [37, 79]);
    assert!(!view.editor.doc.as_ref().unwrap().contains_cell(end));
    flat_frame(&mut view, &ctx, Some(start), Some(true), None);
    flat_frame(&mut view, &ctx, Some(start), Some(false), None);
    flat_frame(&mut view, &ctx, Some(end), None, None);
    let preview = view.editor.plateau_preview_plan(&scene, end).unwrap();
    assert_eq!(bytes(&view), before);
    for pressed in [true, false] {
        flat_frame_button(
            &mut view,
            &ctx,
            Some(end),
            Some((egui::PointerButton::Secondary, pressed)),
            None,
        );
    }
    assert!(!view.editor.stroking);
    assert_eq!(bytes(&view), before);

    for at in [start, end] {
        flat_frame(&mut view, &ctx, Some(at), Some(true), None);
        flat_frame(&mut view, &ctx, Some(at), Some(false), None);
    }
    assert!(!view.editor.stroking, "{}", view.editor.status);
    let doc = view.editor.doc.as_ref().unwrap();
    assert_eq!(doc.undo_name(), Some(TerrainMode::PlateauCut.name()));
    for (&at, &value) in &preview.edits {
        assert_eq!(doc.terrain(at), Some(value));
    }
    view.editor.history(false, &scene);
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shore_repair_canvas_brush_follows_the_drag_and_undoes_as_one_edit() {
    use ra2_map_document::document::{Target, TerrainValue, Value, cell_line};
    use ra2_map_scene::{
        cliff_tools, shore_tools,
        terrain_tools::{self, TerrainMode},
    };
    let (mut view, scene, root) =
        flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_joining());
    let ctx = egui::Context::default();
    let lake = cliff_tools::rectangle([31, 31], [48, 46]);
    let tile = scene.catalog.raw_tiles[&((scene.palette.tile_ids.unwrap().water_base + 8) as u16)];
    let doc = view.editor.doc.as_mut().unwrap();
    for &at in &lake {
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                tile,
                sub: 0,
                ..terrain_tools::value(doc, &scene, at)
            })),
        )
        .unwrap();
    }
    view.editor.commit(&scene, "raw lake");
    view.editor.activate_terrain_mode(TerrainMode::ShoreRepair);
    flat_frame(&mut view, &ctx, None, None, None);
    let snapshot = |view: &MapView| {
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    let before = snapshot(&view);
    let (start, corner, end) = ([31, 44], [31, 31], [46, 31]);
    for cancel in [true, false] {
        flat_frame(&mut view, &ctx, Some(start), Some(true), None);
        flat_frame(&mut view, &ctx, Some(corner), None, None);
        flat_frame(&mut view, &ctx, Some(end), None, None);
        let plan = view.editor.plateau_preview_plan(&scene, end).unwrap();
        for cell in [[31, 37], [39, 31], [39, 34]] {
            assert!(plan.interior.contains(&cell), "brush missed {cell:?}");
        }
        assert!(
            !plan.interior.contains(&[39, 38]),
            "brush filled the rectangle"
        );
        let distant_shore = [48, 42];
        assert!(!plan.edits.contains_key(&distant_shore));
        assert!(!plan.edits.is_empty());
        assert!(
            plan.edits
                .iter()
                .all(|(&at, &v)| shore_tools::wet(&scene, v) == lake.contains(&at))
        );
        assert_eq!(snapshot(&view), before);
        if cancel {
            flat_frame(&mut view, &ctx, Some(end), None, Some(egui::Key::Escape));
            flat_frame(&mut view, &ctx, Some(end), Some(false), None);
            assert_eq!(snapshot(&view), before);
        } else {
            // The final position can arrive with the release event.
            let release = [48, 40];
            let mut cells = plan.interior.clone();
            let doc = view.editor.doc.as_ref().unwrap();
            for [x, y] in cell_line(end, release) {
                cells.extend(cliff_tools::rectangle([x - 3, y - 3], [x + 3, y + 3]));
            }
            cells.retain(|&at| doc.check_cell(at).is_ok());
            let expected = shore_tools::plan(doc, &scene, cells, None).unwrap();
            assert!(expected.edits.contains_key(&distant_shore));
            flat_frame(&mut view, &ctx, Some(release), Some(false), None);
            assert!(!view.editor.stroking, "{}", view.editor.status);
            for (&at, &v) in &expected.edits {
                assert_eq!(view.editor.doc.as_ref().unwrap().terrain(at), Some(v));
            }
            let after = snapshot(&view);
            view.editor.history(false, &scene);
            assert_eq!(snapshot(&view), before);
            view.editor.history(true, &scene);
            assert_eq!(snapshot(&view), after);
        }
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn polyline_canvas_accepts_off_map_vertices_and_commits_the_cropped_preview() {
    use ra2_map_scene::{cliff_authoring, shore_tools, terrain_tools::TerrainMode};
    let (mut view, scene, root) =
        flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_joining());
    let ctx = egui::Context::default();
    view.center = crate::flat_view::position([40, 10]);
    view.zoom = 0.5;
    flat_frame(&mut view, &ctx, None, None, None);
    let click = |view: &mut MapView, at| {
        flat_frame(view, &ctx, Some(at), Some(true), None);
        flat_frame(view, &ctx, Some(at), Some(false), None);
    };
    let bytes = |view: &MapView| {
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    let before = bytes(&view);
    for (mode, path, close) in [
        (
            TerrainMode::CliffPolyline,
            vec![[39, 5], [48, 5], [48, 15]],
            false,
        ),
        (
            TerrainMode::CliffPolyline,
            vec![[39, 5], [48, 5], [48, 15], [39, 15]],
            true,
        ),
        (
            TerrainMode::CliffPolyline,
            vec![[39, 15], [48, 15], [48, 5], [39, 5]],
            true,
        ),
        (
            TerrainMode::CliffPolyline,
            vec![[48, 5], [48, 15], [56, 15]],
            false,
        ),
        (
            TerrainMode::CliffPolyline,
            vec![[48, 5], [48, 15], [39, 15], [39, 5]],
            true,
        ),
        (
            TerrainMode::WaterPolyline,
            vec![[40, 1], [46, 1], [46, 7], [40, 7]],
            true,
        ),
        (
            TerrainMode::RoadPolyline,
            vec![[34, 9], [52, 9], [52, 23]],
            false,
        ),
    ] {
        view.editor.activate_terrain_mode(mode);
        let doc = view.editor.doc.as_ref().unwrap();
        let start = path[0];
        let outside = *path.iter().find(|&&at| !doc.contains_cell(at)).unwrap();
        let end = if close { start } else { *path.last().unwrap() };
        let starts_outside = !doc.contains_cell(start);
        if mode != TerrainMode::CliffPolyline {
            click(&mut view, outside);
            assert!(!view.editor.stroking);
            assert!(view.hover.is_none());
        }
        for &at in &path {
            click(&mut view, at);
            assert!(view.editor.stroking, "{mode:?} did not accept {at:?}");
            assert_eq!(bytes(&view), before);
            if at == start && starts_outside {
                assert!(view.hover.is_none());
            }
        }
        let doc = view.editor.doc.as_ref().unwrap();
        let expected = match mode {
            TerrainMode::CliffPolyline => {
                let mut vertices = path.clone();
                if close {
                    vertices.push(start);
                }
                cliff_authoring::polyline(doc, &scene, &vertices, 4, true)
            }
            TerrainMode::WaterPolyline => shore_tools::polyline(doc, &scene, &path),
            _ => ra2_map_scene::road_tools::plan_polyline(
                doc,
                &scene,
                &path,
                ra2_map_scene::road_tools::RoadStyle::Paved,
            ),
        }
        .unwrap_or_else(|e| panic!("{mode:?} {path:?}: {e:#}"));
        assert!(!expected.edits.is_empty());
        assert!(expected.edits.keys().all(|&at| doc.contains_cell(at)));
        flat_frame(&mut view, &ctx, Some(end), None, None);
        let preview = view.editor.plateau_preview_plan(&scene, end).unwrap();
        assert_eq!(preview.edits, expected.edits);
        if close {
            click(&mut view, start);
        } else {
            flat_frame(&mut view, &ctx, Some(end), None, Some(egui::Key::Enter));
        }
        assert!(!view.editor.stroking, "{}", view.editor.status);
        for (&at, &value) in &preview.edits {
            assert_eq!(view.editor.doc.as_ref().unwrap().terrain(at), Some(value));
        }
        let after = bytes(&view);
        assert_ne!(after, before);
        view.editor.history(false, &scene);
        assert_eq!(bytes(&view), before);
        view.editor.history(true, &scene);
        assert_eq!(bytes(&view), after);
        view.editor.history(false, &scene);
    }
    view.editor
        .activate_terrain_mode(TerrainMode::CliffPolyline);
    let outside = [[52, 5], [57, 5]];
    for at in outside {
        click(&mut view, at);
        assert!(view.editor.stroking);
    }
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::Enter));
    assert!(view.editor.stroking);
    assert!(view.editor.status.contains("地图内没有可生成的悬崖地形"));
    assert_eq!(bytes(&view), before);
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::Escape));
    assert!(!view.editor.stroking);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn elevated_cliff_polyline_can_start_and_close_outside_size() {
    use ra2_map_scene::{cliff_authoring, terrain_tools::TerrainMode};
    let (mut view, scene, root) =
        flat_authoring_view_with(authoring_fixture_with_pickable_ground());
    view.editor
        .activate_terrain_mode(TerrainMode::CliffPolyline);
    view.editor.flat_view = false;
    view.center = crate::flat_view::position([43, 10]);
    view.zoom = 0.5;
    view.workbench.drag_level = 100;
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);

    let path = [[48, 5], [48, 15], [39, 15], [39, 5], [48, 5]];
    let doc = view.editor.doc.as_ref().unwrap();
    assert!(!doc.contains_cell(path[0]));
    let expected = cliff_authoring::polyline(doc, &scene, &path, 4, true).unwrap();
    assert!(!expected.edits.is_empty());
    for at in path {
        for pressed in [true, false] {
            canvas_frame_button(
                &mut view,
                &ctx,
                Some((at, 4)),
                Some((egui::PointerButton::Primary, pressed)),
                None,
            );
        }
    }
    assert!(!view.editor.stroking, "{}", view.editor.status);
    assert_eq!(
        view.editor.feedback,
        expected.edits.keys().copied().collect()
    );
    let doc = view.editor.doc.as_ref().unwrap();
    for (&at, &value) in &expected.edits {
        assert!(doc.contains_cell(at));
        assert_eq!(doc.terrain(at), Some(value));
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn water_polyline_canvas_closes_fills_and_keeps_invalid_drafts_editable() {
    use ra2_map_scene::terrain_tools::TerrainMode;
    let (mut view, scene, root) =
        flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_joining());
    let ctx = egui::Context::default();
    view.editor
        .activate_terrain_mode(TerrainMode::WaterPolyline);
    flat_frame(&mut view, &ctx, None, None, None);
    let bytes = |view: &MapView| {
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    let before = bytes(&view);
    let path = [[30, 30], [38, 30], [38, 38], [30, 38]];
    let expected =
        ra2_map_scene::shore_tools::polyline(view.editor.doc.as_ref().unwrap(), &scene, &path)
            .unwrap();
    let click = |view: &mut MapView, at| {
        flat_frame(view, &ctx, Some(at), Some(true), None);
        flat_frame(view, &ctx, Some(at), Some(false), None);
    };
    for click_start in [true, false] {
        for at in path {
            click(&mut view, at);
            assert!(view.editor.stroking);
            assert_eq!(bytes(&view), before);
        }
        let hover = [34, 28];
        click(&mut view, hover); // Crosses the first edge.
        if click_start {
            click(&mut view, path[0]);
        } else {
            flat_frame(&mut view, &ctx, None, None, Some(egui::Key::Enter));
        }
        assert!(view.editor.stroking);
        assert!(
            view.editor.status.contains("自交"),
            "{}",
            view.editor.status
        );
        assert_eq!(bytes(&view), before);
        flat_frame(&mut view, &ctx, None, None, Some(egui::Key::Backspace));
        let plan = view.editor.plateau_preview_plan(&scene, hover).unwrap();
        assert_eq!(plan.edits, expected.edits);
        if click_start {
            click(&mut view, path[0]);
        } else {
            flat_frame(&mut view, &ctx, Some(hover), None, Some(egui::Key::Enter));
        }
        assert!(!view.editor.stroking, "{}", view.editor.status);
        for (&at, &v) in &plan.edits {
            assert_eq!(view.editor.doc.as_ref().unwrap().terrain(at), Some(v));
        }
        let after = bytes(&view);
        assert_ne!(after, before);
        view.editor.history(false, &scene);
        assert_eq!(bytes(&view), before);
        view.editor.history(true, &scene);
        assert_eq!(bytes(&view), after);
        view.editor.history(false, &scene);
    }
    click(&mut view, path[0]);
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::Escape));
    assert!(!view.editor.stroking);
    assert_eq!(bytes(&view), before);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_terrain_manual_cliff_uses_the_selected_subtile_and_base_height() {
    let (mut view, scene, root) = flat_authoring_view();
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Template);
    view.editor.brush = scene
        .brushes
        .iter()
        .position(|b| {
            b.key.sub_tile != 0
                && scene
                    .palette
                    .templates
                    .get(&(b.key.tile_id, 0))
                    .is_some_and(|t| t.cells.iter().flatten().any(|s| s.height > 0))
        })
        .unwrap();
    view.editor.template_level = Some(6);
    let at = [35, 35];
    let planned = ra2_map_scene::terrain_tools::template_placement(
        view.editor.doc.as_ref().unwrap(),
        &scene,
        &scene.brushes[view.editor.brush],
        at,
        Some(6),
    )
    .unwrap();
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    flat_frame(&mut view, &ctx, Some(at), None, None);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    flat_frame(&mut view, &ctx, Some(at), Some(true), None);
    flat_frame(&mut view, &ctx, Some(at), Some(false), None);
    for (at, value) in planned {
        assert_eq!(view.editor.doc.as_ref().unwrap().terrain(at), Some(value));
    }
    let brush = scene.brushes[view.editor.brush].key;
    view.editor.tool = crate::editing::Tool::Pick;
    flat_frame(&mut view, &ctx, Some(at), Some(true), None);
    flat_frame(&mut view, &ctx, Some(at), Some(false), None);
    assert_eq!(scene.brushes[view.editor.brush].key.tile_id, brush.tile_id);
    assert_eq!(
        scene.brushes[view.editor.brush].key.sub_tile,
        brush.sub_tile
    );
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_canvas_header_stays_compact() {
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let header_height = std::cell::Cell::new(0.0);
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            egui::Panel::left("compact-library")
                .exact_size(280.)
                .show(ui, |_| {});
            egui::Panel::right("compact-inspector")
                .exact_size(248.)
                .show(ui, |_| {});
            egui::CentralPanel::default().show(ui, |ui| {
                let top = ui.cursor().top();
                view.canvas_inner(ui, None);
                header_height.set(view.workbench.canvas_rect.unwrap().top() - top);
            });
        });
    for size in [[1280., 800.], [900., 600.], [1920., 1080.]] {
        harness.set_size(size.into());
        harness.run();
        let flat = harness.get_by_label("2D 地形").rect();
        let interface = harness.get_by_label("地图界面").rect();
        assert!(
            header_height.get() <= 54.,
            "map header is too tall at {size:?}: {}",
            header_height.get()
        );
        assert!(
            interface.left() >= flat.right()
                && (flat.center().y - interface.center().y).abs() < 1.,
            "interface entry must stay beside flat mode: {flat:?}, {interface:?}"
        );
        if let Some(fit) = harness.query_by_label("适应地图") {
            assert!(
                fit.rect().left() >= interface.right(),
                "zoom controls overlap map modes at {size:?}"
            );
        }
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-header-audit");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("header-{}.png", size[0])))
                .unwrap();
        }
    }
    drop(harness);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_interface_entry_sits_right_of_flat_mode_and_opens_the_main_workspace() {
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let layout_sizes = std::sync::Arc::new(std::sync::Mutex::new([0.0; 3]));
    let measured_sizes = layout_sizes.clone();
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            if !view.layout_workspace_active() {
                egui::Panel::top("map-interface-entry-tools").show(ui, |ui| view.quick_tools(ui));
            }
            if view.layout_workspace_active() {
                egui::Panel::top("map-interface-actions")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)))
                    .show(ui, |ui| view.layout_toolbar(ui));
                egui::Panel::left("map-interface-component-tree")
                    .default_size(260.)
                    .min_size(210.)
                    .max_size(320.)
                    .resizable(true)
                    .frame(theme::panel_frame())
                    .show(ui, |ui| {
                        measured_sizes.lock().unwrap()[0] = ui.max_rect().width();
                        view.layout_components(ui);
                    });
                egui::Panel::right("map-interface-property-editor")
                    .default_size(300.)
                    .min_size(220.)
                    .max_size(350.)
                    .resizable(true)
                    .frame(theme::panel_frame())
                    .show(ui, |ui| {
                        measured_sizes.lock().unwrap()[1] = ui.max_rect().width();
                        egui::ScrollArea::vertical()
                            .id_salt("map-interface-properties-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| view.layout_properties(ui));
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().fill(theme::BACKGROUND))
                    .show(ui, |ui| {
                        measured_sizes.lock().unwrap()[2] = ui.max_rect().width();
                        view.layout_workspace(ui);
                    });
            } else {
                egui::CentralPanel::default().show(ui, |ui| view.canvas_inner(ui, None));
            }
        });
    harness.run();
    let flat = harness.get_by_label("2D 地形").rect();
    let interface = harness.get_by_label("地图界面").rect();
    assert!(
        interface.left() >= flat.right(),
        "interface entry must sit after flat mode: {flat:?}, {interface:?}"
    );
    harness.get_by_label("地图界面").click();
    harness.run();
    assert!(harness.query_by_label("组件层级").is_some());
    assert!(harness.query_by_label("属性").is_some());
    assert!(harness.query_by_label("画布尺寸").is_some());
    assert!(harness.query_by_label("2D 地形").is_none());
    assert!(harness.query_by_label("框架").is_none());
    assert!(
        harness
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("map-properties")))
            .is_none()
    );
    for size in [[1280.0, 800.0], [900.0, 600.0]] {
        harness.set_size(size.into());
        harness.run();
        let [left, right, canvas] = *layout_sizes.lock().unwrap();
        assert!(
            canvas >= 200.0,
            "canvas is squeezed at {size:?}: tree={left}, inspector={right}, canvas={canvas}"
        );
    }
    harness.set_size([1280.0, 800.0].into());
    harness.run();
    assert!(harness.query_by_label("＋ 添加文本组件").is_some());
    assert!(harness.query_by_label("＋ 添加按钮组件").is_some());
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("empty-state.png"))
            .unwrap();
    }
    harness.get_by_label("＋ 添加文本组件").click();
    harness.run();
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字");
    harness.get_by_label("右下锚点").click();
    harness.run();
    harness.get_by_label("组件屏幕居中").click();
    harness.run();
    assert!(harness.query_by_label("应用更改").is_none());
    assert!(harness.query_by_label("应用修改").is_none());
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("workspace.png"))
            .unwrap();
    }
    drop(harness);
    assert!(view.layout_workspace_active());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_terrain_workspace_fits_compact_and_desktop_windows() {
    let (mut view, scene, root) = flat_authoring_view();
    ra2_map_scene::cliff_tools::plan(
        view.editor.doc.as_ref().unwrap(),
        &scene,
        ra2_map_scene::cliff_tools::rectangle([28, 28], [44, 44]),
        4,
    )
    .unwrap()
    .apply(view.editor.doc.as_mut().unwrap())
    .unwrap();
    view.editor.commit(&scene, "fixture plateau");
    view.editor.tool = crate::editing::Tool::Select;
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            egui::Panel::left("flat-tools")
                .default_size(260.)
                .show(ui, |ui| view.toolbox(ui));
            egui::Panel::right("flat-inspector")
                .default_size(235.)
                .show(ui, |ui| view.inspector(ui));
            egui::CentralPanel::default().show(ui, |ui| view.canvas_inner(ui, None));
        });
    for size in [[1280., 800.], [900., 600.]] {
        harness.set_size(size.into());
        harness.run();
        harness.get_by_label("2D 地形");
        harness.get_by_label("2D 高度数字");
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/flat-terrain-audit");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("flat-terrain-{}.png", size[0])))
                .unwrap();
        }
    }
    drop(harness);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn framework_and_flat_modes_are_mutually_exclusive_and_keep_other_tools() {
    let (mut view, _scene, root) = flat_authoring_view();
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    let modifiers = egui::Modifiers {
        ctrl: true,
        command: true,
        ..Default::default()
    };
    for expected in [true, false, true] {
        crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                events: vec![
                    egui::Event::Key {
                        key: egui::Key::F,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers,
                    },
                    egui::Event::Key {
                        key: egui::Key::F,
                        physical_key: None,
                        pressed: false,
                        repeat: false,
                        modifiers,
                    },
                ],
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
        assert_eq!(view.editor.framework, expected);
        assert!(!view.editor.flat_view);
    }
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(view.editor.flat_view && !view.editor.framework);
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    view.editor.set_framework(true);
    view.editor.tool = crate::editing::Tool::Region;
    flat_frame(&mut view, &ctx, None, None, None);
    assert!(view.editor.framework);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn framework_workspace_shows_matching_palette_in_compact_and_desktop_windows() {
    let (mut view, mut scene, root) = flat_authoring_view();
    if let Some(directory) = std::env::var_os("RA2_FRAMEWORK_GAME_DIR") {
        let mut install = ra2_map_assets::assets::Install::open(Path::new(&directory)).unwrap();
        scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "framework.map",
            "UI audit".into(),
            crate::new_map::NewMapOptions {
                width: 40,
                height: 40,
                level: 4,
                ..Default::default()
            }
            .bytes()
            .unwrap(),
            Instant::now(),
        )
        .unwrap();
        view.editor.attach(&scene);
    }
    ra2_map_scene::cliff_tools::plan(
        view.editor.doc.as_ref().unwrap(),
        &scene,
        ra2_map_scene::cliff_tools::rectangle([28, 28], [44, 44]),
        4,
    )
    .unwrap()
    .apply(view.editor.doc.as_mut().unwrap())
    .unwrap();
    view.editor.commit(&scene, "plateau");
    view.editor.prepare_cliff_smoke_preview(&scene).unwrap();
    view.editor.set_framework(true);
    view.editor.flat_view = false;
    view.zoom = 0.75;
    view.scene = Some(scene);
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            egui::Panel::left("framework-tools")
                .default_size(260.)
                .show(ui, |ui| view.toolbox(ui));
            egui::Panel::right("framework-inspector")
                .default_size(235.)
                .show(ui, |ui| view.inspector(ui));
            egui::CentralPanel::default().show(ui, |ui| view.canvas_inner(ui, None));
        });
    for size in [[1280., 800.], [900., 600.]] {
        harness.set_size(size.into());
        harness.run();
        harness.get_by_label("框架");
        harness.get_by_label("2D 地形");
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/framework-ui-audit");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("framework-{}.png", size[0])))
                .unwrap();
        }
    }
    drop(harness);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_boundaries_follow_camera_and_toggle_in_every_canvas_mode() {
    let (mut view, root) = view();
    let mut scene = terrain_scene();
    for cell in &mut scene.cells {
        cell.z = 4;
        cell.screen_y -= 60.;
    }
    view.editor.attach(&scene);
    view.scene = Some(scene);
    view.editor.tool = crate::editing::Tool::Terrain;
    assert!(view.editor.map_boundaries);
    let ctx = egui::Context::default();
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for (flat, framework) in [(false, false), (false, true), (true, false)] {
        view.editor.flat_view = flat;
        view.editor.framework = framework;
        view.center = egui::pos2(-25., 650.);
        view.fit = false;
        for (zoom, pan) in [(0.25, egui::vec2(0., 0.)), (0.5, egui::vec2(13., -29.))] {
            view.zoom = zoom;
            view.center += pan;
            for enabled in [true, false] {
                view.editor.map_boundaries = enabled;
                let output = crate::test_support::run_ui(
                    &ctx,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::pos2(40., 20.),
                            egui::vec2(1000., 700.),
                        )),
                        ..Default::default()
                    },
                    |ui| view.canvas_inner(ui, None),
                );
                let guides: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| {
                        if let egui::Shape::Rect(r) = &s.shape
                            && [
                                egui::Color32::from_rgb(255, 64, 64),
                                egui::Color32::from_rgb(64, 112, 255),
                            ]
                            .contains(&r.stroke.color)
                        {
                            Some((s.clip_rect, r.rect))
                        } else {
                            None
                        }
                    })
                    .collect();
                assert_eq!(guides.len(), if enabled { 2 } else { 0 });
                if enabled {
                    let viewport = view.workbench.canvas_rect.unwrap();
                    let camera = crate::camera::MapCamera {
                        center: view.center,
                        zoom,
                    };
                    let world = camera.world_rect(viewport);
                    // Size encloses the elevated border and final half row.
                    // LocalSize remains the logical plane reference.
                    for ((clip, actual), (origin, size)) in guides.iter().zip([
                        (
                            egui::pos2(-600., if flat { 330. } else { 270. }),
                            egui::vec2(1200., 615.),
                        ),
                        (egui::pos2(-480., 450.), egui::vec2(960., 300.)),
                    ]) {
                        assert_eq!(*clip, viewport);
                        assert!(
                            (actual.min - (viewport.min + (origin - world.min) * zoom)).length()
                                < 0.01
                        );
                        assert!((actual.size() - size * zoom).length() < 0.01);
                    }
                }
            }
        }
    }
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn canvas_mode_buttons_switch_exclusively_without_moving_the_map() {
    let (mut view, _, root) = flat_authoring_view();
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let modes = std::cell::Cell::new((false, false));
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1200., 800.])
        .build_ui(|ui| {
            view.canvas_inner(ui, None);
            modes.set((view.editor.framework, view.editor.flat_view));
        });
    harness.run();
    assert_eq!(modes.get(), (false, true));
    for (label, expected) in [
        ("框架", (true, false)),
        ("2D 地形", (false, true)),
        ("2D 地形", (false, false)),
        ("框架", (true, false)),
        ("框架", (false, false)),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        assert_eq!(modes.get(), expected);
    }
    drop(harness);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bridge_canvas_release_outside_size_does_not_use_the_last_valid_endpoint() {
    use ra2_map_scene::{bridge_tools::BridgeKind, terrain_tools::TerrainMode};
    let (mut view, scene, root) = flat_authoring_view();
    view.editor.activate_terrain_mode(TerrainMode::Bridge);
    view.editor.bridge_kind = BridgeKind::LowWood;
    view.zoom = 0.4;
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    let [start, valid, outside] = [[35, 35], [47, 35], [77, 35]];
    let doc = view.editor.doc.as_ref().unwrap();
    assert!(!doc.contains_cell(outside));
    let before = doc.snapshot().bytes().unwrap();
    flat_frame(&mut view, &ctx, Some(start), Some(true), None);
    flat_frame(&mut view, &ctx, Some(valid), None, None);
    assert!(view.editor.plateau_preview_plan(&scene, valid).is_ok());
    flat_frame(&mut view, &ctx, Some(outside), Some(false), None);
    assert!(!view.editor.stroking);
    let doc = view.editor.doc.as_ref().unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(doc.undo_name(), None);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn bridge_drag_in_canvas_keeps_tracking_pointer_as_preview_gets_longer() {
    let (mut view, root) = view();
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "drag.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 80,
            height: 80,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    view.editor.attach(&scene);
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Bridge);
    view.editor.bridge_kind = ra2_map_scene::bridge_tools::BridgeKind::LowWood;
    view.scene = Some(scene.clone());
    view.center = egui::pos2(0., 1900.);
    view.zoom = 0.6;
    view.fit = false;
    let ctx = egui::Context::default();
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 800.));
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        },
        |ui| view.canvas_inner(ui, None),
    );
    let mut counts = Vec::new();
    for frame in 0..5 {
        let at = match frame {
            0 | 1 => [60, 60],
            2 => [64, 60],
            _ => [84, 60],
        };
        let cell = scene.cells.iter().find(|c| [c.rx, c.ry] == at).unwrap();
        let rect = view.workbench.canvas_rect.unwrap();
        let camera = crate::camera::MapCamera {
            center: view.center,
            zoom: view.zoom,
        };
        let pos = rect.min
            + (scene.cell_rect(cell).unwrap().min + egui::vec2(1., 0.)
                - camera.world_rect(rect).min)
                * camera.zoom;
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if frame == 1 || frame == 4 {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: frame == 1,
                modifiers: Default::default(),
            });
        }
        let _ = crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
        if frame == 2 || frame == 3 {
            let hit = view
                .hover
                .map(|n| [scene.cells[n].rx, scene.cells[n].ry])
                .unwrap();
            assert_eq!(hit, at);
            counts.push(
                view.editor
                    .plateau_preview_plan(&scene, hit)
                    .unwrap()
                    .overlays
                    .len(),
            );
        }
    }
    assert_eq!(counts, [15, 75]);
    assert_eq!(view.editor.doc.as_ref().unwrap().overlay([84, 60]).0, 92);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn low_bridge_preview_stretches_over_open_water_before_reaching_the_far_bank() {
    for kind in [
        ra2_map_scene::bridge_tools::BridgeKind::LowWood,
        ra2_map_scene::bridge_tools::BridgeKind::LowConcrete,
    ] {
        let (mut view, root) = view();
        let fixture = ra2_map_assets::test_support::Fixture::with_joining();
        let mut install = fixture.install();
        install.catalog =
            ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let mut scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "river.map",
            "test".into(),
            crate::new_map::NewMapOptions {
                width: 80,
                height: 80,
                level: 4,
                ..Default::default()
            }
            .bytes()
            .unwrap(),
            Instant::now(),
        )
        .unwrap();
        let mut doc =
            crate::document::MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
        ra2_map_scene::shore_tools::plan(
            &doc,
            &scene,
            ra2_map_scene::cliff_tools::rectangle([70, 55], [104, 80]),
            Some(true),
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("river");
        scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "river.map",
            "test".into(),
            doc.snapshot().bytes().unwrap(),
            Instant::now(),
        )
        .unwrap();
        view.editor.attach(&scene);
        view.editor
            .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Bridge);
        view.editor.bridge_kind = kind;
        view.scene = Some(scene.clone());
        view.center = egui::pos2(540., 2200.);
        view.zoom = 0.6;
        view.fit = false;
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200., 800.));
        let _ = crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
        let before = view
            .editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        let mut ghost_counts = Vec::new();
        for frame in 0..7 {
            let at = match frame {
                0 | 1 | 5 => [69, 67],
                2 => [76, 67],
                3 | 4 => [90, 67],
                _ => [105, 67],
            };
            let cell = scene.cells.iter().find(|c| [c.rx, c.ry] == at).unwrap();
            let rect = view.workbench.canvas_rect.unwrap();
            let camera = crate::camera::MapCamera {
                center: view.center,
                zoom: view.zoom,
            };
            let pos = rect.min
                + (scene.cell_rect(cell).unwrap().min + egui::vec2(1., 0.)
                    - camera.world_rect(rect).min)
                    * camera.zoom;
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if matches!(frame, 1 | 4 | 5 | 6) {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: matches!(frame, 1 | 5),
                    modifiers: Default::default(),
                });
            }
            let output = crate::test_support::run_ui(
                &ctx,
                egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                },
                |ui| view.canvas_inner(ui, None),
            );
            if frame == 2 || frame == 3 {
                assert!(
                    view.editor.plateau_preview_plan(&scene, at).is_err(),
                    "open water is not a valid final landing"
                );
                assert_eq!(
                    view.editor
                        .doc
                        .as_ref()
                        .unwrap()
                        .snapshot()
                        .bytes()
                        .unwrap(),
                    before
                );
                ghost_counts.push(output.shapes.iter().filter(|s|matches!(&s.shape,egui::Shape::Mesh(m) if m.texture_id!=egui::TextureId::default())).count());
            }
            if frame == 4 {
                assert_eq!(
                    view.editor
                        .doc
                        .as_ref()
                        .unwrap()
                        .snapshot()
                        .bytes()
                        .unwrap(),
                    before,
                    "releasing an unfinished crossing must not place the draft"
                );
                assert!(view.editor.status.starts_with("本笔未修改"));
            }
        }
        assert_eq!(
            ghost_counts,
            [24, 66],
            "both materials must keep drawing all three deck cells per row while dragging over water"
        );
        assert!(
            !view.editor.status.starts_with("本笔未修改"),
            "{}",
            view.editor.status
        );
        assert_ne!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        view.editor.history(false, &scene);
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn creation_dialog_layout_stays_compact_and_actions_visible_after_resizing() {
    for random in [false, true] {
        let (mut view, root) = view();
        view.workbench.new_map = !random;
        view.workbench.random_map = random;
        let mut directory = String::from("D:/YR");
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 800.])
            .with_pixels_per_point(1.25)
            .build_ui(|ui| {
                view.settings_dialogs(ui.ctx(), &mut directory);
            });
        // Reuse the same egui memory, including a previously larger modal.
        for size in [[1280., 800.], [900., 600.], [2048., 1252.8], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let id = if random { "random-map" } else { "new-map" };
            let rect = harness
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique(id)))
                .unwrap();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            assert!(
                bounds.contains_rect(rect),
                "{id}: {rect:?} outside {bounds:?}"
            );
            let action = harness
                .get_by_label(if random {
                    "生成地图"
                } else {
                    "创建地图"
                })
                .rect();
            assert!(rect.contains_rect(action), "{id}: action outside dialog");
            assert!(
                rect.bottom() - action.bottom() < 20.,
                "{id}: blank footer: {rect:?} / {action:?}"
            );
            if size[1] >= 800. {
                let limit = if random { 850. } else { 550. };
                assert!(rect.height() < limit, "{id}: excessive height: {rect:?}");
            }
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-layout-audit");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("{id}-{}.png", size[0])))
                    .unwrap();
            }
        }
        harness.get_by_label("取消").click();
        harness.run();
        drop(harness);
        assert!(!view.workbench.new_map && !view.workbench.random_map);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn random_map_reopening_and_landscape_changes_preserve_edits_until_recommendations_are_applied() {
    let (mut view, root) = view();
    view.workbench.random_options.terrain.seed = 43210;
    view.workbench.random_options.terrain.water_amount = 37;
    view.workbench.random_options.terrain.ruggedness = 43;
    view.workbench.random_options.terrain.region_size = 62;
    let before = view.workbench.random_options.terrain.clone();
    view.show_random_map();
    let view = std::cell::RefCell::new(view);
    let mut directory = String::from("D:/YR");
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 1000.])
        .build_ui(|ui| view.borrow_mut().settings_dialogs(ui.ctx(), &mut directory));
    harness.run();
    harness.get_by_label("取消").click();
    harness.run();
    view.borrow_mut().show_random_map();
    harness.run();
    assert_eq!(view.borrow().workbench.random_options.terrain, before);

    harness.get_by_value("内陆湖泊").click();
    harness.run();
    harness.get_by_label("山地").click();
    harness.run();
    let mut mountain = before.clone();
    mountain.map_type = 4;
    assert_eq!(view.borrow().workbench.random_options.terrain, mountain);

    harness.get_by_label("应用推荐参数").click();
    harness.run();
    mountain.water_amount = 10;
    mountain.ruggedness = 70;
    assert_eq!(view.borrow().workbench.random_options.terrain, mountain);
    drop(harness);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn random_map_controls_follow_landscape_and_resource_availability_in_both_languages() {
    use egui_kittest::kittest::NodeT as _;

    for info in &crate::i18n::LANGUAGES {
        let _language = crate::i18n::enter(info.language);
        let (mut view, root) = view();
        view.show_random_map();
        let view = std::cell::RefCell::new(view);
        let mut directory = String::from("D:/YR");
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([1280., 1000.])
            .build_ui(|ui| view.borrow_mut().settings_dialogs(ui.ctx(), &mut directory));
        for landscape in [0, 1, 3, 4] {
            view.borrow_mut().workbench.random_options.terrain.map_type = landscape;
            harness.run();
            for (label, enabled) in [
                ("水域规模", landscape != 0),
                ("区域连通程度", matches!(landscape, 3 | 4)),
                ("区域大小", matches!(landscape, 3 | 4)),
                ("树林数量", true),
                ("矿区分散程度", true),
            ] {
                assert_eq!(
                    harness
                        .get_by_role_and_label(
                            egui::accesskit::Role::Slider,
                            crate::i18n::text(label)
                        )
                        .accesskit_node()
                        .is_disabled(),
                    !enabled,
                    "{label}, landscape {landscape}"
                );
            }
        }
        harness
            .get_by_label(crate::i18n::text("生成矿石资源"))
            .click_accesskit();
        harness.run();
        assert!(!view.borrow().workbench.random_options.ore);
        harness
            .get_by_label(crate::i18n::text("生成中立城镇"))
            .click_accesskit();
        harness.run();
        assert!(view.borrow().workbench.random_options.terrain.urban_enabled);
        assert!(
            !harness
                .get_by_role_and_label(egui::accesskit::Role::Slider, crate::i18n::text("城镇规模"))
                .accesskit_node()
                .is_disabled()
        );
        for (label, role) in [
            ("矿区分散程度", egui::accesskit::Role::Slider),
            ("资源丰度", egui::accesskit::Role::Slider),
            ("保留生成的宝石", egui::accesskit::Role::CheckBox),
        ] {
            assert!(
                harness
                    .get_by_role_and_label(role, crate::i18n::text(label))
                    .accesskit_node()
                    .is_disabled()
            );
        }
        drop(harness);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn information_rows_do_not_consume_the_panel_height() {
    let end = std::cell::Cell::new(egui::Rect::NOTHING);
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_size([900., 1200.])
        .build_ui(|ui| {
            theme::section(ui, "地图信息", "说明");
            theme::field(ui, "地图尺寸", "80 × 80");
            theme::right_to_left(ui, |ui| {
                let _ = ui.button("取消");
            });
            end.set(ui.label("下一节").rect);
        });
    harness.run();
    assert!(end.get().bottom() < 160., "rows stretched: {:?}", end.get());
}

#[test]
fn language_settings_switch_both_ways_without_changing_map_or_draft() {
    use crate::i18n::{self, Language};
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let state = view.editor.doc.as_ref().unwrap().state_id;
    let mut draft = "Name 地图 {language}".to_owned();
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            let _language = i18n::enter(i18n::selected(ui.ctx()));
            ui.horizontal(|ui| view.toolbar(ui, "D:/YR"));
            ui.add(egui::TextEdit::singleline(&mut draft).id_salt("language-draft"))
                .accessible_name(i18n::tr!("地图名称"));
        });
    harness.get_by_label("文件");
    harness.get_by_label("设置").click();
    harness.run();
    harness.get_by_label("语言 / Language").hover();
    harness.run();
    harness.get_by_label("English").click();
    harness.run();
    assert_eq!(i18n::selected(&harness.ctx), Language::English);
    harness.get_by_label("File");
    assert_eq!(
        harness.get_by_label("Map name").value().as_deref(),
        Some("Name 地图 {language}")
    );
    harness.get_by_label("Settings").click();
    harness.run();
    harness.get_by_label("Language / 语言").hover();
    harness.run();
    harness.get_by_label("简体中文").click();
    harness.run();
    assert_eq!(i18n::selected(&harness.ctx), Language::Chinese);
    harness.get_by_label("文件");
    drop(harness);
    assert_eq!(draft, "Name 地图 {language}");
    assert_eq!(view.editor.doc.as_ref().unwrap().state_id, state);
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_settings_tabs_stay_inside_the_viewport_without_document_writes() {
    let (mut editor, _ctx, root) = crate::editing::tests::editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let mut settings = crate::map_settings_ui::MapSettingsUi::default();
    settings.open = true;
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for tab in 0..=6 {
            settings.tab = tab;
            let mut harness = crate::test_support::harness()
                .with_context_setup(setup)
                .with_accessibility_check(false)
                .with_size([1280., 800.])
                .build_ui(|ui| settings.show(ui.ctx(), &mut editor, &scene, false));
            for size in [[1280., 800.], [900., 600.]] {
                harness.set_size(size.into());
                harness.run();
                let initial_width = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap()
                    .width();
                if tab == 3 {
                    harness.run_steps(120);
                }
                let rect = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                assert!(
                    egui::Rect::from_min_size(egui::Pos2::ZERO, size.into()).contains_rect(rect),
                    "tab {tab}: {rect:?}"
                );
                if tab == 3 {
                    assert!(
                        (rect.width() - initial_width).abs() <= 1.,
                        "map information kept expanding over idle frames: {rect:?}"
                    );
                }
                #[cfg(feature = "ui-test-video")]
                {
                    let output = Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../target/map-settings-width");
                    std::fs::create_dir_all(&output).unwrap();
                    harness
                        .render()
                        .unwrap()
                        .save(output.join(format!("{language:?}-tab{tab}-{}.png", size[0])))
                        .unwrap();
                }
            }
            if tab == 3 {
                harness.set_size([1280., 800.].into());
                harness.run();
                let initial = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                let corner = harness
                    .get_by_label("Resize window bottom-right corner")
                    .rect()
                    .center();
                let target = corner + egui::vec2(160., 0.);
                harness.hover_at(corner);
                harness.run();
                harness.drag_at(corner);
                harness.run();
                harness.hover_at(target);
                harness.run();
                harness.drop_at(target);
                harness.run();
                let resized = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                assert!(
                    resized.width() > initial.width() + 100.,
                    "the user must be able to widen settings: {initial:?} -> {resized:?}"
                );
                harness.run_steps(120);
                let settled = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                assert!(
                    (settled.width() - resized.width()).abs() <= 1.,
                    "resized settings keep growing: {resized:?} -> {settled:?}"
                );
                harness.get_by_label(crate::i18n::text("基本信息")).click();
                harness.run();
                for group in ra2_map_document::map_information::Group::ALL
                    .into_iter()
                    .skip(1)
                {
                    let name = crate::i18n::text(group.label());
                    harness.get_by_label(name).scroll_to_me();
                    harness.run();
                    harness.get_by_label(name).click();
                    harness.run();
                    let initial_width = harness
                        .ctx
                        .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                        .unwrap()
                        .width();
                    harness.run_steps(120);
                    let rect = harness
                        .ctx
                        .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                        .unwrap();
                    assert!(
                        (rect.width() - initial_width).abs() <= 1.,
                        "expanded {name} keeps growing: {rect:?}"
                    );
                    #[cfg(feature = "ui-test-video")]
                    {
                        let output = Path::new(env!("CARGO_MANIFEST_DIR"))
                            .join("../../target/map-settings-width");
                        harness
                            .render()
                            .unwrap()
                            .save(output.join(format!("{language:?}-{group:?}.png")))
                            .unwrap();
                    }
                    harness.get_by_label(name).scroll_to_me();
                    harness.run();
                    harness.get_by_label(name).click();
                    harness.run();
                }
            }
        }
    }
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unsaved_map_actions_stay_visible_after_resizing() {
    for info in &crate::i18n::LANGUAGES {
        let _language = crate::i18n::enter(info.language);
        let (mut view, root) = view();
        view.pending = Some(Leave::Close);
        view.editor.status = "C:/Maps/".to_owned() + &"VeryLongMapName".repeat(24) + ".yrm";
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_size([900., 600.])
            .build_ui(|ui| view.dialogs(ui.ctx()));
        for size in [[900., 600.], [320., 480.], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let modal = harness
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("unsaved-map")))
                .unwrap();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            assert!(bounds.contains_rect(modal), "{modal:?} outside {bounds:?}");
            let [discard, cancel, save] = [tr!("丢弃修改"), tr!("取消"), tr!("保存并继续")]
                .map(|label| harness.get_by_label(label).rect());
            for action in [discard, cancel, save] {
                assert!(modal.contains_rect(action), "{action:?} outside {modal:?}");
                assert!(action.height() >= 34.);
            }
            assert!(!discard.intersects(cancel) && !discard.intersects(save));
            assert!(cancel.right() < save.left());
            if size[0] == 900. {
                assert_eq!(discard.center().y, save.center().y);
                assert!(discard.right() < cancel.left());
            }
        }
        harness.get_by_label(tr!("取消")).click();
        harness.run();
        drop(harness);
        assert!(view.pending.is_none());
        assert!(!view.allow_close);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn all_workbench_panel_layouts_fit_desktop_and_compact_viewports() {
    use super::ui_smoke::{Panel, panels};
    use crate::editing::Tool;
    use ra2_map_document::mission::{self, Kind};
    use ra2_map_scene::terrain_tools::TerrainMode;

    for (language, name, panel) in crate::i18n::LANGUAGES.iter().flat_map(|info| {
        panels(true)
            .into_iter()
            .map(move |(name, panel)| (info.language, name, panel))
    }) {
        let _language = crate::i18n::enter(language);
        let (mut view, root) = view();
        let mut scene = terrain_scene();
        if matches!(panel, Panel::Terrain(TerrainMode::IceFill)) {
            Arc::get_mut(&mut scene.palette).unwrap().bundled_ice_sets = Some([4096, 4160, 4224]);
        }
        view.editor.attach(&scene);
        mission::seed(view.editor.doc.as_mut().unwrap()).unwrap();
        match panel {
            Panel::Library(tab) => view.editor.show_library(tab, "", ""),
            Panel::Terrain(mode) => view.editor.activate_terrain_mode(mode),
            Panel::Tool(tool) => view.editor.tool = tool,
            Panel::Object => {
                let id = view
                    .editor
                    .doc
                    .as_mut()
                    .unwrap()
                    .add_record("Structures", [18, 20], "Neutral", "GAPOWR")
                    .unwrap();
                view.editor.commit(&scene, "fixture building");
                view.editor.select(Some(id));
            }
            Panel::Region => view.editor.tool = Tool::Region,
            Panel::Settings => view.workbench.settings = true,
            Panel::New => view.workbench.new_map = true,
            Panel::Random => view.workbench.random_map = true,
            Panel::Unsaved => view.pending = Some(Leave::Close),
            Panel::Help => view.workbench.help = true,
            Panel::Playtest => view.workbench.playtest = true,
            Panel::Campaign => view
                .workbench
                .mission
                .campaign
                .smoke_open(&root.join("test.map")),
            Panel::MapProperties(tab) => {
                view.workbench.map_settings.open = true;
                view.workbench.map_settings.tab = tab;
            }
            Panel::Mission(kind) => {
                let id = mission::ids(view.editor.doc.as_ref().unwrap(), kind)
                    .first()
                    .cloned()
                    .unwrap_or_default();
                view.workbench.mission.navigate(&view.editor, kind, id);
            }
            Panel::BaseNodes => {
                let house = mission::ids(view.editor.doc.as_ref().unwrap(), Kind::House)[0].clone();
                view.workbench
                    .mission
                    .navigate(&view.editor, Kind::House, house.clone());
                view.workbench.mission.base.start(house);
            }
        }
        view.scene = Some(scene);
        let before = view
            .editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        let canvas = std::cell::Cell::new(egui::Rect::NOTHING);
        let mut directory = String::from("D:/YR");
        let mut harness = crate::test_support::harness()
            .with_context_setup(setup)
            .with_accessibility_check(false)
            .with_max_steps(12)
            .with_size([1280., 800.])
            .build_ui(|ui| {
                egui::Panel::top("actions").show(ui, |ui| {
                    ui.horizontal(|ui| view.toolbar(ui, &directory));
                    view.quick_tools(ui);
                });
                egui::Panel::bottom("status").show(ui, |ui| view.status_bar(ui));
                egui::Panel::left("library")
                    .exact_size(248.)
                    .show(ui, |ui| view.toolbox(ui));
                egui::Panel::right("inspector")
                    .exact_size(218.)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical().show(ui, |ui| view.inspector(ui));
                    });
                egui::CentralPanel::default().show(ui, |ui| canvas.set(ui.max_rect()));
                view.settings_dialogs(ui.ctx(), &mut directory);
                view.dialogs(ui.ctx());
            });
        for size in [[1280., 800.], [900., 600.]] {
            harness.set_size(size.into());
            harness.run();
            let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            assert!(
                bounds.contains_rect(canvas.get())
                    && canvas.get().width() > 200.
                    && canvas.get().height() > 200.,
                "{name}: canvas squeezed: {:?}",
                canvas.get()
            );
            let id = match panel {
                Panel::Settings => Some("project-settings"),
                Panel::New => Some("new-map"),
                Panel::Random => Some("random-map"),
                Panel::Unsaved => Some("unsaved-map"),
                Panel::Help => Some("interaction-help"),
                Panel::Playtest => Some("playtest-settings"),
                Panel::Mission(_) => Some("mission-authoring"),
                Panel::Campaign => Some("campaign-project"),
                Panel::BaseNodes => Some("base-nodes-canvas"),
                Panel::MapProperties(_) => Some("map-properties"),
                _ => None,
            };
            if let Some(id) = id {
                let rect = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique(id)))
                    .unwrap();
                assert!(
                    bounds.expand(1.).contains_rect(rect),
                    "{name}: {rect:?} outside {bounds:?}"
                );
            }
            #[cfg(feature = "ui-test-video")]
            {
                let output =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/ui-layout-audit");
                std::fs::create_dir_all(&output).unwrap();
                harness
                    .render()
                    .unwrap()
                    .save(output.join(format!("{language:?}-{name}-{}.png", size[0])))
                    .unwrap();
            }
        }
        drop(harness);
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before,
            "{name}: document changed"
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn resource_settings_controls_stay_inside_viewport_after_resize() {
    use ra2_map_assets::map_resources::{MapResources, ResourcePath};
    let (mut view, root) = view();
    let map = root.join("resource-layout.map");
    std::fs::write(&map, b"[Map]\n").unwrap();
    MapResources {
        directories: vec![ResourcePath::map(root.canonicalize().unwrap())],
        ..Default::default()
    }
    .write(&map)
    .unwrap();
    view.name = map.display().to_string();
    view.show_project_settings();
    let mut directory = String::from("D:/YR");
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_size([1280., 800.])
        .build_ui(|ui| view.settings_dialogs(ui.ctx(), &mut directory));
    for size in [[1280., 800.], [900., 600.], [1280., 800.]] {
        harness.set_size(size.into());
        harness.run();
        let dialog = harness
            .ctx
            .memory(|m| m.area_rect(egui::Id::unique("project-settings")))
            .unwrap();
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        assert!(
            bounds.contains_rect(dialog),
            "settings outside viewport: {dialog:?}"
        );
        assert!(
            dialog.width() >= 640.,
            "remembered settings width is too small: {dialog:?}"
        );
        let add = harness
            .get_by_label(crate::i18n::text("添加素材文件夹…"))
            .rect();
        assert!(
            dialog.contains_rect(add),
            "resource actions outside dialog: {add:?}"
        );
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/resource-settings-layout");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(format!("settings-{}.png", size[0])))
                .unwrap();
        }
    }
    drop(harness);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_interface_playtest_flushes_focused_input_and_opens_the_shared_setup() {
    use egui_kittest::kittest::NodeT as _;

    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    let doc = view.editor.doc.as_mut().unwrap();
    for (section, key, value) in [
        ("VeraUI", "Parts", "Caption"),
        ("VeraUI.Caption", "Type", "Text"),
        ("VeraUI.Caption", "Label", "original"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    view.editor.commit(&scene, "fixture");
    view.workbench
        .map_settings
        .enter_layout_workspace(view.editor.doc.as_ref().unwrap());
    view.scene = Some(scene);
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_max_steps(16)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, view| {
                egui::Panel::top("playtest-layout-actions").show(ui, |ui| view.layout_toolbar(ui));
                egui::Panel::left("playtest-layout-tree")
                    .default_size(260.)
                    .show(ui, |ui| view.layout_components(ui));
                egui::Panel::right("playtest-layout-inspector")
                    .default_size(300.)
                    .show(ui, |ui| view.layout_properties(ui));
                egui::CentralPanel::default().show(ui, |ui| view.layout_workspace(ui));
                view.settings_dialogs(ui.ctx(), &mut String::new());
            },
            view,
        );
    harness.run();
    for size in [[1280., 800.], [900., 600.]] {
        harness.set_size(size.into());
        harness.run();
        let play = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "试玩")
            .rect();
        let save = harness.get_by_label("保存地图").rect();
        assert!(
            play.left() > save.right() && play.right() <= size[0],
            "{play:?}"
        );
    }
    harness.set_size([1280., 800.].into());
    harness.run();
    harness.get_by_label("选择组件 Caption").click();
    harness.run();
    let before = harness
        .state()
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字")
        .type_text("current UI");
    harness.run();
    assert!(harness.ctx.text_edit_focused());
    assert_eq!(
        harness
            .state()
            .editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "试玩")
        .click();
    harness.run();
    let view = harness.state();
    assert!(view.workbench.playtest);
    assert!(view.layout_workspace_active());
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .ini_text("VeraUI.Caption", "Label"),
        "current UI"
    );
    assert!(!view.workbench.map_settings.dirty());
    assert!(
        !view.editor.launching,
        "opening setup must not start a process"
    );
    assert!(harness.query_by_label("启动试玩").is_some());
    assert!(
        harness
            .query_by_label(
                "请完成或取消任务输入。地图设置中的修改须先应用，或关闭地图设置放弃未生效的修改。"
            )
            .is_none()
    );
    harness.state_mut().workbench.playtest = false;
    harness.run();
    harness.get_by_label("撤销").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称")
        .type_text("invalid name");
    harness.run();
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "试玩")
            .accesskit_node()
            .is_disabled()
    );
    assert!(!harness.state().workbench.playtest);
    assert_eq!(
        harness
            .state()
            .editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    let view = harness.into_state();
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_interface_png_import_requests_the_shared_resource_refresh() {
    use crate::map_ui_layout::{Draft, art_import};
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    let doc = view.editor.doc.as_mut().unwrap();
    for (section, key, value) in [
        ("VeraUI", "Parts", "Logo"),
        ("VeraUI.Logo", "Type", "Image"),
        ("VeraUI.Logo", "Art", "old.pcx"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    view.editor.commit(&scene, "fixture");
    let map = root.join("mission.yrm");
    let doc = view.editor.doc.as_ref().unwrap();
    let before = doc.snapshot().bytes().unwrap();
    std::fs::write(&map, &before).unwrap();
    view.workbench.map_settings.enter_layout_workspace(doc);
    view.editor.target = Some(map.clone());
    view.editor.refresh = false;
    view.editor.structural_refresh = false;
    view.scene = Some(scene);
    let source = root.join("logo.png");
    image::save_buffer_with_format(
        &source,
        &[1, 2, 3, 255],
        1,
        1,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_max_steps(16)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, view| {
                egui::Panel::top("import-layout-actions").show(ui, |ui| view.layout_toolbar(ui));
                egui::CentralPanel::default().show(ui, |ui| view.layout_workspace(ui));
            },
            view,
        );
    harness.run();
    let draft = Draft::read(harness.state().editor.doc.as_ref().unwrap());
    assert!(art_import::queue(&harness.ctx, &draft.parts[0], source));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        harness.step();
        if harness.state().map_resources_refresh {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "resource refresh never requested"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run();
    let view = harness.state_mut();
    assert!(view.editor.refresh && view.editor.structural_refresh);
    assert!(
        view.workbench
            .map_settings
            .take_layout_art_resources()
            .is_none(),
        "MapView must consume the result, not leave it in an editor-only queue"
    );
    let doc = view.editor.doc.as_ref().unwrap();
    let name = doc.ini_text("VeraUI.Logo", "Art");
    assert!(name.starts_with("mui_") && name.ends_with(".pcx"));
    let config = ra2_map_assets::map_resources::MapResources::read(&map)
        .unwrap()
        .unwrap();
    assert!(config.high_priority[0].path.join(&name).is_file());
    assert_eq!(std::fs::read(&map).unwrap(), before);
    assert_eq!(doc.undo_name(), Some("地图界面布局"));
    let view = harness.into_state();
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_repair_canvas_left_brush_previews_cancels_and_samples_release_position() {
    use ra2_map_document::document::{Target, TerrainValue, Value};
    use ra2_map_scene::{cliff_authoring, terrain_tools::TerrainMode};
    let (mut view, scene, root) =
        flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_authoring());
    let ctx = egui::Context::default();
    let doc = view.editor.doc.as_mut().unwrap();
    let line = cliff_authoring::polyline(doc, &scene, &[[28, 28], [46, 28]], 4, false).unwrap();
    line.apply(doc).unwrap();
    doc.commit("line");
    let missing: Vec<_> = line
        .edits
        .keys()
        .copied()
        .filter(|at| (32..=40).contains(&at[0]))
        .collect();
    let clear = scene.catalog.raw_tiles[&(scene.palette.tile_ids.unwrap().clear as u16)];
    for &at in &missing {
        doc.set(
            Target::Terrain(at),
            Some(Value::Terrain(TerrainValue {
                tile: clear,
                sub: 0,
                level: 4,
                ice: 0,
            })),
        )
        .unwrap();
    }
    view.editor.commit(&scene, "erase");
    view.editor.activate_terrain_mode(TerrainMode::CliffRepair);
    flat_frame(&mut view, &ctx, None, None, None);
    let snapshot = |view: &MapView| {
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    let before = snapshot(&view);
    let start = missing[0];
    let end = *missing.last().unwrap();
    for cancel in [true, false] {
        flat_frame(&mut view, &ctx, Some(start), Some(true), None);
        flat_frame(&mut view, &ctx, Some(start), None, None);
        assert!(view.editor.stroking);
        assert_eq!(snapshot(&view), before, "press and preview must not write");
        if cancel {
            flat_frame_button(
                &mut view,
                &ctx,
                Some(start),
                Some((egui::PointerButton::Secondary, true)),
                None,
            );
            flat_frame_button(
                &mut view,
                &ctx,
                Some(start),
                Some((egui::PointerButton::Secondary, false)),
                None,
            );
            flat_frame(&mut view, &ctx, Some(start), Some(false), None);
            assert_eq!(snapshot(&view), before);
            assert!(!view.editor.stroking);
        } else {
            // No intervening mouse-move frame: the release must paint the end too.
            flat_frame(&mut view, &ctx, Some(end), Some(false), None);
            assert!(!view.editor.stroking, "{}", view.editor.status);
            for &at in &missing {
                let v = view.editor.doc.as_ref().unwrap().terrain(at).unwrap();
                assert_ne!(v.tile, clear, "release missed cliff at {at:?}");
            }
            let after = snapshot(&view);
            view.editor.history(false, &scene);
            assert_eq!(snapshot(&view), before);
            view.editor.history(true, &scene);
            assert_eq!(snapshot(&view), after);
        }
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
