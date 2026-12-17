use super::*;
use crate::editing::object_commands;
use ra2_map_document::{startup_garrison, startup_owner};

fn configured_building(editor: &mut Editor, scene: &MapScene) -> u64 {
    let mut building = 0;
    editor
        .edit_document(scene, "configured building", |d| {
            building = d.add_record("Structures", [20, 20], "Neutral", "NABNKR")?;
            startup_garrison::set(d, building, Some(("E1", 5)))?;
            startup_owner::set(d, building, Some(0))?;
            Ok(())
        })
        .unwrap();
    building
}

fn private_waypoint(document: &MapDocument, building: u64) -> u64 {
    let key = document.record(building).unwrap().key.clone();
    let mapping = document.ini_text("EditorStartupGarrison", &key);
    let waypoint = mapping.split(',').nth(1).unwrap();
    document
        .record_iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == waypoint)
        .unwrap()
        .0
}

#[test]
fn mcp_move_preserves_garrison_owner_waypoint_and_exact_history_and_delete_cleans_up() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let building = configured_building(&mut editor, &scene);
    let document = doc(&editor).unwrap();
    let waypoint = private_waypoint(document, building);
    let mapping = document.ini_text(
        "EditorStartupGarrison",
        &document.record(building).unwrap().key,
    );
    let generated = mapping.split(',').next().unwrap().to_owned();
    let before = document.snapshot().bytes().unwrap();
    let mut expected = document.fork();
    expected
        .set(
            Target::Record(building),
            Some(Value::Record(
                expected.record(building).unwrap().moved([22, 20]).unwrap(),
            )),
        )
        .unwrap();
    let expected = expected.snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let request = json!({"context_id":c["context_ref"],"request_id":"move-garrison","mode":"apply",
        "protection_policy":"allow_mission","operations":[{"op":"move","objects":[building.to_string()],"delta":[2,0],"auto_walls":true}]});
    let moved = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        request.clone(),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    let record = doc(&editor).unwrap().record(building).unwrap();
    assert_eq!(
        startup_garrison::infantry(doc(&editor).unwrap(), record).as_deref(),
        Some("E1")
    );
    assert_eq!(startup_owner::get(doc(&editor).unwrap(), record), Some(0));
    assert_eq!(
        doc(&editor).unwrap().record(waypoint).unwrap().cell(),
        Some([22, 20])
    );
    assert_eq!(
        doc(&editor)
            .unwrap()
            .ini_text("EditorStartupGarrison", &record.key),
        mapping
    );
    let retried = invoke(&mut agent, &mut editor, &scene, "objects_edit", request);
    assert_eq!(retried["transaction_ref"], moved["transaction_ref"]);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    let undone = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":moved["context"]["context_ref"],"direction":"undo","expected_token":moved["transaction_ref"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let redone = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":undone["context_ref"],"direction":"redo","expected_token":undone["redo_token"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    let deleted = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":redone["context_ref"],"request_id":"delete-garrison","mode":"apply","protection_policy":"allow_mission",
        "operations":[{"op":"delete","objects":[building.to_string()],"reference_policy":"retain"}]}),
    );
    let document = doc(&editor).unwrap();
    assert!(document.record(building).is_none());
    assert!(document.record(waypoint).is_none());
    assert!(document.ini_entries("EditorStartupGarrison").is_empty());
    for kind in mission::Kind::ALL {
        assert!(
            !mission::ids(document, kind)
                .iter()
                .any(|id| id.starts_with(&generated))
        );
    }
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":deleted["context"]["context_ref"],"direction":"undo","expected_token":deleted["transaction_ref"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn failed_mcp_move_batch_retains_garrison_and_history() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let building = configured_building(&mut editor, &scene);
    editor
        .edit_document(&scene, "blocker", |d| {
            d.add_record("Units", [24, 20], "Neutral", "HTNK")?;
            Ok(())
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().undo_name().unwrap().to_owned();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let failed = agent.handle(&Call {client:"test".into(),tool:"objects_edit".into(),
        arguments:json!({"context_id":c["context_ref"],"request_id":"failed-garrison-move","mode":"apply","protection_policy":"allow_mission",
            "operations":[{"op":"move","objects":[building.to_string()],"delta":[1,0]},
                {"op":"move","objects":[building.to_string()],"delta":[3,0]}]})}, &mut editor, &scene);
    assert!(failed.get("error").is_some(), "{failed}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(&editor).unwrap().undo_name(), Some(history.as_str()));
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn canvas_drag_retains_garrison_and_private_waypoint_through_undo_redo() {
    let scene = crate::test_support::terrain_scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let building = configured_building(&mut editor, &scene);
    let waypoint = private_waypoint(doc(&editor).unwrap(), building);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    editor.pointer(&scene, Some([20, 20]), true, true, false, Some(building));
    editor.pointer(&scene, Some([22, 20]), false, false, true, None);
    let document = doc(&editor).unwrap();
    assert_eq!(document.record(building).unwrap().cell(), Some([22, 20]));
    assert_eq!(document.record(waypoint).unwrap().cell(), Some([22, 20]));
    assert_eq!(
        startup_garrison::infantry(document, document.record(building).unwrap()).as_deref(),
        Some("E1")
    );
    assert_eq!(
        startup_owner::get(document, document.record(building).unwrap()),
        Some(0)
    );
    let after = document.snapshot().bytes().unwrap();
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    editor.history(true, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), after);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn shared_moves_swap_terrain_preserve_derelict_bytes_and_reject_missing_ids() {
    let scene = crate::test_support::terrain_scene();
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut document = MapDocument::new(
        ra2_map_document::document::Baseline::parse(Arc::from(bytes), &map).unwrap(),
    );
    let a = document
        .add_record("Terrain", [20, 20], "Neutral", "TREE01")
        .unwrap();
    let b = document
        .add_record("Terrain", [21, 20], "Neutral", "TREE02")
        .unwrap();
    let building = document
        .add_record("Structures", [23, 20], "Neutral", "GAPILE")
        .unwrap();
    let mut record = document.record(building).unwrap().clone();
    record.derelict = true;
    document
        .set(Target::Record(building), Some(Value::Record(record)))
        .unwrap();
    let key = document.record(building).unwrap().key.clone();
    document
        .set_ini("VeraDerelicts", &key, Some(b"true".to_vec()))
        .unwrap();
    document.commit("fixture");
    let before = document.snapshot().bytes().unwrap();
    let proposed = [
        (a, document.record(a).unwrap().moved([21, 20]).unwrap()),
        (b, document.record(b).unwrap().moved([20, 20]).unwrap()),
        (
            building,
            document.record(building).unwrap().moved([24, 20]).unwrap(),
        ),
    ];
    object_commands::move_records(&mut document, &scene, &proposed, false, false).unwrap();
    assert_eq!(document.record(a).unwrap().cell(), Some([21, 20]));
    assert_eq!(document.record(b).unwrap().cell(), Some([20, 20]));
    assert_eq!(
        document.ini_value("VeraDerelicts", &key),
        Some(b"true".to_vec())
    );
    document.commit("swap");
    let after = document.snapshot().bytes().unwrap();
    assert!(document.undo());
    assert_eq!(document.snapshot().bytes().unwrap(), before);
    assert!(document.redo());
    assert_eq!(document.snapshot().bytes().unwrap(), after);
    let missing = u64::MAX;
    let invalid = [
        (a, document.record(a).unwrap().moved([22, 20]).unwrap()),
        (
            missing,
            document.record(building).unwrap().moved([25, 20]).unwrap(),
        ),
    ];
    assert!(object_commands::move_records(&mut document, &scene, &invalid, false, false).is_err());
    assert!(document.record(missing).is_none());
    assert_eq!(document.snapshot().bytes().unwrap(), after);
    assert_eq!(document.undo_name(), Some("swap"));
}
