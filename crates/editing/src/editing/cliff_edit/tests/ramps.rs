use super::*;
use ra2_map_mcp::contracts::RampMethod;

#[test]
fn two_point_ramp_options_switch_and_keep_cliff_height_separate() {
    use egui_kittest::kittest::Queryable as _;
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::RampEntrance);
    let mut harness = egui_kittest::Harness::<Editor>::builder()
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([300., 500.])
        .build_ui_state(|ui, e| e.plateau_options(ui, &scene), e);
    harness.run();
    assert!(harness.query_by_label("指定低地基准高度").is_some());
    harness.get_by_label("两点坡面").click();
    harness.run();
    assert!(harness.query_by_label("指定低地基准高度").is_none());
    assert_eq!(harness.state().ramp.method, RampMethod::TwoPoint);
    assert_eq!(harness.state().ramp.start_level, None);
    assert_eq!(harness.state().ramp.end_level, None);
    harness.get_by_label("指定终点高度").click();
    harness.run();
    harness.get_by_label("允许陡坡").click();
    harness.run();
    let config = harness.state().terrain_configuration();
    assert_eq!(config.ramp.width, 3);
    assert_eq!(config.ramp.end_level, Some(8));
    assert!(config.ramp.steep);
    let e = harness.state_mut();
    e.template_level = Some(123);
    polyline_key(e, &ctx, &scene, egui::Key::PageDown);
    assert_eq!(e.template_level, Some(123));
    harness.get_by_label("沿崖开口").click();
    harness.run();
    assert!(harness.query_by_label("指定低地基准高度").is_some());
    assert!(harness.query_by_label("指定终点高度").is_none());
    assert_eq!(harness.state().ramp.method, RampMethod::Cliff);
    harness.state_mut().publish_terrain_configuration(&config);
    assert_eq!(harness.state().terrain_configuration(), config);
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn two_point_ramp_uses_the_drag_preview_for_cancel_commit_and_undo() {
    let (mut e, ctx, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::RampEntrance);
    e.template_level = Some(123);
    e.ramp.method = RampMethod::TwoPoint;
    e.ramp.end_level = Some(7);
    let before = e.document().unwrap().snapshot().bytes().unwrap();
    let (start, end) = ([30, 33], [45, 39]);
    let camera = crate::camera::MapCamera {
        center: scene.bounds.center(),
        zoom: 0.75,
    };
    for flat in [false, true] {
        e.flat_view = flat;
        e.pointer(&scene, Some(start), true, true, false, None);
        e.pointer(&scene, Some(end), false, true, false, None);
        let first = e.plateau_preview_plan(&scene, end).unwrap();
        assert_eq!(first.base, 4);
        assert!(Arc::ptr_eq(
            &first,
            &e.cut_terrain_preview(&scene, Some(end)).unwrap()
        ));
        assert!(Arc::ptr_eq(
            &first,
            &e.plateau_preview_plan(&scene, end).unwrap()
        ));
        e.brush_modifiers(egui::Modifiers::SHIFT);
        e.pointer(&scene, Some(end), false, true, false, None);
        let steep = e.plateau_preview_plan(&scene, end).unwrap();
        assert!(!Arc::ptr_eq(&first, &steep));
        let frame = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.terrain_preview(ui.painter(), &scene, ui.max_rect(), &camera, Some(end));
        });
        assert!(frame.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(t) if t.galley.text().contains("坡面 4 → 7 层 · 宽 3 格 · 陡坡")
        )));
        assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), before);
        e.brush_modifiers(egui::Modifiers::NONE);
        e.pointer(&scene, Some(end), false, true, false, None);
        assert_eq!(
            e.plateau_preview_plan(&scene, end).unwrap().edits,
            first.edits
        );
        if flat {
            e.pointer(&scene, Some(end), false, false, true, None);
            assert!(!e.gesture_active(), "{}", e.status);
            for (&at, &v) in &first.edits {
                assert_eq!(e.document().unwrap().terrain(at), Some(v));
            }
            assert_eq!(
                e.cut_terrain_preview(&scene, None).unwrap().edits,
                first.edits
            );
            e.history(false, &scene);
            assert!(e.cut_terrain_preview(&scene, None).is_none());
        } else {
            assert!(e.cancel_active(&scene));
        }
        assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), before);
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn two_point_ramp_continues_before_scene_refresh_and_undoes_each_stroke() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::RampEntrance);
    e.ramp.method = RampMethod::TwoPoint;
    e.ramp.end_level = Some(7);
    let snapshot = |e: &Editor| e.document().unwrap().snapshot().bytes().unwrap();
    let before = snapshot(&e);
    let (start, joint, end) = ([30, 35], [41, 35], [52, 35]);
    e.pointer(&scene, Some(start), true, true, false, None);
    e.pointer(&scene, Some(joint), false, false, true, None);
    let first = e.cut_terrain_preview(&scene, None).unwrap();
    let after_first = snapshot(&e);
    assert_ne!(before, after_first);
    e.ramp.end_level = Some(9);
    for cancel in [true, false] {
        e.pointer(&scene, Some(joint), true, true, false, None);
        assert!(Arc::ptr_eq(
            &first,
            &e.cut_terrain_preview(&scene, Some(joint)).unwrap()
        ));
        e.pointer(&scene, Some(end), false, true, false, None);
        let next = e.plateau_preview_plan(&scene, end).unwrap();
        assert_eq!(next.base, 7);
        let combined = e.cut_terrain_preview(&scene, Some(end)).unwrap();
        let mut expected = first.edits.clone();
        expected.extend(&next.edits);
        assert!(expected.len() > next.edits.len());
        assert_eq!(combined.edits, expected);
        assert_eq!(snapshot(&e), after_first);
        if cancel {
            assert!(e.cancel_active(&scene));
            assert!(Arc::ptr_eq(
                &first,
                &e.cut_terrain_preview(&scene, None).unwrap()
            ));
        } else {
            e.pointer(&scene, Some(end), false, false, true, None);
            assert!(Arc::ptr_eq(
                &combined,
                &e.cut_terrain_preview(&scene, None).unwrap()
            ));
            for (&at, &v) in &combined.edits {
                assert_eq!(e.document().unwrap().terrain(at), Some(v));
            }
        }
    }
    let after_both = snapshot(&e);
    assert_ne!(after_both, after_first);
    e.history(false, &scene);
    assert_eq!(snapshot(&e), after_first);
    assert!(e.cut_terrain_preview(&scene, None).is_none());
    e.history(false, &scene);
    assert_eq!(snapshot(&e), before);
    e.history(true, &scene);
    e.history(true, &scene);
    assert_eq!(snapshot(&e), after_both);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn two_point_ramp_mirrors_endpoints_and_rejects_an_obstructed_reflection() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::RampEntrance);
    e.symmetry = SymmetryMode::Vertical;
    e.ramp.method = RampMethod::TwoPoint;
    e.ramp.end_level = Some(6);
    let (start, end) = ([26, 46], [36, 46]);
    let reflected = [46, 36];
    let before = e.document().unwrap().snapshot().bytes().unwrap();
    e.pointer(&scene, Some(start), true, true, false, None);
    let plan = e.plateau_preview_plan(&scene, end).unwrap();
    assert!(plan.edits.contains_key(&end) && plan.edits.contains_key(&reflected));
    e.pointer(&scene, Some(end), false, false, true, None);
    for (&at, &v) in &plan.edits {
        assert_eq!(e.document().unwrap().terrain(at), Some(v));
    }
    e.history(false, &scene);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), before);
    let doc = e.session.document.as_mut().unwrap();
    doc.set(Target::Overlay(reflected), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("obstruction");
    let blocked = doc.snapshot().bytes().unwrap();
    e.pointer(&scene, Some(start), true, true, false, None);
    assert!(e.plateau_preview_plan(&scene, end).is_err());
    e.pointer(&scene, Some(end), false, false, true, None);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), blocked);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cliff_ramp_previews_both_fitted_entrances_and_aborts_if_one_is_blocked() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    let doc = e.session.document.as_mut().unwrap();
    cliff_tools::plan(doc, &scene, cliff_tools::rectangle([25, 25], [45, 45]), 4)
        .unwrap()
        .apply(doc)
        .unwrap();
    doc.commit("plateau");
    let before = doc.snapshot().bytes().unwrap();
    let (start, end) = ([35, 45], [37, 45]);
    let reflected = [45, 35];
    let mut expected = cliff_authoring::ramp(doc, &scene, start, end, 4).unwrap();
    let other = cliff_authoring::ramp(doc, &scene, reflected, [45, 37], 4).unwrap();
    expected.edits.extend(other.edits);
    e.activate_terrain_mode(TerrainMode::RampEntrance);
    e.symmetry = SymmetryMode::Vertical;
    e.pointer(&scene, Some(start), true, true, false, None);
    e.pointer(&scene, Some(end), false, true, false, None);
    let preview = e.cut_terrain_preview(&scene, Some(end)).unwrap();
    assert_eq!(preview.edits, expected.edits);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), before);
    e.pointer(&scene, Some(end), false, false, true, None);
    for (&at, &v) in &expected.edits {
        assert_eq!(e.document().unwrap().terrain(at), Some(v));
    }
    e.history(false, &scene);
    let doc = e.session.document.as_mut().unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.set(Target::Overlay(reflected), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("obstruction");
    let blocked = doc.snapshot().bytes().unwrap();
    e.pointer(&scene, Some(start), true, true, false, None);
    assert!(e.plateau_preview_plan(&scene, end).is_err());
    e.pointer(&scene, Some(end), false, false, true, None);
    assert_eq!(e.document().unwrap().snapshot().bytes().unwrap(), blocked);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn manual_ramps_preview_and_stamp_from_the_lowest_subtile_on_level_zero() {
    let (mut e, _, root) = editor();
    let scene = scene_at_level(0);
    e.attach(&scene);
    let at = [35, 35];
    // Temperate #385 and #386 start three levels up. #384 and #387 start with a hole.
    for (name, anchor) in [("ramp02", 7), ("ramp03", 3), ("ramp01", 6), ("ramp04", 2)] {
        let choices = terrain_ui::choices(&scene, None, None, false, false, name);
        assert_eq!(choices.len(), 1);
        e.select_prepared_terrain_material(&scene, choices[0], false)
            .unwrap();
        let brush = &scene.brushes[e.brush];
        let plan = terrain_tools::template_placement(
            e.document().unwrap(),
            &scene,
            brush,
            at,
            e.template_level,
        )
        .unwrap();
        assert_eq!(brush.key.sub_tile, anchor);
        assert!(plan.iter().any(|(cell, v)| *cell == at && v.level == 0));
        assert_eq!(plan.iter().map(|(_, v)| v.level).max(), Some(4));
        e.pointer(&scene, Some(at), true, true, false, None);
        e.pointer(&scene, Some(at), false, false, true, None);
        for (cell, value) in plan {
            assert_eq!(e.document().unwrap().terrain(cell), Some(value));
        }
        e.history(false, &scene);
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ramp_gesture_widens_and_shrinks_preview_then_commits_once() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    cliff_tools::plan(
        e.session.document.as_ref().unwrap(),
        &scene,
        cliff_tools::rectangle([25, 25], [45, 45]),
        4,
    )
    .unwrap()
    .apply(e.session.document.as_mut().unwrap())
    .unwrap();
    e.commit(&scene, "plateau");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::RampEntrance;
    for (start, axis) in [([35, 45], 0), ([45, 35], 1), ([35, 25], 0), ([25, 35], 1)] {
        for sign in [-1, 1] {
            e.pointer(&scene, Some(start), true, true, false, None);
            let narrow = e.plateau_preview_plan(&scene, start).unwrap();
            let mut end = start;
            end[axis] = (i32::from(end[axis]) + sign * 4) as u16;
            e.pointer(&scene, Some(end), false, true, false, None);
            let wide = e.plateau_preview_plan(&scene, end).unwrap();
            assert_eq!(wide.edits.len(), narrow.edits.len() + 16);
            assert!(Arc::ptr_eq(
                &wide,
                &e.plateau_preview_plan(&scene, end).unwrap()
            ));
            end[axis] = (i32::from(start[axis]) + sign * 2) as u16;
            e.pointer(&scene, Some(end), false, true, false, None);
            let shrunk = e.plateau_preview_plan(&scene, end).unwrap();
            assert_eq!(shrunk.edits.len(), narrow.edits.len() + 8);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            e.pointer(&scene, None, false, false, true, None);
            assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
            for (&at, &v) in &shrunk.edits {
                assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
            }
            let after = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            e.history(true, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                after
            );
            e.history(false, &scene);
        }
    }
    e.pointer(&scene, Some([35, 45]), true, true, false, None);
    e.pointer(&scene, Some([55, 45]), false, false, true, None);
    assert!(e.status.starts_with("本笔未修改"), "{}", e.status);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn corner_ramp_gesture_converts_the_corner_and_release_matches_preview() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    cliff_tools::plan(
        e.session.document.as_ref().unwrap(),
        &scene,
        cliff_tools::rectangle([25, 25], [45, 45]),
        4,
    )
    .unwrap()
    .apply(e.session.document.as_mut().unwrap())
    .unwrap();
    e.commit(&scene, "plateau");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::RampEntrance;
    for (corner, signs) in [
        ([25, 25], [1, 1]),
        ([45, 25], [-1, 1]),
        ([25, 45], [1, -1]),
        ([45, 45], [-1, -1]),
    ] {
        for axis in 0..2 {
            e.pointer(&scene, Some(corner), true, true, false, None);
            assert!(e.plateau_preview_plan(&scene, corner).is_ok());
            let mut end = corner;
            end[axis] = (i32::from(end[axis]) + signs[axis] * 4) as u16;
            e.pointer(&scene, Some(end), false, true, false, None);
            let p = e.plateau_preview_plan(&scene, end).unwrap();
            let id = scene.palette.raw_ids[&p.edits[&corner].tile];
            let cell = scene.palette.templates[&(id, 0)].cells[0].unwrap();
            assert!(
                (5..=8).contains(&cell.slope),
                "the clicked corner itself must slope"
            );
            assert_eq!(p.edits[&corner].level, 7);
            assert!(Arc::ptr_eq(
                &p,
                &e.plateau_preview_plan(&scene, end).unwrap()
            ));
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            e.pointer(&scene, None, false, false, true, None);
            assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
            for (&at, &v) in &p.edits {
                assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
            }
            let after = e
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap();
            e.history(false, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            e.history(true, &scene);
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                after
            );
            e.history(false, &scene);
        }
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn joining_an_existing_corner_and_straight_ramp_previews_and_commits_as_one_edit() {
    let (mut e, _, root) = editor();
    let scene = scene();
    e.attach(&scene);
    cliff_tools::plan(
        e.session.document.as_ref().unwrap(),
        &scene,
        cliff_tools::rectangle([25, 25], [45, 45]),
        4,
    )
    .unwrap()
    .apply(e.session.document.as_mut().unwrap())
    .unwrap();
    e.commit(&scene, "plateau");
    e.tool = Tool::Terrain;
    e.terrain_mode = TerrainMode::RampEntrance;
    for corner_first in [true, false] {
        let (a, b, c, d) = if corner_first {
            ([45, 45], [45, 45], [35, 45], [41, 45])
        } else {
            ([35, 45], [41, 45], [45, 45], [45, 45])
        };
        e.pointer(&scene, Some(a), true, true, false, None);
        e.pointer(&scene, Some(b), false, false, true, None);
        assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
        let before = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        e.pointer(&scene, Some(c), true, true, false, None);
        e.pointer(&scene, Some(d), false, true, false, None);
        let p = e.plateau_preview_plan(&scene, d).unwrap();
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        e.pointer(&scene, None, false, false, true, None);
        assert!(!e.status.starts_with("本笔未修改"), "{}", e.status);
        for (&at, &v) in &p.edits {
            assert_eq!(e.session.document.as_ref().unwrap().terrain(at), Some(v));
        }
        let after = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        e.history(false, &scene);
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        e.history(true, &scene);
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            after
        );
        e.history(false, &scene);
        e.history(false, &scene);
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
