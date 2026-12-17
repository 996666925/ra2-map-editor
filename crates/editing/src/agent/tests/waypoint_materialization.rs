use super::*;
use ra2_map_document::document::Baseline;

fn waypoint_positions(document: &MapDocument) -> BTreeMap<u32, Cell> {
    document
        .record_iter()
        .filter_map(|(_, record)| {
            (record.section == "Waypoints")
                .then(|| (record.key.parse().unwrap(), record.cell().unwrap()))
        })
        .collect()
}

fn reopened(bytes: Vec<u8>) -> MapDocument {
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
}

#[test]
fn waypoint_candidates_preserve_player_and_large_indices_mixed_aliases_and_saved_history() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Units".into())
        .or_default()
        .push("V1".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let mut expected = waypoint_positions(doc(&editor).unwrap());
    let indices: Vec<_> = (0..120).chain(1000..1160).collect();
    let mut mixed_ids = None;
    for (batch, indices) in indices.chunks(60).enumerate() {
        let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
        let mut operations: Vec<_> = indices
            .iter()
            .map(|&index| {
                let at = [20 + (index % 3) as u16, 20 + ((index / 3) % 3) as u16];
                expected.insert(index, at);
                json!({"op":"waypoint","index":index,"cell":at})
            })
            .collect();
        if batch == 0 {
            operations.extend([
                json!({"op":"place","section":"Units","type_id":"V1","cell":[23,23],"alias":"leader","auto_walls":false}),
                json!({"op":"patch","object_id":"@leader","properties":{"health":123},"auto_walls":false}),
                json!({"op":"copy","object_id":"@leader","cell":[24,23],"alias":"follower","auto_walls":false}),
                json!({"op":"patch","object_id":"@follower","properties":{"facing":64},"auto_walls":false}),
            ]);
        }
        let c = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_get_context",
            json!({"scope":{"kind":"whole_map"}}),
        );
        let arguments = json!({"context_id":c["context_ref"],"request_id":format!("waypoint-preview-{batch}"),"mode":"preview","protection_policy":"allow_mission","operations":operations});
        let preview = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "objects_edit",
            arguments.clone(),
        );
        let retried = invoke(&mut agent, &mut editor, &scene, "objects_edit", arguments);
        assert_eq!(preview["plan_id"], retried["plan_id"]);
        assert_eq!(before, doc(&editor).unwrap().snapshot().bytes().unwrap());
        let exported = agent
            .export_candidate(
                "test",
                preview["plan_id"].as_str().unwrap(),
                &editor,
                &scene,
            )
            .unwrap();
        assert_eq!(
            waypoint_positions(&reopened(exported.bytes.clone())),
            expected
        );
        let apply = json!({"plan_id":preview["plan_id"],"generation":1,"request_id":format!("waypoint-apply-{batch}")});
        let applied = invoke(&mut agent, &mut editor, &scene, "edit_apply", apply.clone());
        assert_eq!(waypoint_positions(doc(&editor).unwrap()), expected);
        assert_eq!(
            doc(&editor).unwrap().snapshot().bytes().unwrap(),
            exported.bytes
        );
        let retried = invoke(&mut agent, &mut editor, &scene, "edit_apply", apply);
        assert_eq!(retried["transaction_ref"], applied["transaction_ref"]);
        assert_eq!(
            doc(&editor).unwrap().snapshot().bytes().unwrap(),
            exported.bytes
        );
        if batch == 0 {
            let results = applied["results"].as_array().unwrap();
            let leader: u64 = results[60]["object_id"].as_str().unwrap().parse().unwrap();
            let follower: u64 = results[62]["object_id"].as_str().unwrap().parse().unwrap();
            assert_eq!(results[61]["object_id"], leader.to_string());
            assert_eq!(results[63]["object_id"], follower.to_string());
            assert_ne!(leader, follower);
            let document = doc(&editor).unwrap();
            assert_eq!(document.record(leader).unwrap().cell(), Some([23, 23]));
            assert_eq!(document.record(follower).unwrap().cell(), Some([24, 23]));
            assert_eq!(document.record(leader).unwrap().fields()[2], "123");
            assert_eq!(document.record(follower).unwrap().fields()[2], "123");
            assert_eq!(document.record(follower).unwrap().fields()[5], "64");
            mixed_ids = Some((leader, follower));
        }
        let undone = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "history_step",
            json!({"context_ref":applied["context"]["context_ref"],"direction":"undo","expected_token":applied["transaction_ref"]}),
        );
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
        let _redone = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "history_step",
            json!({"context_ref":undone["context_ref"],"direction":"redo","expected_token":undone["redo_token"]}),
        );
        assert_eq!(
            doc(&editor).unwrap().snapshot().bytes().unwrap(),
            exported.bytes
        );
        assert_eq!(waypoint_positions(doc(&editor).unwrap()), expected);
    }
    let document = doc(&editor).unwrap();
    let (leader, follower) = mixed_ids.unwrap();
    assert_eq!(document.record(leader).unwrap().cell(), Some([23, 23]));
    assert_eq!(document.record(follower).unwrap().cell(), Some([24, 23]));
    let saved = document.snapshot().bytes().unwrap();
    let path = root.join("exact-waypoint-candidates.map");
    std::fs::write(&path, &saved).unwrap();
    let loaded = reopened(std::fs::read(&path).unwrap());
    assert_eq!(loaded.snapshot().bytes().unwrap(), saved);
    assert_eq!(waypoint_positions(&loaded), expected);
    assert_eq!(expected.len(), 280);
    assert!((120..1000).all(|index| !expected.contains_key(&index)));
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn waypoint_exact_insert_checks_numeric_conflicts_and_leaves_copy_allocation_intact() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut document = doc(&editor).unwrap().fork();
    document.waypoint(1000, [20, 20]).unwrap();
    let original = document
        .record_iter()
        .find(|(_, record)| record.section == "Waypoints" && record.key == "1000")
        .unwrap()
        .1
        .clone();
    let before = document.snapshot().bytes().unwrap();
    let mut duplicate = original.clone();
    duplicate.key = "01000".into();
    assert!(document.insert_waypoint_exact(duplicate).is_err());
    assert_eq!(document.snapshot().bytes().unwrap(), before);
    let mut invalid = original.clone();
    invalid.key = "18278".into();
    assert!(document.insert_waypoint_exact(invalid).is_err());
    let mut wrong_category = original.clone();
    wrong_category.section = "Units".into();
    assert!(document.insert_waypoint_exact(wrong_category).is_err());
    let mut explicit = original.clone();
    explicit.key = "1001".into();
    let exact_id = document.insert_waypoint_exact(explicit).unwrap();
    assert_eq!(document.record(exact_id).unwrap().key, "1001");
    let copy_id = document.insert_record(original.clone()).unwrap();
    assert_eq!(
        document.record(copy_id).unwrap().key,
        ra2_map_document::new_map::MAX_PLAYERS.to_string()
    );
    let group_id = document.insert_records(vec![original]).unwrap()[0];
    assert_eq!(document.record(group_id).unwrap().key, "1002");
    assert_ne!(exact_id, copy_id);
    assert_ne!(copy_id, group_id);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn waypoint_candidate_numeric_equivalent_key_conflicts_reject_without_partial_publication() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "legacy padded waypoint", |document| {
            let (id, mut record) = document
                .record_iter()
                .find(|(_, record)| record.section == "Waypoints" && record.key == "1")
                .map(|(id, record)| (id, record.clone()))
                .unwrap();
            record.key = "001".into();
            document.set(Target::Record(id), Some(Value::Record(record)))
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    let mut agent = Agent::default();
    for mode in ["preview", "apply"] {
        let c = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_get_context",
            json!({"scope":{"kind":"whole_map"}}),
        );
        let result = agent.handle(&Call { client: "test".into(), tool: "objects_edit".into(), arguments: json!({"context_id":c["context_ref"],"request_id":format!("numeric-conflict-{mode}"),"mode":mode,"protection_policy":"allow_mission","operations":[{"op":"waypoint","index":1000,"cell":[21,21]},{"op":"waypoint","index":1,"cell":[20,20]}]}) }, &mut editor, &scene);
        assert!(result.get("error").is_some(), "{result}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
        assert_eq!(doc(&editor).unwrap().history_token(false), history);
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn waypoint_region_copy_allocates_in_planner_and_commit_preserves_that_new_number() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "source waypoint", |document| {
            document.waypoint(1000, [20, 20])
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "region_edit",
        json!({"context_id":c["context_ref"],"request_id":"waypoint-copy-preview","mode":"preview","scope_policy":"expand","protection_policy":"allow_mission","operations":[{"op":"copy","anchor":[24,24],"layers":{"waypoints":true},"auto_lat":false,"auto_walls":false}]}),
    );
    let exported = agent
        .export_candidate(
            "test",
            preview["plan_id"].as_str().unwrap(),
            &editor,
            &scene,
        )
        .unwrap();
    let expected = waypoint_positions(&reopened(exported.bytes.clone()));
    assert_eq!(expected.get(&1000), Some(&[20, 20]));
    assert_eq!(expected.get(&1001), Some(&[24, 24]));
    let _applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"waypoint-copy-apply"}),
    );
    assert_eq!(
        doc(&editor).unwrap().snapshot().bytes().unwrap(),
        exported.bytes
    );
    assert_eq!(waypoint_positions(doc(&editor).unwrap()), expected);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    editor.history(true, &scene);
    assert_eq!(
        doc(&editor).unwrap().snapshot().bytes().unwrap(),
        exported.bytes
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
