use super::*;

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
            interface.left() >= flat.right() && (flat.center().y - interface.center().y).abs() < 1.,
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
fn flat_terrain_workspace_fits_compact_and_desktop_windows() {
    let (mut view, scene, root) = flat_authoring_view();
    ra2_map_scene::cliff_tools::plan(
        view.editor.document().unwrap(),
        &scene,
        ra2_map_scene::cliff_tools::rectangle([28, 28], [44, 44]),
        4,
    )
    .unwrap()
    .apply(view.editor.document_mut_for_test().unwrap())
    .unwrap();
    view.editor.commit(&scene, "fixture plateau");
    view.editor.tool = crate::editing::Tool::Select;
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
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
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn framework_and_flat_modes_are_mutually_exclusive_and_keep_other_tools() {
    let (mut view, _scene, root) = flat_authoring_view();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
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
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_mode_follows_tool_shortcuts_but_sketch_preserves_the_underlying_tool() {
    use crate::editing::Tool;

    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    flat_frame(&mut view, &ctx, None, None, None);

    for (key, tool) in [
        (egui::Key::V, Tool::Select),
        (egui::Key::I, Tool::Pick),
        (egui::Key::T, Tool::Tunnel),
        (egui::Key::B, Tool::Terrain),
    ] {
        flat_frame(&mut view, &ctx, None, None, Some(key));
        assert_eq!(view.editor.tool, tool);
        assert!(view.editor.flat_view);
    }
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::R));
    assert_eq!(view.editor.tool, Tool::Region);
    assert!(!view.editor.flat_view);

    view.editor.sketch.active = true;
    // Check both entry and the next frame, when the flat projection is already active.
    for _ in 0..2 {
        flat_frame(&mut view, &ctx, None, None, None);
        assert!(view.editor.sketch.active && view.editor.flat_view);
        assert_eq!(view.editor.tool, Tool::Region);
    }

    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(!view.editor.sketch.active && view.editor.flat_view);
    assert_eq!(view.editor.tool, Tool::Terrain);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mission_workspace_leaves_flat_mode_and_blocks_its_shortcut_until_closed() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    assert!(view.editor.flat_view);

    view.workbench.mission.open = true;
    flat_frame(&mut view, &ctx, None, None, None);
    assert!(!view.editor.flat_view);
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(!view.editor.flat_view);
    view.workbench.mission.open = false;
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(view.editor.flat_view);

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
        view.editor.document().unwrap(),
        &scene,
        ra2_map_scene::cliff_tools::rectangle([28, 28], [44, 44]),
        4,
    )
    .unwrap()
    .apply(view.editor.document_mut_for_test().unwrap())
    .unwrap();
    view.editor.commit(&scene, "plateau");
    view.editor.prepare_cliff_smoke_preview(&scene).unwrap();
    view.editor.set_framework(true);
    view.editor.flat_view = false;
    view.zoom = 0.75;
    view.scene = Some(scene);
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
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
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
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
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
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
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn canvas_mode_buttons_switch_exclusively_without_moving_the_map() {
    let (mut view, _, root) = flat_authoring_view();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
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
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
