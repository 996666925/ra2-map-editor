use super::*;
use crate::document::cell_line;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[test]
fn interaction_summary_tracks_uncommitted_brush_and_tunnel_paths() {
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    scene.brushes[0].raw = 1;
    editor.attach(&scene);
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Subtile;
    editor.auto_lat = false;
    // A previous completed stroke must survive cancelling the next one.
    editor.pointer(&scene, Some([19, 20]), true, true, false, None);
    editor.pointer(&scene, Some([19, 20]), false, false, true, None);
    let baseline = editor.document().unwrap().snapshot().bytes().unwrap();
    let undo = editor.document().unwrap().history_token(false);
    assert!(undo.is_some());
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    let first = editor.interaction_state();
    assert_eq!(first["gesture"], "brush");
    assert_eq!(first["brush"]["cells"], 1);
    assert_ne!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        baseline
    );
    editor.pointer(&scene, Some([21, 20]), false, true, false, None);
    assert_ne!(
        first["brush"]["content_id"],
        editor.interaction_state()["brush"]["content_id"]
    );
    editor.cancel_operation(&scene);
    assert_eq!(editor.interaction_state()["active"], false);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        baseline
    );
    assert_eq!(editor.document().unwrap().history_token(false), undo);

    editor.activate_tool(Tool::Tunnel);
    let empty = editor.interaction_state();
    assert!(!editor.gesture_active());
    assert_eq!(empty["active"], true);
    assert_eq!(empty["tunnel"]["points"], 0);
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    let first = editor.interaction_state();
    editor.pointer(&scene, Some([23, 20]), false, true, false, None);
    let next = editor.interaction_state();
    assert_eq!(next["tunnel"]["points"], 4);
    assert_ne!(empty["tunnel"]["content_id"], first["tunnel"]["content_id"]);
    assert_ne!(first["tunnel"]["content_id"], next["tunnel"]["content_id"]);
    editor.cancel_operation(&scene);
    assert_eq!(editor.tool, Tool::Select);
    assert_eq!(editor.interaction_state()["active"], false);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        baseline
    );
    assert_eq!(editor.document().unwrap().history_token(false), undo);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn off_canvas_release_commits_only_the_captured_overlay_stroke() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.tool = Tool::Overlay;
    editor.overlay_id = 102;
    editor.overlay_frame = 7;
    editor.auto_walls = false;
    let before = editor.document().unwrap().snapshot().bytes().unwrap();

    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    editor.tool = Tool::Region;
    editor.overlay_id = 103;
    editor.pointer(&scene, Some([22, 20]), false, true, false, None);
    editor.pointer(&scene, None, false, false, true, None);
    assert!(!editor.gesture_active());
    assert!(editor.interaction_state()["brush"].is_null());
    for x in 20..=22 {
        assert_eq!(editor.document().unwrap().overlay([x, 20]), (102, 7));
    }
    editor.history(false, &scene);
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert!(editor.document().unwrap().undo_name().is_none());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn brush_update_error_rolls_back_earlier_samples_and_cached_overlays() {
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    Arc::make_mut(&mut scene.catalog).ore = Some(102);
    editor.attach(&scene);
    editor.tool = Tool::Ore;
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert_eq!(editor.overlays[&[20, 20]].0, 102);

    Arc::make_mut(&mut scene.catalog).ore = None;
    editor.pointer(&scene, Some([21, 20]), false, false, true, None);
    assert!(!editor.gesture_active());
    assert!(editor.feedback().is_empty());
    assert!(!editor.overlays.contains_key(&[20, 20]));
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert!(editor.document().unwrap().undo_name().is_none());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn completed_feedback_is_read_only_and_independent_of_gesture_activity() {
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    scene.brushes[0].raw = 1;
    editor.attach(&scene);
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Subtile;
    editor.auto_lat = false;
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    // Once captured, the gesture keeps its owner through later pointer samples.
    editor.tool = Tool::Select;
    assert!(editor.tracks_projected_drag());
    editor.pointer(&scene, Some([20, 20]), false, false, true, None);

    assert!(!editor.gesture_active());
    assert!(!editor.feedback().is_empty());
    editor.clear_completed_feedback();
    assert!(editor.feedback().is_empty());

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cancel_rolls_back_a_captured_brush_after_the_current_tool_changes_to_move() {
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    scene.brushes[0].raw = 1;
    editor.attach(&scene);
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Subtile;
    editor.auto_lat = false;
    let before = editor.document().unwrap().snapshot().bytes().unwrap();

    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert!(editor.gesture_active());
    assert_ne!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor.tool = Tool::Move;

    assert!(editor.cancel_active(&scene));
    assert!(!editor.gesture_active());
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert!(editor.document().unwrap().undo_name().is_none());

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn active_height_brush_keeps_its_shift_semantics_after_the_tool_changes() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Raise;
    editor.smooth_heights = true;
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert!(editor.gesture_active());

    editor.tool = Tool::Select;
    editor.brush_modifiers(egui::Modifiers::SHIFT);
    editor.pointer(&scene, Some([24, 22]), false, true, false, None);

    assert_eq!(editor.gesture.brush_direction.line_origin(), None);
    editor.pointer(&scene, Some([24, 22]), false, false, true, None);
    assert!(!editor.gesture_active());

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ini_commits_and_history_keep_spatial_caches_until_the_scene_changes() {
    let (mut editor, ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let revision = editor.visual_revision;
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    editor.commit(&scene, "event");
    assert!(editor.refresh);
    assert_eq!(editor.visual_revision, revision);
    editor.refresh = false;
    editor.history(false, &scene);
    assert!(editor.refresh);
    assert_eq!(editor.visual_revision, revision);
    assert!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .ini_value("Events", "TRIGGER")
            .is_none()
    );
    editor.history(true, &scene);
    assert_eq!(editor.visual_revision, revision);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .ini_text("Events", "TRIGGER"),
        "1,13,0,2"
    );
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    editor.commit(&scene, "unit");
    assert!(editor.visual_revision > revision);
    let revision = editor.visual_revision;
    editor.history(false, &scene);
    assert!(editor.visual_revision > revision);
    drop(editor);
    drop(ctx);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn alt_line_retracts_the_previous_diagonal_segment_and_freezes_no_lat_on_press() {
    let (mut e, _, root) = editor();
    let mut scene = terrain_scene();
    scene.brushes[0].raw = 1;
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Subtile);
    e.auto_lat = true;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.brush_modifiers(egui::Modifiers {
        alt: true,
        ctrl: true,
        shift: true,
        ..Default::default()
    });
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert!(!e.gesture.stroke.as_ref().unwrap().settings().lat);
    e.cancel_active(&scene);
    e.auto_lat = false;
    e.brush_modifiers(egui::Modifiers::ALT);
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([25, 23]), false, true, false, None);
    e.pointer(&scene, Some([22, 25]), false, false, true, None);
    let expected: BTreeSet<_> = cell_line([20, 20], [22, 25]).into_iter().collect();
    assert_eq!(e.gesture.feedback, expected);
    for at in cell_line([20, 20], [25, 23]) {
        if !expected.contains(&at) {
            assert_eq!(
                e.session
                    .document
                    .as_ref()
                    .unwrap()
                    .terrain(at)
                    .unwrap()
                    .tile,
                0
            );
        }
    }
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shift_locks_terrain_brushes_to_one_axis_including_preview_release_and_history() {
    for mode in [
        TerrainMode::Subtile,
        TerrainMode::Template,
        TerrainMode::Raise,
    ] {
        let (mut e, ctx, root) = editor();
        let mut scene = terrain_scene();
        // Give the synthetic brush a distinct saved tile value.
        scene.brushes[0].raw = 1;
        e.attach(&scene);
        e.tool = Tool::Terrain;
        e.terrain_mode = mode;
        e.template_level = Some(2);
        e.smooth_heights = false;
        e.auto_lat = false;
        let before = e
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        e.brush_modifiers(egui::Modifiers::SHIFT);
        e.pointer(&scene, Some([20, 20]), true, true, false, None);
        e.pointer(&scene, Some([24, 21]), false, true, false, None);
        assert_eq!(e.gesture.feedback, (20..=24).map(|x| [x, 20]).collect());

        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
        let camera = crate::camera::MapCamera {
            center: scene.bounds.center(),
            zoom: 1.,
        };
        let draw = |e: &mut Editor, at| {
            crate::test_support::run_ui(&ctx, Default::default(), |ui| {
                e.terrain_preview(ui.painter(), &scene, rect, &camera, Some(at));
            })
            .shapes
        };
        assert_eq!(
            draw(&mut e, [21, 27]),
            draw(&mut e, [21, 20]),
            "the preview must follow the locked axis even when the cursor crosses the other axis"
        );
        e.pointer(&scene, Some([21, 27]), false, true, false, None);
        assert_eq!(e.gesture.feedback, BTreeSet::from([[20, 20], [21, 20]]));
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .terrain([24, 20])
                .unwrap()
                .tile,
            0
        );
        e.pointer(&scene, Some([18, 27]), false, true, false, None);
        assert_eq!(e.gesture.feedback, (18..=20).map(|x| [x, 20]).collect());
        e.pointer(&scene, Some([20, 27]), false, true, false, None);
        assert_eq!(e.gesture.feedback, BTreeSet::from([[20, 20]]));
        e.pointer(&scene, Some([26, 25]), false, true, false, None);
        // Shrink again in the release frame: commit only the final line.
        e.pointer(&scene, Some([23, 25]), false, false, true, None);
        assert!(!e.gesture_active());
        assert_eq!(e.gesture.feedback, (20..=23).map(|x| [x, 20]).collect());
        let doc = e.session.document.as_ref().unwrap();
        for x in 20..=23 {
            let value = doc.terrain([x, 20]).unwrap();
            if mode == TerrainMode::Raise {
                assert_eq!(value.level, 1);
            } else {
                assert_eq!(value.tile, 1);
            }
        }
        assert_eq!(doc.terrain([24, 21]).unwrap().level, 0);
        assert_eq!(doc.terrain([24, 21]).unwrap().tile, 0);
        assert_eq!(doc.terrain([24, 20]).unwrap().level, 0);
        assert_eq!(doc.terrain([24, 20]).unwrap().tile, 0);
        let after = doc.snapshot().bytes().unwrap();
        assert_ne!(after, before);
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
        drop(e);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn shift_can_toggle_during_a_brush_stroke_and_reentry_starts_a_new_constraint() {
    let (mut e, _, root) = editor();
    let mut scene = terrain_scene();
    Arc::make_mut(&mut scene.catalog).ore = Some(102);
    e.attach(&scene);
    e.tool = Tool::Ore;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([21, 21]), false, true, false, None);
    e.brush_modifiers(egui::Modifiers::SHIFT);
    e.pointer(&scene, Some([22, 24]), false, true, false, None);
    assert!(e.gesture.feedback.contains(&[21, 24]));
    assert!(!e.gesture.feedback.contains(&[22, 24]));
    e.brush_modifiers(egui::Modifiers::NONE);
    e.pointer(&scene, Some([23, 24]), false, true, false, None);
    assert!(e.gesture.feedback.contains(&[23, 24]));
    e.brush_modifiers(egui::Modifiers::SHIFT);
    e.pointer(&scene, Some([26, 25]), false, true, false, None);
    assert!(e.gesture.feedback.contains(&[26, 24]));
    assert!(!e.gesture.feedback.contains(&[26, 25]));
    e.pointer(&scene, Some([24, 26]), false, true, false, None);
    assert!(e.gesture.feedback.contains(&[21, 21]));
    assert!(e.gesture.feedback.contains(&[21, 24]));
    assert!(e.gesture.feedback.contains(&[24, 24]));
    assert!(!e.gesture.feedback.contains(&[26, 24]));
    assert_eq!(
        e.session.document.as_ref().unwrap().overlay([26, 24]).0,
        NO_OVERLAY_ID
    );
    assert!(!e.overlays.contains_key(&[26, 24]));
    let painted = e.gesture.feedback.clone();
    e.pointer(&scene, None, false, true, false, None);
    e.pointer(&scene, Some([28, 20]), false, true, false, None);
    e.pointer(&scene, Some([29, 23]), false, false, true, None);
    assert_eq!(
        e.gesture.feedback,
        painted
            .into_iter()
            .chain((20..=23).map(|y| [28, y]))
            .collect()
    );
    e.history(false, &scene);
    assert_eq!(
        e.session.document.as_ref().unwrap().overlay([28, 23]).0,
        NO_OVERLAY_ID
    );
    // A new stroke with Shift still held must choose its own origin and axis.
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([24, 21]), false, false, true, None);
    assert_eq!(e.gesture.feedback, (20..=24).map(|x| [x, 20]).collect());
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn wide_overlay_brush_keeps_type_255_through_erase_and_history() {
    let (mut e, _, root) = editor();
    let mut scene = terrain_scene();
    Arc::make_mut(&mut scene.catalog).overlays = (0..=300).map(|i| format!("TYPE{i}")).collect();
    Arc::make_mut(&mut scene.sprites).complete = true;
    e.attach(&scene);
    for (x, id) in [(20, 255), (21, 300)] {
        e.select_overlay_material(&scene, &format!("TYPE{id}"))
            .unwrap();
        e.pointer(&scene, Some([x, 20]), true, true, false, None);
        e.pointer(&scene, Some([x, 20]), false, false, true, None);
        assert_eq!(e.overlays[&[x, 20]], (id, 0));
    }
    let bytes = e.document().unwrap().snapshot().bytes().unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes).unwrap();
    assert_eq!(map.basic.new_ini_format, Some(5));
    assert_eq!(
        map.overlays
            .iter()
            .map(|o| o.overlay_id)
            .collect::<Vec<_>>(),
        [255, 300]
    );
    e.tool = Tool::Erase;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([20, 20]), false, false, true, None);
    assert!(!e.overlays.contains_key(&[20, 20]));
    e.history(false, &scene);
    assert_eq!(e.overlays[&[20, 20]], (255, 0));
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shift_erase_retraction_restores_original_overlays_under_a_wide_brush() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    for x in 19..=26 {
        for y in 19..=20 {
            e.session
                .document
                .as_mut()
                .unwrap()
                .set(Target::Overlay([x, y]), Some(Value::Overlay(102, 7)))
                .unwrap();
        }
    }
    e.commit(&scene, "original resources");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.tool = Tool::Erase;
    e.erase_brush_size = 2;
    e.brush_modifiers(egui::Modifiers::SHIFT);
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, Some([26, 21]), false, true, false, None);
    assert!(!e.overlays.contains_key(&[26, 20]));
    e.pointer(&scene, Some([22, 21]), false, false, true, None);
    for x in 19..=26 {
        for y in 19..=20 {
            let expected = if x <= 22 {
                (NO_OVERLAY_ID, 0)
            } else {
                (102, 7)
            };
            assert_eq!(
                e.session.document.as_ref().unwrap().overlay([x, y]),
                expected
            );
            assert_eq!(e.overlays.contains_key(&[x, y]), x > 22);
        }
    }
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eraser_checkboxes_combine_terrain_and_object_erase_in_one_stroke() {
    use egui_kittest::kittest::Queryable as _;
    use vera20k_core::rules::{art_data::ArtRegistry, ini_parser::IniFile};

    let (mut e, _, root) = editor();
    let mut scene = terrain_scene();
    let clear_id = scene.palette.tile_ids.unwrap().clear as u16;
    let catalog = Arc::make_mut(&mut scene.catalog);
    catalog.raw_tiles.insert(clear_id, 42);
    catalog.art = Arc::new(ArtRegistry::from_ini(&IniFile::from_str(
        "[BUILDING]\nFoundation=3x2\n",
    )));
    e.attach(&scene);
    let start = [20, 20];
    let end = [22, 20];
    let untouched = [21, 21];
    let original = TerrainValue {
        tile: 79,
        sub: 3,
        level: 4,
        ice: 1,
    };
    let doc = e.session.document.as_mut().unwrap();
    for at in [start, [21, 20], end, untouched] {
        doc.set(Target::Terrain(at), Some(Value::Terrain(original)))
            .unwrap();
        doc.set(Target::Overlay(at), Some(Value::Overlay(102, 7)))
            .unwrap();
    }
    let object = doc.add_record("Units", end, "Neutral", "HTNK").unwrap();
    let building = doc
        .add_record("Structures", [20, 19], "Neutral", "BUILDING")
        .unwrap();
    doc.waypoint(9, end).unwrap();
    e.commit(&scene, "original terrain and overlays");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.activate_tool(Tool::Erase);
    e.erase_brush_size = 1;
    e.pointer(&scene, Some(start), true, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    assert_eq!(doc.overlay(start), (NO_OVERLAY_ID, 0));
    assert_eq!(doc.terrain(start), Some(original));
    e.history(false, &scene);

    {
        let _language = crate::i18n::enter(crate::i18n::Language::English);
        let mut harness = crate::test_support::harness()
            .with_accessibility_check(false)
            .with_size([320., 480.])
            .build_ui(|ui| e.tool_options(ui, &scene));
        let role = egui::accesskit::Role::CheckBox;
        harness.get_by_role_and_label(role, "Erase height");
        for label in ["Erase terrain", "Erase objects", "Erase overlays"] {
            harness.get_by_role_and_label(role, label).click();
            harness.run();
        }
    }

    e.pointer(&scene, Some(start), true, true, false, None);
    e.pointer(&scene, Some(end), false, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    for at in [start, [21, 20], end] {
        assert_eq!(
            doc.terrain(at),
            Some(TerrainValue {
                tile: 42,
                sub: 0,
                level: original.level,
                ice: 0,
            })
        );
        assert_eq!(doc.overlay(at), (102, 7));
    }
    assert_eq!(doc.terrain(untouched), Some(original));
    assert!(doc.record(object).is_none());
    assert!(
        doc.record(building).is_none(),
        "brush hit the foundation below its anchor"
    );
    assert!(
        doc.record_iter()
            .any(|(_, record)| record.section == "Waypoints" && record.cell() == Some(end))
    );
    let after = doc.snapshot().bytes().unwrap();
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn eraser_height_only_and_empty_selections_leave_other_layers_intact() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let at = [20, 20];
    let value = TerrainValue {
        tile: 4,
        sub: 1,
        level: 8,
        ice: 1,
    };
    let doc = e.session.document.as_mut().unwrap();
    doc.set(Target::Terrain(at), Some(Value::Terrain(value)))
        .unwrap();
    doc.set(Target::Overlay(at), Some(Value::Overlay(102, 7)))
        .unwrap();
    let unit = doc.add_record("Units", at, "Neutral", "HTNK").unwrap();
    e.commit(&scene, "raised cell with overlay and unit");
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.activate_tool(Tool::Erase);
    e.erase_brush_size = 1;
    e.erase_layers.overlays = false;
    e.pointer(&scene, Some(at), true, false, true, None);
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
    e.erase_layers.height = true;
    e.pointer(&scene, Some(at), true, false, true, None);
    let doc = e.session.document.as_ref().unwrap();
    assert_eq!(doc.terrain(at), Some(TerrainValue { level: 0, ..value }));
    assert_eq!(doc.overlay(at), (102, 7));
    assert!(doc.record(unit).is_some());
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
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn custom_height_modes_freeze_on_press_and_undo_as_one_stroke() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Raise);
    e.smooth_heights = false;
    e.auto_lat = false;
    e.height_step = 4;
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.height_step = 1;
    e.height_absolute = true;
    e.height_target = 9;
    e.pointer(&scene, Some([21, 20]), false, true, false, None);
    e.pointer(&scene, Some([20, 20]), false, false, true, None);
    for at in [[20, 20], [21, 20]] {
        assert_eq!(
            e.session
                .document
                .as_ref()
                .unwrap()
                .terrain(at)
                .unwrap()
                .level,
            4
        );
    }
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
    e.height_target = 7;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.height_target = 12;
    e.pointer(&scene, None, false, false, true, None);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        7
    );
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([21, 20])
            .unwrap()
            .level,
        4
    );
    e.activate_terrain_mode(TerrainMode::Lower);
    e.height_target = 5;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.pointer(&scene, None, false, false, true, None);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        5
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn height_drag_deduplicates_revisited_cells_samples_release_and_undoes_once() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Raise;
    editor.smooth_heights = false;
    editor.auto_lat = false;
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    editor.pointer(&scene, Some([21, 20]), false, true, false, None);
    editor.pointer(&scene, Some([20, 20]), false, true, false, None);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        0,
        "height stroke is previewed until release"
    );
    // A sidebar may change the current tool in the release frame.
    editor.tool = Tool::Erase;
    editor.pointer(&scene, Some([22, 20]), false, false, true, None);
    let doc = editor.session.document.as_ref().unwrap();
    for x in 20..=22 {
        assert_eq!(doc.terrain([x, 20]).unwrap().level, 1);
    }
    let after = doc.snapshot().bytes().unwrap();
    editor.history(false, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn invalid_fill_cancels_the_stroke_and_keeps_document_and_history_unchanged() {
    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    let b = &scene.brushes[0];
    Arc::get_mut(&mut scene.palette)
        .unwrap()
        .templates
        .get_mut(&(b.key.tile_id, b.key.variant))
        .unwrap()
        .width = 2;
    editor.attach(&scene);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Fill;
    editor.pointer(&scene, Some([20, 20]), true, false, true, None);
    assert!(!editor.gesture_active());
    assert!(editor.status.contains("1×1"));
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    assert!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .undo_name()
            .is_none()
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn template_height_is_frozen_on_press_and_invalid_preview_does_not_write() {
    let (mut editor, ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor.tool = Tool::Terrain;
    editor.terrain_mode = TerrainMode::Template;
    editor.auto_lat = false;
    editor.template_level = Some(3);
    editor.pointer(&scene, Some([20, 20]), true, true, false, None);
    editor.template_level = Some(8);
    editor.pointer(&scene, Some([21, 20]), false, false, true, None);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        3
    );
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .terrain([21, 20])
            .unwrap()
            .level,
        3
    );
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.template_level = Some(128);
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        let rect = ui.max_rect();
        editor.terrain_preview(
            ui.painter(),
            &scene,
            rect,
            &crate::camera::MapCamera {
                center: scene.bounds.center(),
                zoom: 1.,
            },
            Some([20, 20]),
        );
    });
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    editor.pointer(&scene, Some([22, 20]), true, false, true, None);
    assert!(editor.status.starts_with("本笔未修改"));
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
