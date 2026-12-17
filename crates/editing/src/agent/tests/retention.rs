use super::*;

fn call(client: &str, id: &str) -> Call {
    Call {
        client: client.into(),
        tool: "objects_edit".into(),
        arguments: json!({"context_id":"c","request_id":id,"mode":"apply","operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[20,20]}]}),
    }
}

#[test]
fn recent_receipts_keep_more_than_96_requests_and_do_not_evict_another_client() {
    let mut agent = Agent::default();
    let quiet = call("quiet", "first");
    agent.record_result(&quiet, json!({"applied":true}));
    for i in 0..REQUESTS_PER_CLIENT + 10 {
        agent.record_result(&call("busy", &i.to_string()), json!({"applied":true}));
    }
    assert!(agent.retained(&quiet).unwrap()["applied"] == true);
    assert!(agent.retained(&call("busy", "100")).unwrap()["applied"] == true);
    assert_eq!(agent.receipts.len(), REQUESTS_PER_CLIENT + 1);
    assert!(agent.retained(&call("busy", "0")).is_none());
}

#[test]
fn durable_edit_survives_cache_eviction_and_restart_without_replaying_or_accepting_changes() {
    let (_fixture, scene) = scene();
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let storage = _root.join("edit-receipts");
    let mut agent = Agent::with_receipt_store(storage.clone());
    let c = context(&mut agent, &mut editor, &scene);
    let mut original = call("test", "durable");
    original.arguments["context_id"] = c["context_ref"].clone();
    let receipt = agent.handle(&original, &mut editor, &scene);
    assert_eq!(receipt["applied"], true, "{receipt}");
    assert_eq!(receipt["preview_status"], "not_requested");
    let image = &receipt["image_query"];
    ra2_map_mcp::tools::validate(image["tool"].as_str().unwrap(), &image["arguments"]).unwrap();
    agent
        .image(
            "test",
            &serde_json::from_value(image["arguments"].clone()).unwrap(),
            &editor,
            &scene,
        )
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    for i in 0..REQUESTS_PER_CLIENT {
        agent.record_result(
            &call("test", &format!("later-{i}")),
            json!({"applied":false}),
        );
    }
    assert!(!agent.receipts.iter().any(|r| r.id == "durable"));
    assert_eq!(agent.retained(&original), Some(receipt.clone()));
    let mut restarted = Agent::with_receipt_store(storage.clone());
    assert_eq!(restarted.handle(&original, &mut editor, &scene), receipt);
    assert_eq!(
        restarted.retained(&Call {
            client: "test".into(),
            tool: "job_get".into(),
            arguments: json!({"ref":"durable"})
        }),
        Some(receipt)
    );
    original.arguments["operations"][0]["cell"] = json!([21, 21]);
    assert_eq!(
        restarted.handle(&original, &mut editor, &scene)["error"]["code"],
        "request_id_conflict"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(&editor).unwrap().history_token(false), history);
}

#[test]
fn unavailable_durable_store_refuses_an_edit_before_history_changes() {
    let (_fixture, scene) = scene();
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let storage = _root.join("edit-receipts");
    std::fs::create_dir_all(&storage).unwrap();
    let blocked = storage.join("file");
    std::fs::write(&blocked, b"blocked").unwrap();
    let mut agent = Agent::with_receipt_store(blocked);
    let c = context(&mut agent, &mut editor, &scene);
    let mut request = call("test", "blocked");
    request.arguments["context_id"] = c["context_ref"].clone();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    assert_eq!(
        agent.handle(&request, &mut editor, &scene)["error"]["code"],
        "receipt_unavailable"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(&editor).unwrap().history_token(false), history);
}

#[test]
fn contexts_and_receipt_updates_obey_client_and_byte_limits() {
    let (_fixture, scene) = scene();
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let quiet = agent.freeze("quiet", &editor, &scene, BTreeSet::from([[20, 20]]));
    for i in 0..MAX_CONTEXTS + 10 {
        agent.freeze("busy", &editor, &scene, BTreeSet::from([[i as u16, 20]]));
    }
    assert!(agent.owns_context("quiet", quiet["context_ref"].as_str().unwrap()));
    assert_eq!(agent.contexts.len(), MAX_CONTEXTS + 1);
    for i in 0..3 {
        let id = i.to_string();
        agent.record_result(&call("busy", &id), json!({"status":"old"}));
        agent.update_result("busy", &id, json!({"data":"x".repeat(24*1024*1024)}));
    }
    assert!(agent.receipts.iter().map(|r| r.bytes).sum::<usize>() <= MAX_RECEIPT_BYTES);
    assert_eq!(agent.receipts.len(), 2);
}
