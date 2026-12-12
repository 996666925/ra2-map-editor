use super::{Workbench, navigator_point, same_overview_inputs, suggested_map_file_name};
use crate::document::{Target, Value};
use eframe::egui;

#[test]
fn navigator_reuses_the_texture_across_unit_edits_and_scene_publication() {
    use ra2_map_assets::test_support::Fixture;
    use ra2_map_document::lighting::Profile;
    use ra2_map_scene::{map::load_scene_bytes, radar, work::update_records};
    use std::{sync::Arc, time::Instant};

    let fixture = Fixture::new();
    let mut install = fixture.install();
    let mut scene = load_scene_bytes(
        &mut install,
        "navigator.map",
        "fixture".into(),
        crate::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, ctx, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut workbench = Workbench::default();
    workbench.update_overview(&ctx, &scene, &editor).unwrap();
    let mut published = editor.document().unwrap().snapshot();
    let publish = |workbench: &mut Workbench,
                   editor: &mut crate::editing::Editor,
                   scene: &mut super::MapScene,
                   install: &mut crate::assets::Install,
                   published: &mut crate::document::Snapshot| {
        let next = editor.document().unwrap().snapshot();
        let updated = update_records(scene, published, &next, install, Profile::Normal, &|| false)
            .unwrap()
            .unwrap();
        assert!(!Arc::ptr_eq(&scene.visual, &updated.visual));
        editor.cache(&updated);
        workbench.overview_scene_changed(Some(scene), &updated);
        workbench.update_overview(&ctx, &updated, editor).unwrap();
        *scene = updated;
        *published = next;
    };
    let texture = workbench.overview.as_ref().unwrap().id();
    let before = radar::render(&scene, editor.document()).unwrap();
    let doc = editor.document_mut_for_test().unwrap();
    let id = doc
        .add_record("Units", [20, 20], "Neutral", "HTNK")
        .unwrap();
    editor.commit(&scene, "place unit");
    workbench.update_overview(&ctx, &scene, &editor).unwrap();
    assert_eq!(workbench.overview.as_ref().unwrap().id(), texture);
    publish(
        &mut workbench,
        &mut editor,
        &mut scene,
        &mut install,
        &mut published,
    );
    let doc = editor.document_mut_for_test().unwrap();
    let moved = doc.record(id).unwrap().moved([21, 20]).unwrap();
    doc.set(Target::Record(id), Some(Value::Record(moved)))
        .unwrap();
    editor.commit(&scene, "move unit");
    workbench.update_overview(&ctx, &scene, &editor).unwrap();
    assert_eq!(workbench.overview.as_ref().unwrap().id(), texture);
    publish(
        &mut workbench,
        &mut editor,
        &mut scene,
        &mut install,
        &mut published,
    );
    for redo in [false, true] {
        editor.history(redo, &scene);
        publish(
            &mut workbench,
            &mut editor,
            &mut scene,
            &mut install,
            &mut published,
        );
        assert_eq!(workbench.overview.as_ref().unwrap().id(), texture);
    }
    let after = radar::render(&scene, editor.document()).unwrap();
    assert_eq!(before.image, after.image);
    assert_eq!(before.bounds, after.bounds);

    let doc = editor.document_mut_for_test().unwrap();
    let (waypoint_id, mut waypoint) = doc
        .record_iter()
        .find(|(_, record)| record.section == "Waypoints" && record.key == "0")
        .map(|(id, record)| (id, record.clone()))
        .unwrap();
    let old_cell = waypoint.cell().unwrap();
    waypoint = waypoint.moved([old_cell[0] + 2, old_cell[1]]).unwrap();
    doc.set(Target::Record(waypoint_id), Some(Value::Record(waypoint)))
        .unwrap();
    editor.commit(&scene, "move start");
    workbench.update_overview(&ctx, &scene, &editor).unwrap();
    let waypoint_texture = workbench.overview.as_ref().unwrap().id();
    assert_ne!(waypoint_texture, texture);
    let after = radar::render(&scene, editor.document()).unwrap();
    assert_ne!(before.image, after.image);
    publish(
        &mut workbench,
        &mut editor,
        &mut scene,
        &mut install,
        &mut published,
    );
    assert_eq!(workbench.overview.as_ref().unwrap().id(), waypoint_texture);

    let doc = editor.document_mut_for_test().unwrap();
    doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(0, 1)))
        .unwrap();
    editor.commit(&scene, "overlay");
    workbench.update_overview(&ctx, &scene, &editor).unwrap();
    let overlay_texture = workbench.overview.as_ref().unwrap().id();
    assert_ne!(overlay_texture, waypoint_texture);
    publish(
        &mut workbench,
        &mut editor,
        &mut scene,
        &mut install,
        &mut published,
    );
    assert_ne!(workbench.overview.as_ref().unwrap().id(), overlay_texture);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn navigator_rebuilds_for_terrain_records_unknown_edits_and_document_replacement() {
    let scene = crate::test_support::terrain_scene();
    let base = scene.source.edit_base.as_ref().unwrap();
    let mut doc = crate::document::MapDocument::new(base.clone());
    let before = doc.snapshot();
    assert!(!same_overview_inputs(
        &before,
        &crate::document::MapDocument::new(base.clone()).snapshot()
    ));
    doc.add_record("Terrain", [20, 20], "Neutral", "TREE01")
        .unwrap();
    let with_tree = doc.snapshot();
    assert!(!same_overview_inputs(&before, &with_tree));
    assert!(!same_overview_inputs(&with_tree, &before));
    doc.set_ini("Events", "TRIGGER", Some(b"1,13,0,2".to_vec()))
        .unwrap();
    assert!(!same_overview_inputs(&with_tree, &doc.snapshot()));
}

