use super::*;
use ra2_map_document::region::{Clipboard, RegionLayers};

fn imported(editor: &mut Editor, scene: &MapScene) -> std::sync::Arc<Clipboard> {
    editor
        .edit_document(scene, "source", |d| {
            d.add_record("Terrain", [20, 20], "Neutral", "TREE01")?;
            for at in [[20, 20], [21, 20]] {
                let value = d.terrain(at).unwrap();
                d.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(ra2_map_document::document::TerrainValue {
                        level: 6,
                        ..value
                    })),
                )?;
            }
            Ok(())
        })
        .unwrap();
    let clip = Clipboard::capture(
        doc(editor).unwrap(),
        &BTreeSet::from([[20, 20], [21, 20]]),
        RegionLayers {
            overlays: false,
            cell_tags: false,
            ..Default::default()
        },
    )
    .unwrap();
    let text = Editor::encode_region_clipboard(&clip).unwrap();
    let parsed = std::sync::Arc::new(editor.parse_region_clipboard(&text).unwrap());
    editor.publish_region_clipboard(Some(parsed.clone()));
    parsed
}

fn operation(editor: &Editor, anchor: Cell) -> Json {
    json!({"op":"paste","content_id":editor.region_clipboard_summary()["content_id"],
        "anchor":anchor,"auto_lat":false,"auto_walls":false})
}

#[test]
fn imported_clipboard_paste_freezes_exact_content_retries_and_undoes_once() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let clipboard = imported(&mut editor, &scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut expected = doc(&editor).unwrap().fork();
    crate::editing::region_edit::transfer::paste(
        &mut expected,
        &scene,
        &clipboard,
        [23, 23],
        false,
        &crate::editing::region_edit::transfer::Options {
            auto_lat: false,
            auto_walls: false,
            allow_overlap: false,
        },
    )
    .unwrap();
    let expected = expected.snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let request = json!({"context_id":c["context_ref"],"request_id":"clipboard-preview","mode":"preview",
        "operations":[operation(&editor,[23,23])]});
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "region_edit",
        request.clone(),
    );
    assert_eq!(preview["results"][0]["pasted_cells"], 2);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    editor.publish_region_clipboard(None);
    let retried = invoke(&mut agent, &mut editor, &scene, "region_edit", request);
    assert_eq!(retried["plan_id"], preview["plan_id"]);
    let apply = json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"clipboard-apply"});
    let applied = invoke(&mut agent, &mut editor, &scene, "edit_apply", apply.clone());
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    let retried = invoke(&mut agent, &mut editor, &scene, "edit_apply", apply);
    assert_eq!(retried["transaction_ref"], applied["transaction_ref"]);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    editor.history(true, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn clipboard_paste_checks_identity_scope_protection_and_atomic_batches() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    imported(&mut editor, &scene);
    editor
        .edit_document(&scene, "protected target", |d| {
            let key = mission::cell_key(d, [23, 23])?;
            d.set_ini("CellTags", &key, Some(b"KEEP".to_vec()))
        })
        .unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let narrow = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[23,23]]}}),
    );
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut stale = operation(&editor, [24, 24]);
    stale["content_id"] = json!("0".repeat(64));
    for (id, context_id, operations, policy) in [
        (
            "clipboard-stale",
            c["context_ref"].clone(),
            json!([operation(&editor, [24, 24]), stale]),
            "allow_mission",
        ),
        (
            "clipboard-narrow",
            narrow["context_ref"].clone(),
            json!([operation(&editor, [23, 23])]),
            "allow_mission",
        ),
        (
            "clipboard-protected",
            c["context_ref"].clone(),
            json!([operation(&editor, [23, 23])]),
            "preserve_mission",
        ),
        (
            "clipboard-invalid-batch",
            c["context_ref"].clone(),
            json!([operation(&editor, [24, 24]), operation(&editor, [0, 0])]),
            "allow_mission",
        ),
    ] {
        let response = agent.handle(&Call {client:"test".into(),tool:"region_edit".into(),arguments:json!({
            "context_id":context_id,"request_id":id,"mode":"apply","protection_policy":policy,"operations":operations
        })}, &mut editor, &scene);
        assert!(response.get("error").is_some(), "{id}: {response}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
    let request = json!({
        "context_id":narrow["context_ref"],"request_id":"clipboard-explicit-paste","mode":"apply",
        "scope_policy":"expand","protection_policy":"allow_mission","operations":[operation(&editor,[23,23])]
    });
    let applied = invoke(&mut agent, &mut editor, &scene, "region_edit", request);
    assert_eq!(applied["applied"], true);
    let d = doc(&editor).unwrap();
    assert_eq!(d.terrain([23, 23]).unwrap().level, 6);
    assert_eq!(
        d.ini_text("CellTags", &mission::cell_key(d, [23, 23]).unwrap()),
        "KEEP"
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
