use super::*;

fn loaded(bytes: Vec<u8>, ares: bool) -> MapDocument {
    let (source, _) = ra2_map_document::source::SourceMap::parse_with_ares(
        "physical.ini.map".into(),
        "test".into(),
        bytes,
        ares,
    )
    .unwrap();
    MapDocument::new(source.edit_base.unwrap())
}

fn install(editor: &mut Editor, scene: &MapScene, tail: &[u8], ares: bool) -> Vec<u8> {
    editor.attach(scene);
    let mut bytes = scene.source.bytes().to_vec();
    bytes.extend_from_slice(tail);
    editor.replace_document_for_test(Some(loaded(bytes.clone(), ares)));
    bytes
}

fn entries(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    context: &Json,
    section: &str,
    candidate: Option<&Json>,
) -> Vec<Json> {
    invoke(agent,editor,scene,"editor_query",json!({"context_id":context["context_ref"],"candidate":candidate.map(|plan|json!({"plan_id":plan["plan_id"],"generation":1})),"query":{"kind":"ini_entries","section":section},"limit":100}))["items"].as_array().unwrap().clone()
}

fn patch(entry: &Json, value: Json) -> Json {
    json!({"op":"ini_entry","target":entry["target"],"expected":entry["raw_bytes"],"value":value})
}

