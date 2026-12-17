use super::*;

fn vertical() -> serde_json::Value {
    json!({"mode":"vertical","horizontal_offset":0,"vertical_offset":0})
}

#[test]
fn explicit_object_place_move_delete_and_waypoint_are_paired_atomically() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Units".into())
        .or_default()
        .push("HTNK".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let placed = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({
            "context_id":c["context_ref"],"request_id":"sym-place","mode":"apply","protection_policy":"allow_mission",
            "operations":[{"op":"place","section":"Units","type_id":"HTNK","cell":[24,20],"alias":"left","mirror_alias":"right","symmetry":vertical()}]
        }),
    );
    let ids = placed["results"][0]["object_ids"].as_array().unwrap();
    assert_eq!(ids.len(), 2);
    let first: u64 = ids[0].as_str().unwrap().parse().unwrap();
    let second: u64 = ids[1].as_str().unwrap().parse().unwrap();
    let document = doc(&editor).unwrap();
    assert_eq!(document.record(first).unwrap().cell(), Some([24, 20]));
    assert_eq!(document.record(second).unwrap().cell(), Some([20, 24]));

    let moved = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({
            "context_id":placed["context"]["context_ref"],"request_id":"sym-move","mode":"apply","protection_policy":"allow_mission",
            "operations":[{"op":"move","objects":[first.to_string()],"delta":[1,0],"symmetry":vertical()}]
        }),
    );
    let document = doc(&editor).unwrap();
    assert_eq!(document.record(first).unwrap().cell(), Some([25, 20]));
    assert_eq!(document.record(second).unwrap().cell(), Some([20, 25]));

    let waypoint = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({
            "context_id":moved["context"]["context_ref"],"request_id":"sym-waypoint","mode":"apply","protection_policy":"allow_mission",
            "operations":[{"op":"waypoint","index":1000,"mirror_index":1001,"cell":[24,20],"symmetry":vertical()}]
        }),
    );
    let document = doc(&editor).unwrap();
    assert_eq!(
        document
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints" && r.key == "1000")
            .unwrap()
            .1
            .cell(),
        Some([24, 20])
    );
    assert_eq!(
        document
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints" && r.key == "1001")
            .unwrap()
            .1
            .cell(),
        Some([20, 24])
    );

    let deleted = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({
            "context_id":waypoint["context"]["context_ref"],"request_id":"sym-delete","mode":"apply","protection_policy":"allow_mission",
            "operations":[{"op":"delete","objects":[first.to_string()],"reference_policy":"retain","symmetry":vertical()}]
        }),
    );
    let document = doc(&editor).unwrap();
    assert!(document.record(first).is_none() && document.record(second).is_none());
    assert!(
        document
            .record_iter()
            .any(|(_, r)| r.section == "Waypoints" && r.key == "1000")
    );
    assert!(
        document
            .record_iter()
            .any(|(_, r)| r.section == "Waypoints" && r.key == "1001")
    );
    let undo = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":deleted["context"]["context_ref"],"direction":"undo","expected_token":deleted["transaction_ref"]}),
    );
    assert!(
        doc(&editor).unwrap().record(first).is_some()
            && doc(&editor).unwrap().record(second).is_some()
    );
    let _ = undo;
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn explicit_counterpart_mapping_resolves_stacked_object_ambiguity() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Infantry".into())
        .or_default()
        .push("E1".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let (source, partner) = {
        let mut pair = (0, 0);
        editor
            .edit_document(&scene, "stacked pair", |doc| {
                pair.0 = doc.add_record("Infantry", [24, 20], "Neutral", "E1")?;
                pair.1 = doc.add_record("Infantry", [20, 24], "Neutral", "E1")?;
                doc.add_record("Infantry", [20, 24], "Neutral", "E1")?;
                Ok(())
            })
            .unwrap();
        pair
    };
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let failed=agent.handle(&Call{client:"test".into(),tool:"objects_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":"ambiguous","mode":"preview","operations":[{"op":"move","objects":[source.to_string()],"delta":[1,0],"symmetry":vertical()}]})},&mut editor,&scene);
    assert!(failed.get("error").is_some(), "{failed}");
    let mapped = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":c["context_ref"],"request_id":"mapped","mode":"preview","operations":[{"op":"move","objects":[source.to_string()],"delta":[1,0],"symmetry":vertical(),"counterpart_mapping":[{"object_id":source.to_string(),"counterpart_id":partner.to_string()}]}]}),
    );
    assert!(mapped.get("error").is_none(), "{mapped}");
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn explicit_object_brush_mirrors_positions_and_heading() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Units".into())
        .or_default()
        .push("HTNK".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let result = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({
            "context_id":c["context_ref"],"request_id":"sym-brush","mode":"apply","protection_policy":"allow_mission",
            "operations":[{"op":"brush","section":"Units","type_id":"HTNK","path":[[24,20]],"properties":{"facing":0},"symmetry":vertical()}]
        }),
    );
    assert!(result.get("error").is_none(), "{result}");
    let records: Vec<_> = doc(&editor)
        .unwrap()
        .record_iter()
        .filter(|(_, record)| record.section == "Units" && record.type_id() == "HTNK")
        .map(|(_, record)| {
            (
                record.cell().unwrap(),
                record.fields()[5].parse::<u8>().unwrap(),
            )
        })
        .collect();
    assert_eq!(records, vec![([24, 20], 0), ([20, 24], 192)]);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
