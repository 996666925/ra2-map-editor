use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn flat_height_readout_follows_the_pointer_at_sparse_scales_only() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let (mut view, _, root) = flat_authoring_view();
    flat_frame(&mut view, &ctx, None, None, None);
    let rect = view.workbench.canvas_rect.unwrap();
    let pos = rect.center();
    for (zoom, heights, expected) in [
        (0.15, true, true),
        (0.5, true, true),
        (0.5, false, false),
        (1., true, false),
    ] {
        view.zoom = zoom;
        view.workbench.flat_view.heights = heights;
        let output = crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200., 800.),
                )),
                events: vec![egui::Event::PointerMoved(pos)],
                ..Default::default()
            },
            |ui| view.canvas_inner(ui, None),
        );
        let readout = format!("{} 4", tr!(common.height));
        let found = output.shapes.iter().any(|s| {
            matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.text() == readout && t.pos.distance(pos) < 70.
            )
        });
        assert_eq!(found, expected, "zoom={zoom}, heights={heights}");
    }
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
            .document()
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
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    wheel(&mut view, egui::Modifiers::NONE);
    assert!(view.zoom > 1.);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    let zoom = view.zoom;
    wheel(&mut view, egui::Modifiers::CTRL);
    assert!(view.zoom > zoom);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn flat_terrain_canvas_drag_preview_commit_and_history_share_exact_cells() {
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    flat_frame(&mut view, &ctx, None, None, None);
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    flat_frame(&mut view, &ctx, Some([30, 30]), Some(true), None);
    flat_frame(&mut view, &ctx, Some([42, 42]), None, Some(egui::Key::F2));
    assert!(view.editor.flat_view, "a drag must not change projection");
    assert_eq!(
        view.hover.map(|i| [scene.cells[i].rx, scene.cells[i].ry]),
        Some([42, 42])
    );
    let plan = view.editor.plateau_preview_plan(&scene, [42, 42]).unwrap();
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    flat_frame(&mut view, &ctx, Some([42, 42]), Some(false), None);
    assert!(
        !view.editor.status.starts_with("本笔未修改"),
        "{}",
        view.editor.status
    );
    for (&at, &value) in &plan.edits {
        assert_eq!(view.editor.document().unwrap().terrain(at), Some(value));
    }
    let after = view.editor.document().unwrap().snapshot().bytes().unwrap();
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    view.editor.history(true, &scene);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        after
    );
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(!view.editor.flat_view);
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(view.editor.flat_view);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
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
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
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
fn overlay_canvas_drag_keeps_tracking_outside_the_map() {
    let (mut view, scene, root) =
        flat_authoring_view_with(authoring_fixture_with_pickable_ground());
    view.editor.activate_tool(crate::editing::Tool::Erase);
    // Erase normally has nothing to remove on a new map. Seed cells that
    // the off-map endpoint, and not the last hovered cell, will reach.
    let start = [54, 54];
    let path = [[54, 54], [55, 55], [60, 60]];
    let doc = view.editor.document_mut_for_test().unwrap();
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
    assert!(view.editor.gesture_active());
    frame(&mut view, vec![button(end_pos, false)]);
    for at in path {
        assert_eq!(
            view.editor.document().unwrap().overlay(at),
            (NO_OVERLAY_ID, 0)
        );
    }
    view.editor.history(false, &scene);
    for at in path {
        assert_eq!(view.editor.document().unwrap().overlay(at), (0, 0));
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
