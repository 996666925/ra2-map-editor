use super::*;

#[test]
fn mirrored_road_routes_reflect_the_resolved_staircase_and_commit_it_once() {
    let (mut editor, ctx, root) = editor();
    let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
    editor.attach(&scene);
    editor.symmetry = SymmetryMode::Vertical;
    editor.activate_terrain_mode(TerrainMode::RoadPolyline);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for at in [[44, 23], [53, 32], [53, 39]] {
        editor.pointer(&scene, Some(at), true, false, true, None);
    }
    let preview = editor.plateau_preview_plan(&scene, [53, 39]).unwrap();
    assert!(preview.interior.len() > 30);
    assert!(
        preview
            .interior
            .iter()
            .all(|&[x, y]| preview.interior.contains(&[y, x])),
        "mirroring only the endpoints can choose a different staircase"
    );
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Enter);
    let doc = editor.session.document.as_ref().unwrap();
    assert!(!editor.gesture_active(), "{}", editor.status);
    assert!(
        preview
            .edits
            .iter()
            .all(|(&at, &v)| doc.terrain(at) == Some(v))
    );
    assert!(doc.snapshot().bytes().unwrap() != before);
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
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn roads_crossing_the_axis_are_fitted_as_one_network_and_cut_in_one_step() {
    let (mut editor, _, root) = editor();
    let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
    editor.attach(&scene);
    editor.symmetry = SymmetryMode::Vertical;
    let draw = |editor: &mut Editor, mode, a, b| {
        editor.activate_terrain_mode(mode);
        editor.pointer(&scene, Some(a), true, true, false, None);
        editor.pointer(&scene, Some(b), false, true, false, None);
        let preview = editor.plateau_preview_plan(&scene, b).unwrap();
        editor.pointer(&scene, Some(b), false, false, true, None);
        let doc = editor.session.document.as_ref().unwrap();
        assert!(!preview.edits.is_empty());
        assert!(
            preview
                .edits
                .iter()
                .all(|(&at, &v)| doc.terrain(at) == Some(v))
        );
        preview
    };
    let cross = draw(&mut editor, TerrainMode::Road, [26, 39], [53, 39]);
    assert!(cross.cliffs.iter().any(|stamp| {
        scene.palette.templates[&(stamp.tile, 0)].width > 1
            && scene.palette.templates[&(stamp.tile, 0)].height > 1
            && stamp.origin[0].abs_diff(39) <= 2
            && stamp.origin[1].abs_diff(39) <= 2
    }));
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let cut = draw(&mut editor, TerrainMode::RoadCut, [45, 39], [49, 39]);
    assert!(cut.edits.contains_key(&[47, 39]) && cut.edits.contains_key(&[39, 47]));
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
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn road_line_respects_shift_and_commits_the_rendered_plan_in_one_edit() {
    let (mut editor, _, root) = editor();
    let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::Road);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let start = [26, 26];
    let end = [46, 42];
    editor.pointer(&scene, Some(start), true, true, false, None);
    editor.brush_modifiers(egui::Modifiers::SHIFT);
    editor.pointer(&scene, Some(end), false, true, false, None);
    let straight = editor.plateau_preview_plan(&scene, end).unwrap();
    assert!(straight.interior.contains(&[46, 26]));
    assert!(straight.interior.iter().all(|at| at[1] == 26));
    editor.brush_modifiers(egui::Modifiers::NONE);
    editor.pointer(&scene, Some(end), false, true, false, None);
    let diagonal = editor.plateau_preview_plan(&scene, end).unwrap();
    assert!(diagonal.interior.contains(&start) && diagonal.interior.contains(&end));
    assert_ne!(straight.edits, diagonal.edits);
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
    editor.pointer(&scene, Some(end), false, false, true, None);
    assert!(!editor.gesture_active(), "{}", editor.status);
    for (&at, &v) in &diagonal.edits {
        assert_eq!(
            editor.session.document.as_ref().unwrap().terrain(at),
            Some(v)
        );
    }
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
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn road_route_start_clicked_in_one_frame_does_not_confirm_a_hover_leg() {
    let (mut editor, ctx, root) = editor();
    let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::RoadPolyline);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let start = [25, 27];
    let hover = [39, 27];

    // A complete click can arrive between two canvas frames.
    editor.pointer(&scene, Some(start), true, false, true, None);
    editor.pointer(&scene, Some(hover), false, false, false, None);
    assert_eq!(
        editor.gesture.plateau.gesture.as_ref().unwrap().path,
        [start]
    );
    assert!(editor.plateau_preview_plan(&scene, hover).is_ok());
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Enter);
    assert!(editor.gesture_active());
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

    editor.pointer(&scene, Some(hover), true, false, true, None);
    assert_eq!(
        editor.gesture.plateau.gesture.as_ref().unwrap().path,
        [start, hover]
    );
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Enter);
    assert!(!editor.gesture_active(), "{}", editor.status);
    assert_ne!(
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

#[test]
fn road_route_hover_keeps_confirmed_diagonal_and_displays_it_behind_an_error() {
    let (mut editor, ctx, root) = editor();
    let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::RoadPolyline);
    let start = [38, 28];
    let first = [48, 38];
    let blocked = [48, 48];
    let doc = editor.session.document.as_mut().unwrap();
    doc.set(Target::Overlay(blocked), Some(Value::Overlay(0, 0)))
        .unwrap();
    doc.commit("block hover");
    let before = doc.snapshot().bytes().unwrap();

    editor.pointer(&scene, Some(start), true, true, false, None);
    let first_preview = editor.plateau_preview_plan(&scene, first).unwrap();
    editor.pointer(&scene, Some(first), false, false, true, None);
    let confirmed = editor.plateau_preview_plan(&scene, first).unwrap();
    assert!(Arc::ptr_eq(&first_preview, &confirmed));

    // The second endpoint crosses to the other side of the start. Planning
    // all vertices at once can flip the first staircase's traversal here.
    for end in [[48, 43], [28, 44], [48, 44]] {
        let preview = editor.plateau_preview_plan(&scene, end).unwrap();
        assert!(preview.interior.contains(&end));
        assert!(confirmed.interior.is_subset(&preview.interior));
        assert_eq!(
            confirmed
                .edits
                .iter()
                .filter(|(at, _)| at[1] <= 32)
                .collect::<Vec<_>>(),
            preview
                .edits
                .iter()
                .filter(|(at, _)| at[1] <= 32)
                .collect::<Vec<_>>()
        );
    }
    let result = editor.gesture.plateau.generate(
        editor.session.document.as_ref().unwrap(),
        &scene,
        blocked,
        CutOptions::default(),
    );
    assert!(result.is_err());
    assert!(Arc::ptr_eq(
        &confirmed,
        editor
            .gesture
            .plateau
            .cache
            .fallback(TerrainMode::RoadPolyline)
            .unwrap()
    ));

    let frame = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        let camera = crate::camera::MapCamera {
            center: object_markers::cell_center(first, 4),
            zoom: 0.5,
        };
        editor.terrain_preview(ui.painter(), &scene, ui.max_rect(), &camera, Some(blocked));
    });
    let mut confirmed_cells = 0;
    let mut invalid_segments = 0;
    for shape in &frame.shapes {
        match &shape.shape {
            egui::Shape::Path(path)
                if path.closed
                    && path.points.len() == 4
                    && path.fill == Color32::from_rgb(80, 220, 170).gamma_multiply(0.10) =>
            {
                confirmed_cells += 1;
            }
            egui::Shape::LineSegment { stroke, .. } if stroke.color == Color32::LIGHT_RED => {
                invalid_segments += 1;
            }
            _ => {}
        }
    }
    assert_eq!(confirmed_cells, confirmed.edits.len());
    assert!(
        invalid_segments > 0,
        "the blocked leg should have a red guide"
    );

    // A blocked click stays editable. Removing it restores the exact draft
    // before it, including the already resolved staircase.
    editor.pointer(&scene, Some(blocked), true, true, false, None);
    editor.pointer(&scene, Some(blocked), false, false, true, None);
    assert!(editor.plateau_preview_plan(&scene, blocked).is_err());
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Backspace);
    assert!(Arc::ptr_eq(
        &confirmed,
        &editor.plateau_preview_plan(&scene, first).unwrap()
    ));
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