#[test]
#[ignore = "requires RA2_MAP_UI_PROFILE_MAP and local game assets"]
fn real_map_navigator_edit_profile() {
    use std::{path::PathBuf, time::Instant};

    let map = std::env::var("RA2_MAP_UI_PROFILE_MAP").unwrap();
    let directory = PathBuf::from(std::env::var_os("RA2_MAP_UI_PROFILE_GAME").unwrap());
    let output = PathBuf::from(std::env::var_os("RA2_MAP_UI_PROFILE_OUTPUT").unwrap());
    let mut install = crate::assets::Install::open(&directory).unwrap();
    let scene = ra2_map_scene::map::load_scene(&mut install, &map).unwrap();
    let (mut editor, ctx, root) = crate::test_support::editor();
    editor.attach(&scene);
    let doc = editor.document_mut_for_test().unwrap();
    let (first, second) = scene
        .cells
        .iter()
        .filter(|cell| scene.is_playable(cell))
        .find_map(|cell| {
            let first = [cell.rx, cell.ry];
            let second = [cell.rx + 1, cell.ry];
            doc.terrain(first)?;
            doc.terrain(second)?;
            Some((first, second))
        })
        .expect("two adjacent terrain cells");
    let id = doc.add_record("Units", first, "Neutral", "HTNK").unwrap();
    let record = doc.record(id).unwrap().clone();
    editor.commit(&scene, "place unit");
    let mut workbench = Workbench::default();
    let started = Instant::now();
    workbench.update_overview(&ctx, &scene, &editor).unwrap();
    let initial_ms = started.elapsed().as_secs_f64() * 1000.;
    let mut edits_ms = Vec::new();
    let mut texture_rebuilds = 0;
    for index in 0..7 {
        let at = if index % 2 == 0 { second } else { first };
        editor
            .document_mut_for_test()
            .unwrap()
            .set(
                Target::Record(id),
                Some(Value::Record(record.moved(at).unwrap())),
            )
            .unwrap();
        editor.commit(&scene, "move unit");
        assert_eq!(
            editor.document().unwrap().record(id).unwrap().cell(),
            Some(at)
        );
        let previous = workbench.overview.as_ref().unwrap().id();
        let started = Instant::now();
        workbench.update_overview(&ctx, &scene, &editor).unwrap();
        edits_ms.push(started.elapsed().as_secs_f64() * 1000.);
        texture_rebuilds += usize::from(workbench.overview.as_ref().unwrap().id() != previous);
        ctx.tex_manager().write().take_delta().clear();
    }
    let mut sorted = edits_ms.clone();
    sorted.sort_unstable_by(f64::total_cmp);
    let report = serde_json::json!({
        "map": map,
        "initial_ms": initial_ms,
        "edit_median_ms": sorted[sorted.len() / 2],
        "edits_ms": edits_ms,
        "texture_rebuilds": texture_rebuilds,
    });
    std::fs::write(output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!("{report}");
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn navigator_positions_use_the_cropped_world_bounds_and_clamp_dragging() {
    let bounds = egui::Rect::from_min_max(egui::pos2(-530., 900.), egui::pos2(590., 1460.));
    let rect = egui::Rect::from_min_size(egui::pos2(40., 25.), egui::vec2(200., 100.));
    let t = egui::vec2(0.27, 0.38);
    assert!(
        navigator_point(bounds, rect, rect.min + rect.size() * t)
            .distance(bounds.min + bounds.size() * t)
            < 0.001
    );
    assert_eq!(
        navigator_point(bounds, rect, rect.max + egui::vec2(12., 8.)),
        bounds.max
    );
    assert_eq!(
        navigator_point(bounds, rect, rect.min - egui::vec2(12., 8.)),
        bounds.min
    );
}

#[test]
fn suggested_map_file_names_are_valid_windows_leaf_names() {
    assert_eq!(suggested_map_file_name("Demo Map"), "Demo Map.yrm");
    assert_eq!(suggested_map_file_name(" A:B/C. "), "A_B_C.yrm");
    assert_eq!(suggested_map_file_name("CON"), "_CON.yrm");
    assert_eq!(suggested_map_file_name("..."), "New Map.yrm");
}
