use super::*;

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
        assert_eq!(
            ra2_map_scene::terrain_tools::value(doc, &scene, at),
            value,
            "{at:?}"
        );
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
fn plateau_cut_targets_lower_tiers_and_protects_overlying_terraces() {
    use ra2_map_scene::{cliff_authoring, cliff_tools, terrain_tools::TerrainMode};

    let (mut view, root) = view();
    let mut install = authoring_fixture_with_pickable_ground().install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let initial_scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "nested.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 100,
            height: 100,
            level: 0,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    view.editor.attach(&initial_scene);
    view.editor.activate_terrain_mode(TerrainMode::Plateau);
    view.scene = Some(initial_scene.clone());

    let doc = view.editor.doc.as_mut().unwrap();
    for (bounds, base) in [
        (([40, 40], [120, 120]), 0),
        (([52, 52], [108, 108]), 4),
        (([64, 64], [96, 96]), 8),
    ] {
        cliff_authoring::reshape(
            doc,
            &initial_scene,
            cliff_tools::rectangle(bounds.0, bounds.1),
            base,
            false,
        )
        .unwrap()
        .apply(doc)
        .unwrap();
        doc.commit("nested terrace");
    }
    for (at, level) in [([45, 80], 4), ([56, 80], 8), ([80, 80], 12)] {
        assert_eq!(
            ra2_map_scene::terrain_tools::value(doc, &initial_scene, at).level,
            level
        );
    }

    // A single drag must not cut through the middle and upper terraces.
    let before_rejected = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let scene = initial_scene.clone();
    view.editor.activate_terrain_mode(TerrainMode::PlateauCut);
    for fixed in [None, Some(0), Some(4)] {
        view.editor.template_level = fixed;
        view.editor
            .pointer(&scene, Some([45, 80]), true, true, false, None);
        view.editor
            .pointer(&scene, Some([108, 108]), false, true, false, None);
        let error = view
            .editor
            .plateau_preview_plan(&scene, [108, 108])
            .err()
            .expect("a multi-tier cut preview must be rejected");
        assert!(error.to_string().contains("一次只能切除一层"), "{error:#}");
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before_rejected
        );
        view.editor
            .pointer(&scene, Some([108, 108]), false, false, true, None);
        assert_eq!(
            view.editor
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before_rejected,
            "releasing an invalid cut preview must not commit edits"
        );
    }

    for (start, end, base, lowered, kept_top, highest_cut_base) in [
        ([45, 80], [47, 85], 0, [46, 82], [80, 80], 0),
        ([56, 80], [58, 85], 4, [57, 82], [80, 80], 4),
    ] {
        let before = view
            .editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        let scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "nested.map",
            "test".into(),
            before.clone(),
            Instant::now(),
        )
        .unwrap();
        view.editor.attach(&scene);
        view.editor.activate_terrain_mode(TerrainMode::PlateauCut);
        view.scene = Some(scene.clone());
        view.editor.template_level = None;

        view.editor
            .pointer(&scene, Some(start), true, true, false, None);
        assert!(view.editor.stroking);
        view.editor
            .pointer(&scene, Some(end), false, true, false, None);
        let plan = view.editor.plateau_preview_plan(&scene, end).unwrap();
        assert_eq!(plan.base, base);
        assert_eq!(
            plan.cliffs.iter().map(|stamp| stamp.base).max(),
            Some(highest_cut_base)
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
        view.editor
            .pointer(&scene, Some(end), false, false, true, None);
        assert!(!view.editor.stroking);

        {
            let doc = view.editor.doc.as_ref().unwrap();
            for (&at, &terrain) in &plan.edits {
                assert_eq!(
                    ra2_map_scene::terrain_tools::value(doc, &scene, at),
                    terrain,
                    "{at:?}"
                );
            }
            assert_eq!(
                ra2_map_scene::terrain_tools::value(doc, &scene, lowered).level,
                base
            );
            assert_eq!(
                ra2_map_scene::terrain_tools::value(doc, &scene, kept_top).level,
                12
            );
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
        view.editor.history(true, &scene);
        let doc = view.editor.doc.as_ref().unwrap();
        assert_eq!(
            ra2_map_scene::terrain_tools::value(doc, &scene, lowered).level,
            base
        );
        assert_eq!(
            ra2_map_scene::terrain_tools::value(doc, &scene, kept_top).level,
            12
        );
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