#[test]
fn road_route_connects_dragged_and_clicked_legs_and_commits_confirmed_points() {
    let (mut editor, ctx, root) = editor();
    let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::RoadPolyline);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let start = [25, 27];
    let first = [37, 27];
    let second = [37, 39];
    let third = [49, 39];
    editor.pointer(&scene, Some(start), true, true, false, None);
    editor.pointer(&scene, Some(first), false, false, true, None);
    assert!(editor.gesture_active());
    assert_eq!(
        editor.gesture.plateau.gesture.as_ref().unwrap().path,
        [start, first]
    );

    editor.brush_modifiers(egui::Modifiers::SHIFT);
    editor.pointer(&scene, Some([40, 39]), true, true, false, None);
    editor.pointer(&scene, Some([40, 39]), false, false, true, None);
    editor.brush_modifiers(egui::Modifiers::NONE);
    assert_eq!(
        editor.gesture.plateau.gesture.as_ref().unwrap().path,
        [start, first, second]
    );

    editor.pointer(&scene, Some(third), true, true, false, None);
    editor.pointer(&scene, Some(third), false, false, true, None);
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Backspace);
    assert_eq!(
        editor.gesture.plateau.gesture.as_ref().unwrap().path,
        [start, first, second]
    );
    editor.pointer(&scene, Some(third), true, true, false, None);
    editor.pointer(&scene, Some(third), false, false, true, None);
    let confirmed = editor.plateau_preview_plan(&scene, third).unwrap();
    let hover = [49, 48];
    assert_ne!(
        editor.plateau_preview_plan(&scene, hover).unwrap().edits,
        confirmed.edits
    );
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
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Enter);
    assert!(!editor.gesture_active(), "{}", editor.status);
    for (&at, &v) in &confirmed.edits {
        assert_eq!(
            editor.session.document.as_ref().unwrap().terrain(at),
            Some(v)
        );
    }
    assert_eq!(
        terrain_tools::value(editor.session.document.as_ref().unwrap(), &scene, hover).tile,
        scene.catalog.raw_tiles[&(scene.palette.tile_ids.unwrap().clear as u16)]
    );
    let after = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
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

    editor.pointer(&scene, Some(third), true, true, false, None);
    editor.pointer(&scene, Some(hover), false, false, true, None);
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Escape);
    assert!(!editor.gesture_active());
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
