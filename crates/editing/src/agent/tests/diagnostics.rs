use super::*;

fn raw(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    tool: &str,
    arguments: Json,
) -> Json {
    agent.handle(
        &Call {
            client: "test".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}

#[test]
fn batch_type_error_identifies_the_operation_and_keeps_the_map_and_history_intact() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    let mut args = json!({"context_id":c["context_ref"],"request_id":"batch-type","mode":"apply","operations":[
        {"op":"place","section":"Terrain","type_id":"TREE01","cell":[20,20],"alias":"first"},
        {"op":"place","section":"Structures","type_id":"GAAIRP","cell":[22,22]}
    ]});
    let error = raw(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        args.clone(),
    );
    assert_eq!(error["error"]["operation_index"], 1);
    assert_eq!(error["error"]["path"], "/operations/1/type_id");
    assert_eq!(error["error"]["type_id"], "GAAIRP");
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("GAAIRP")
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(&editor).unwrap().history_token(false), history);
    assert_eq!(
        raw(
            &mut agent,
            &mut editor,
            &scene,
            "objects_edit",
            args.clone()
        ),
        error
    );
    args["operations"][1] =
        json!({"op":"place","section":"Terrain","type_id":"TREE01","cell":[22,22]});
    let conflict = raw(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        args.clone(),
    );
    assert_eq!(conflict["error"]["code"], "request_id_conflict");
    assert_eq!(
        conflict["error"]["original_receipt"]["error"]["operation_index"],
        1
    );
    args["request_id"] = json!("batch-corrected");
    invoke(&mut agent, &mut editor, &scene, "objects_edit", args);
    assert_eq!(trees(&editor).len(), 2);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn returned_contexts_write_directly_and_stale_scopes_can_be_refreshed_without_reselection() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    for _ in 0..MAX_CONTEXTS + 5 {
        assert_eq!(
            context(&mut agent, &mut editor, &scene)["context_ref"],
            c["context_ref"]
        );
    }
    let place = |context: &Json, request: &str, cell: Cell| json!({"context_id":context["context_ref"],"request_id":request,"mode":"apply","operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":cell}]});
    let first = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        place(&c, "first", [20, 20]),
    );
    let second = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        place(&first["context"], "second", [22, 22]),
    );
    assert!(agent.contexts.back().unwrap().candidate.is_none());
    editor
        .edit_document(&scene, "manual author", |d| {
            d.set_ini("Basic", "Author", Some(b"manual".to_vec()))
        })
        .unwrap();
    editor
        .set_view_selection(BTreeSet::from([[28, 28]]), None)
        .unwrap();
    let stale = raw(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        place(&second["context"], "stale", [24, 24]),
    );
    assert!(stale.get("error").is_some());
    let recovery = &stale["error"]["recovery"];
    assert_eq!(recovery["same_scope"], true);
    let fresh = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        recovery["arguments"].clone(),
    );
    assert_eq!(fresh["scope"], c["scope"]);
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        place(&fresh, "after-refresh", [24, 24]),
    );
    assert_eq!(doc(&editor).unwrap().ini_text("Basic", "Author"), "manual");
    assert_eq!(trees(&editor).len(), 3);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
