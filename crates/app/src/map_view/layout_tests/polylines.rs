use super::*;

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