fn rejected(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    context: &Json,
    operations: Json,
) {
    let before = doc(editor).unwrap().snapshot().bytes().unwrap();
    let revision = doc(editor).unwrap().edit_revision();
    let token = doc(editor).unwrap().history_token(false);
    let result = agent.handle(&Call {client:"test".into(),tool:"map_settings_edit".into(),arguments:json!({"context_id":context["context_ref"],"request_id":identity("physical-ini-reject"),"mode":"apply","operations":operations})},editor,scene);
    assert!(result.get("error").is_some(), "{result}");
    assert_eq!(doc(editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(editor).unwrap().edit_revision(), revision);
    assert_eq!(doc(editor).unwrap().history_token(false), token);
}

fn replace_once(bytes: &mut Vec<u8>, from: &[u8], to: &[u8]) {
    let index = bytes
        .windows(from.len())
        .position(|window| window == from)
        .unwrap();
    bytes.splice(index..index + from.len(), to.iter().copied());
}

#[test]
fn physical_ini_duplicates_preserve_bytes_candidate_identity_retry_history_and_reload() {
    let (_fixture, scene) = scene();
    for ares in [false, true] {
        let (mut editor, _, root) = crate::test_support::editor();
        let before=install(&mut editor,&scene,b"\r\n[Custom]\r\n  X = first  ; first-comment\r\nX=second ; second-comment\r\nEmpty=   ; empty-comment\r\nOld=\xd6\xd0 ; old-encoding\r\n[Custom]\r\nX=third ; third-comment\r\n[Pending]\r\nSeed=keep\r\n[Untouched]\r\n Opaque = \xfe\x81  ; untouched\r\n",ares);
        let mut agent = Agent::default();
        let c = context(&mut agent, &mut editor, &scene);
        let rows = entries(&mut agent, &mut editor, &scene, &c, "Custom", None);
        assert_eq!(rows.len(), 5);
        for offset in [0, 1, 4] {
            let page = invoke(
                &mut agent,
                &mut editor,
                &scene,
                "editor_query",
                json!({
                    "context_id": c["context_ref"], "offset": offset, "limit": 1,
                    "query": {"kind": "ini_entries", "section": "Custom"},
                }),
            );
            assert_eq!(page["items"], json!([rows[offset]]));
            assert_eq!(page["total"], rows.len());
        }
        let xs: Vec<_> = rows.iter().filter(|row| row["key"] == "X").collect();
        assert_eq!(xs.len(), 3);
        assert_eq!(
            xs.iter()
                .map(|row| row["effective"].as_bool().unwrap())
                .collect::<Vec<_>>(),
            if ares {
                vec![false, false, true]
            } else {
                vec![true, false, false]
            }
        );
        assert!(
            xs.windows(2)
                .all(|pair| pair[0]["target"] != pair[1]["target"])
        );
        assert!(
            rows.iter()
                .all(|row| row["dialect"] == if ares { "ares" } else { "vanilla" })
        );
        assert!(
            rows.iter()
                .all(|row| row["effective_source"] == "document_logical_reader"
                    && row["native_effective_ambiguous"] == true)
        );
        // Legacy queries retain their existing dialect-dependent authoring view.
        let legacy = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_query",
            json!({"context_id":c["context_ref"],"query":{"kind":"ini_fields","section":"Custom"},"limit":100}),
        );
        assert_eq!(
            legacy["items"].as_array().unwrap().len(),
            if ares { 3 } else { 5 }
        );
        rejected(
            &mut agent,
            &mut editor,
            &scene,
            &c,
            json!([{"op":"ini","section":"Custom","key":"X","value":{"op":"set","value":"ambiguous"}}]),
        );
        let empty = rows.iter().find(|row| row["key"] == "Empty").unwrap();
        assert_eq!(empty["raw_bytes"], json!([]));
        let operations = json!([
            patch(xs[1],json!({"op":"set","bytes":[214,208]})),
            patch(xs[0],json!({"op":"delete"})),
            patch(empty,json!({"op":"set","bytes":[]})),
            {"op":"ini","section":"Pending","key":"New","value":{"op":"set","value":"new"},"expected":{"kind":"missing"}},
            {"op":"ini","section":"Pending","key":"Disposable","value":{"op":"set","value":"gone"},"expected":{"kind":"missing"}}
        ]);
        let args = json!({"context_id":c["context_ref"],"request_id":format!("physical-preview-{ares}"),"mode":"preview","operations":operations});
        let preview = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "map_settings_edit",
            args.clone(),
        );
        let retry = invoke(&mut agent, &mut editor, &scene, "map_settings_edit", args);
        assert_eq!(preview["plan_id"], retry["plan_id"]);
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
        assert_eq!(
            preview["results"][0]["effective_raw_bytes"],
            if ares {
                json!(b"third")
            } else {
                json!([214, 208])
            }
        );
        assert_eq!(
            preview["results"][0]["validation_scope"],
            "field_constraints_and_lighting_crates"
        );
        assert_eq!(
            preview["results"][0]["effective_source"],
            "document_logical_reader"
        );
        assert_eq!(preview["results"][0]["native_effective_ambiguous"], true);
        assert!(preview["results"][0]["diagnostics"]["issue_count"].is_number());
        let candidate = entries(
            &mut agent,
            &mut editor,
            &scene,
            &c,
            "Custom",
            Some(&preview),
        );
        assert!(!candidate.iter().any(|row| row["target"] == xs[0]["target"]));
        assert!(
            candidate.iter().any(
                |row| row["target"] == xs[1]["target"] && row["raw_bytes"] == json!([214, 208])
            )
        );
        let pending_rows = entries(
            &mut agent,
            &mut editor,
            &scene,
            &c,
            "Pending",
            Some(&preview),
        );
        let pending = pending_rows.iter().find(|row| row["key"] == "New").unwrap();
        let disposable = pending_rows
            .iter()
            .find(|row| row["key"] == "Disposable")
            .unwrap();
        assert_eq!(pending["target"]["entry"]["kind"], "pending");
        let child = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "map_settings_edit",
            json!({"context_id":c["context_ref"],"request_id":format!("physical-child-{ares}"),"mode":"preview","parent":{"plan_id":preview["plan_id"],"generation":1},"operations":[patch(pending,json!({"op":"set","bytes":[254,129]})),patch(disposable,json!({"op":"delete"}))]}),
        );
        let exported = agent
            .export_candidate("test", child["plan_id"].as_str().unwrap(), &editor, &scene)
            .unwrap();
        let mut expected = before.clone();
        replace_once(&mut expected, b"  X = first  ; first-comment\r\n", b"");
        replace_once(
            &mut expected,
            b"X=second ; second-comment",
            b"X=\xd6\xd0 ; second-comment",
        );
        replace_once(
            &mut expected,
            b"[Untouched]",
            b"New=\xfe\x81\r\n[Untouched]",
        );
        assert_eq!(exported.bytes, expected);
        let args = json!({"plan_id":child["plan_id"],"generation":1,"request_id":format!("physical-apply-{ares}")});
        let applied = invoke(&mut agent, &mut editor, &scene, "edit_apply", args.clone());
        let retried = invoke(&mut agent, &mut editor, &scene, "edit_apply", args);
        assert_eq!(applied["transaction_ref"], retried["transaction_ref"]);
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
        let after_rows = entries(
            &mut agent,
            &mut editor,
            &scene,
            &applied["context"],
            "Pending",
            None,
        );
        assert!(!after_rows.iter().any(|row| row["key"] == "Disposable"));
        assert!(
            after_rows
                .iter()
                .any(|row| row["target"] == pending["target"])
        );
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
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), expected);
        let path = root.join("physical-ini.map");
        std::fs::write(&path, &expected).unwrap();
        let reopened = loaded(std::fs::read(path).unwrap(), ares);
        assert_eq!(reopened.snapshot().bytes().unwrap(), expected);
        assert_eq!(reopened.ini_value("Custom", "Old"), Some(vec![214, 208]));
        assert_eq!(reopened.ini_value("Pending", "New"), Some(vec![254, 129]));
        assert_eq!(
            reopened.ini_value("Custom", "X"),
            Some(if ares {
                b"third".to_vec()
            } else {
                vec![214, 208]
            })
        );
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn physical_ini_expected_identity_value_and_protected_fields_reject_atomically() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    let original=install(&mut editor,&scene,b"\r\n[Custom]\r\nX=one\r\nEmpty=\r\n[Events]\r\nT=0\r\n[Houses]\r\n0=HOUSE\r\n[HOUSE]\r\nName=Test\r\n000=TANK,20,20\r\n[Tubes]\r\n0=20,20,0,22,20,0,0,-1\r\n[TunnelPortalBackup]\r\n0=opaque\r\n[TunnelPortalFacing]\r\n0=0\r\n[TunnelReverse]\r\n0=1\r\n[EditorStartupGarrison]\r\n0=opaque\r\n[YRMapEditorProductionBaseNodes]\r\nHOUSE=opaque\r\n[Lighting]\r\nAmbient=0.5\r\n[CrateRules]\r\nCrateMinimum=1\r\nCrateMaximum=2\r\n",false);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let rows = entries(&mut agent, &mut editor, &scene, &c, "Custom", None);
    let row = rows.iter().find(|row| row["key"] == "X").unwrap();
    let good = patch(row, json!({"op":"set","bytes":[116,119,111]}));
    let mut wrong = good.clone();
    wrong["expected"] = json!([]);
    let mut deleted = patch(row, json!({"op":"set","bytes":[]}));
    deleted["expected"] = json!([]);
    rejected(
        &mut agent,
        &mut editor,
        &scene,
        &c,
        json!([good.clone(), wrong]),
    );
    let mut wrong = good.clone();
    wrong["target"]["source_sha256"] = json!("00".repeat(32));
    rejected(
        &mut agent,
        &mut editor,
        &scene,
        &c,
        json!([good.clone(), wrong]),
    );
    let mut wrong = good.clone();
    wrong["target"]["key"] = json!("Empty");
    rejected(
        &mut agent,
        &mut editor,
        &scene,
        &c,
        json!([good.clone(), wrong]),
    );
    let mut wrong = good.clone();
    wrong["target"]["entry"]["line"] = json!(usize::MAX);
    rejected(&mut agent, &mut editor, &scene, &c, json!([wrong]));
    // Deleted rows are absent, never equivalent to a present empty value.
    rejected(
        &mut agent,
        &mut editor,
        &scene,
        &c,
        json!([patch(row, json!({"op":"delete"})), deleted]),
    );
    let empty = rows.iter().find(|row| row["key"] == "Empty").unwrap();
    rejected(
        &mut agent,
        &mut editor,
        &scene,
        &c,
        json!([{"op":"ini","section":"Custom","key":"Empty","value":{"op":"set","value":"x"},"expected":{"kind":"missing"}}]),
    );
    let mut wrong = patch(empty, json!({"op":"delete"}));
    wrong["expected"] = json!([0]);
    rejected(&mut agent, &mut editor, &scene, &c, json!([wrong]));
    for bytes in [
        vec![0],
        vec![b'\r'],
        vec![b'\n'],
        vec![b';'],
        vec![b'x'; 481],
    ] {
        rejected(
            &mut agent,
            &mut editor,
            &scene,
            &c,
            json!([good.clone(), patch(row, json!({"op":"set","bytes":bytes}))]),
        );
    }
    for section in [
        "Map",
        "IsoMapPack5",
        "Events",
        "Houses",
        "HOUSE",
        "Tubes",
        "TunnelPortalBackup",
        "TunnelPortalFacing",
        "TunnelReverse",
        "EditorStartupGarrison",
        "YRMapEditorProductionBaseNodes",
    ] {
        let protected = entries(&mut agent, &mut editor, &scene, &c, section, None);
        assert!(!protected.is_empty(), "{section}");
        for field in protected.iter().filter(|field| field["key"] != "VeraIce") {
            assert_eq!(field["writable"], false, "{field}");
            rejected(
                &mut agent,
                &mut editor,
                &scene,
                &c,
                json!([good.clone(), patch(field, json!({"op":"delete"}))]),
            );
            rejected(
                &mut agent,
                &mut editor,
                &scene,
                &c,
                json!([{"op":"ini","section":section,"key":field["key"],"value":{"op":"inherit"}}]),
            );
        }
    }
    for (section, key) in [("Lighting", "Ambient"), ("CrateRules", "CrateMinimum")] {
        let rows = entries(&mut agent, &mut editor, &scene, &c, section, None);
        let field = rows.iter().find(|row| row["key"] == key).unwrap();
        assert_eq!(field["writable"], true);
        rejected(
            &mut agent,
            &mut editor,
            &scene,
            &c,
            json!([
                good.clone(),
                patch(field, json!({"op":"set","bytes":b"NaN"}))
            ]),
        );
    }
    // Addition followed by a stale expected-missing must roll back the addition.
    let addition = json!({"op":"ini","section":"Custom","key":"New","value":{"op":"set","value":"new"},"expected":{"kind":"missing"}});
    rejected(
        &mut agent,
        &mut editor,
        &scene,
        &c,
        json!([addition.clone(), addition]),
    );
    let mut replacement = original;
    replacement.extend_from_slice(b"\r\n[OtherBaseline]\r\nX=changed\r\n");
    editor.replace_document_for_test(Some(loaded(replacement, false)));
    rejected(&mut agent, &mut editor, &scene, &c, json!([good.clone()]));
    let fresh = context(&mut agent, &mut editor, &scene);
    rejected(&mut agent, &mut editor, &scene, &fresh, json!([good]));
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn logical_ini_expected_uses_selected_physical_empty_and_shadow_values() {
    let (_fixture, scene) = scene();
    for ares in [false, true] {
        let (mut editor, _, root) = crate::test_support::editor();
        let before = install(
            &mut editor,
            &scene,
            b"\r\n[Custom]\r\nX=first\r\nX=last\r\nEmpty=\r\n",
            ares,
        );
        let mut agent = Agent::default();
        let c = context(&mut agent, &mut editor, &scene);
        let wrong = if ares {
            b"first".as_slice()
        } else {
            b"last".as_slice()
        };
        rejected(
            &mut agent,
            &mut editor,
            &scene,
            &c,
            json!([{"op":"ini","section":"Custom","key":"X","value":{"op":"inherit"},"expected":{"kind":"bytes","bytes":wrong}}]),
        );
        let selected = if ares {
            b"last".as_slice()
        } else {
            b"first".as_slice()
        };
        let arguments = json!({"context_id":c["context_ref"],"request_id":format!("logical-expected-{ares}"),"mode":"apply","operations":[{"op":"ini","section":"Custom","key":"X","value":{"op":"inherit"},"expected":{"kind":"bytes","bytes":selected}},{"op":"ini","section":"Custom","key":"Empty","value":{"op":"set","value":"filled"},"expected":{"kind":"bytes","bytes":[]}}]});
        let applied = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "map_settings_edit",
            arguments.clone(),
        );
        let retry = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "map_settings_edit",
            arguments,
        );
        assert_eq!(retry["transaction_ref"], applied["transaction_ref"]);
        assert!(
            doc(&editor)
                .unwrap()
                .physical_ini_entries("Custom")
                .iter()
                .all(|(_, key, _)| key != "X")
        );
        assert_eq!(doc(&editor).unwrap().ini_text("Custom", "Empty"), "filled");
        editor.history(false, &scene);
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}
