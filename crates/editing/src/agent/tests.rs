use super::*;
use ra2_map_document::mission;

mod diagnostics;
mod inspect;
mod physical_ini;
mod query_pages;
mod retention;
mod terrain_discovery;

mod clipboard_paste;
mod object_move_metadata;
mod object_symmetry;
mod waypoint_materialization;

#[test]
fn client_history_labels_stay_literal_when_they_match_editor_text() {
    use crate::i18n::{self, Language};
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = context(&mut agent, &mut editor, &scene);
    let label = i18n::source!(common.settings);
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({
            "context_id":context["context_ref"], "request_id":"literal-label",
            "mode":"apply", "label":label, "operations":[{"op":"players","count":4}]
        }),
    );
    let _english = i18n::enter(Language::English);
    assert_ne!(i18n::text(label), label);
    let document = doc(&editor).unwrap();
    assert_eq!(document.undo_name(), Some(label));
    assert_eq!(document.history_display_name(false), Some(label));
    let token = document.history_token(false);
    editor.history(false, &scene);
    assert_eq!(editor.status, format!("Undone: {label}"));
    let document = doc(&editor).unwrap();
    assert_eq!(document.redo_name(), Some(label));
    assert_eq!(document.history_display_name(true), Some(label));
    assert_eq!(document.history_token(true), token);
    editor.history(true, &scene);
    assert_eq!(editor.status, format!("Redone: {label}"));
    editor
        .edit_document(&scene, DEFAULT_EDIT_NAME, |document| {
            document.waypoint(8, [20, 20])
        })
        .unwrap();
    let document = doc(&editor).unwrap();
    assert_eq!(document.history_display_name(false), Some("Agent map edit"));
    let _chinese = i18n::enter(Language::Chinese);
    assert_eq!(document.undo_name(), Some("Agent map edit"));
    assert_eq!(
        document.history_display_name(false),
        Some(i18n::source!(editing.agent_map_edit))
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn object_startup_owner_accepts_the_last_configured_player_start_and_undoes_graph() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Units".into())
        .or_default()
        .push("V1".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "120 starts", |d| {
            ra2_map_document::player_starts::set_count(d, ra2_map_document::new_map::MAX_PLAYERS)
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":c["context_ref"],"request_id":"owner119","mode":"apply","protection_policy":"allow_mission","operations":[{"op":"place","section":"Units","type_id":"V1","cell":[20,20],"properties":{"startup_owner":{"op":"set","slot":119}}}]}),
    );
    let id = applied["results"][0]["object_id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let document = doc(&editor).unwrap();
    assert_eq!(
        ra2_map_document::startup_owner::get(document, document.record(id).unwrap()),
        Some(119)
    );
    assert!(
        document
            .ini_entries("Actions")
            .iter()
            .any(|(_, _, value)| String::from_utf8_lossy(value).contains("4594"))
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn all_object_sections_scatter_exactly_preserve_content_retry_and_undo_once() {
    let (_fixture, mut scene) = scene();
    for (section, kind) in [
        ("Structures", "B1"),
        ("Units", "V1"),
        ("Infantry", "I1"),
        ("Aircraft", "A1"),
    ] {
        Arc::make_mut(&mut scene.catalog)
            .object_types
            .entry(section.into())
            .or_default()
            .push(kind.into());
    }
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "keep existing content", |d| {
            d.add_record("Terrain", [20, 20], "Neutral", "TREE01")?;
            d.set(Target::Overlay([21, 21]), Some(Value::Overlay(0, 0)))?;
            let key = mission::cell_key(d, [22, 22])?;
            d.set_ini("CellTags", &key, Some(b"TASKTAG".to_vec()))?;
            Ok(())
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let operations: Vec<_> = [("Structures", "B1"), ("Units", "V1"), ("Infantry", "I1"), ("Aircraft", "A1"), ("Terrain", "TREE01"), ("Smudge", "CRATER")].into_iter().map(|(section, kind)| {
        let mut op = json!({"op":"scatter","section":section,"types":[kind],"count":3,"seed":42,"spacing":2,"avoid":[[19,19]]});
        if !matches!(section, "Terrain"|"Smudge") {
            op["properties"] = json!({"health":128,"facing":64});
        }
        op
    }).collect();
    let request = json!({"context_id":c["context_ref"],"request_id":"scatter-all","mode":"preview","operations":operations});
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        request.clone(),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let retry = invoke(&mut agent, &mut editor, &scene, "objects_edit", request);
    assert_eq!(retry["plan_id"], preview["plan_id"]);
    assert_eq!(preview["results"].as_array().unwrap().len(), 6);
    for result in preview["results"].as_array().unwrap() {
        assert_eq!(result["placed"], 3);
        assert_eq!(result["object_ids"].as_array().unwrap().len(), 3);
        let cells: Vec<Cell> = serde_json::from_value::<Vec<Json>>(result["placements"].clone())
            .unwrap()
            .iter()
            .map(|v| serde_json::from_value(v["cell"].clone()).unwrap())
            .collect();
        for (i, at) in cells.iter().enumerate() {
            assert!(![[19, 19], [20, 20], [21, 21], [22, 22]].contains(at));
            for other in cells.iter().skip(i + 1) {
                assert!(other[0].abs_diff(at[0]).max(other[1].abs_diff(at[1])) >= 2);
            }
        }
    }
    let committed = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"scatter-apply"}),
    );
    for result in committed["results"].as_array().unwrap() {
        for id in result["object_ids"].as_array().unwrap() {
            let r = doc(&editor)
                .unwrap()
                .record(id.as_str().unwrap().parse().unwrap())
                .unwrap();
            if matches!(
                r.section.as_str(),
                "Structures" | "Units" | "Infantry" | "Aircraft"
            ) {
                assert_eq!(r.fields()[2], "128");
                assert_eq!(
                    r.fields()[if r.section == "Infantry" { 7 } else { 5 }],
                    "64"
                );
            }
        }
    }
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn object_scatter_refuses_insufficient_space_and_invalid_properties_without_partial_edits() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .entry("Infantry".into())
        .or_default()
        .push("E1".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    for (index,operation) in [
        json!({"op":"scatter","section":"Infantry","types":["E1"],"count":2,"seed":7}),
        json!({"op":"scatter","section":"Infantry","types":["E1"],"count":1,"seed":7,"properties":{"fields":[{"index":5,"value":"999"}]}}),
        json!({"op":"scatter","section":"Terrain","types":["TREE01"],"count":1,"seed":7,"properties":{"health":128}}),
    ].into_iter().enumerate() {
        let result = agent.handle(&Call{client:"test".into(),tool:"objects_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":format!("scatter-invalid-{index}"),"mode":"apply","operations":[{"op":"place","section":"Smudge","type_id":"CRATER","cell":[20,20]},operation]})},&mut editor,&scene);
        assert!(result.get("error").is_some(),"{result}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(),before);
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ui_art_reference_uses_published_choices_previews_atomically_and_undoes_once() {
    let (_fixture, mut scene) = scene();
    let mut resources = ra2_map_assets::mission_resources::MissionResources::default();
    resources.choices.insert(
        "UiArt".into(),
        vec![("actual.pcx".into(), "map overlay".into())],
    );
    scene.mission_resources = Arc::new(resources);
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "source", |document| {
            let original = ra2_map_ui::map_ui_layout::Draft::read(document);
            let mut draft = original.clone();
            draft.create_component("Picture", "Button", None)?;
            draft.patch_component("Picture", &[("Label".into(), Some("Picture".into()))])?;
            draft.create_component("Caption", "Text", None)?;
            draft.patch_component("Picture", &[("Custom".into(), Some("preserved".into()))])?;
            draft.apply(&original, document)
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let choices = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"map_ui_art"}}),
    );
    assert_eq!(
        choices["items"][0],
        json!({"name":"actual.pcx","source":"map overlay"})
    );
    for operation in [
        json!({"op":"art_reference","name":"Picture","resource":"missing.pcx"}),
        json!({"op":"art_reference","name":"Caption","resource":"actual.pcx"}),
    ] {
        let rejected=agent.handle(&Call{client:"test".into(),tool:"map_ui_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":identity("bad-art"),"mode":"apply","operations":[operation]})},&mut editor,&scene);
        assert!(rejected.get("error").is_some(), "{rejected}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
    let plan = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_ui_edit",
        json!({"context_id":c["context_ref"],"request_id":"art-preview","mode":"preview","operations":[{"op":"art_reference","name":"Picture","resource":"ACTUAL.PCX"}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"art-apply"}),
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("VeraUI.Picture", "Art"),
        "actual.pcx"
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("VeraUI.Picture", "Custom"),
        "preserved"
    );
    let c = context(&mut agent, &mut editor, &scene);
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_ui_edit",
        json!({"context_id":c["context_ref"],"request_id":"art-clear","mode":"apply","operations":[{"op":"art_reference","name":"Picture","resource":null}]}),
    );
    assert!(
        doc(&editor)
            .unwrap()
            .ini_value("VeraUI.Picture", "Art")
            .is_none()
    );
    editor.history(false, &scene);
    assert_eq!(
        doc(&editor).unwrap().ini_text("VeraUI.Picture", "Art"),
        "actual.pcx"
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn symmetry_region_preview_is_exact_guarded_atomic_and_undoes_once() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let document = editor.document_mut_for_test().unwrap();
    document
        .add_record("Terrain", [20, 18], "Neutral", "TREE01")
        .unwrap();
    document
        .add_record("Terrain", [20, 20], "Neutral", "TREE01")
        .unwrap();
    let mut value = document.terrain([20, 18]).unwrap();
    value.level = 3;
    document
        .set(Target::Terrain([20, 18]), Some(Value::Terrain(value)))
        .unwrap();
    document.commit("source");
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,18],[20,20]]}}),
    );
    let mapping = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"symmetry_mapping","axis":"vertical","offset":0,"cells":[[20,18],[20,20],[0,0]]}}),
    );
    assert_eq!(mapping["items"][0]["target"], json!([18, 20]));
    assert_eq!(mapping["items"][1]["on_axis"], true);
    assert_eq!(mapping["items"][2]["available"], false);
    let shifted = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"symmetry_mapping","axis":"horizontal","offset":-3,"cells":[[20,18]]}}),
    );
    assert_eq!(shifted["items"][0]["target"], json!([19, 17]));
    let both = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,18],[18,20]]}}),
    );
    let both_rejected=agent.handle(&Call{client:"test".into(),tool:"region_edit".into(),arguments:json!({"context_id":both["context_ref"],"request_id":"mirror-both-sides","mode":"apply","scope_policy":"expand","operations":[{"op":"mirror","axis":"vertical","offset":0,"layers":{"trees":true}}]})},&mut editor,&scene);
    assert!(
        both_rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("both sides")
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let args = json!({"context_id":c["context_ref"],"request_id":"mirror-strict","mode":"preview","operations":[{"op":"mirror","axis":"vertical","offset":0,"layers":{"trees":true,"terrain":true},"auto_lat":false}]});
    let mut call = Call {
        client: "test".into(),
        tool: "region_edit".into(),
        arguments: args,
    };
    let rejected = agent.handle(&call, &mut editor, &scene);
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scope_expansion_required"),
        "{rejected}"
    );
    call.arguments["request_id"] = json!("mirror-preview");
    call.arguments["scope_policy"] = json!("expand");
    let plan = agent.handle(&call, &mut editor, &scene);
    assert!(plan.get("error").is_none(), "{plan}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let exported = agent
        .export_candidate("test", plan["plan_id"].as_str().unwrap(), &editor, &scene)
        .unwrap();
    let published = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"mirror-publish"}),
    );
    assert_eq!(
        doc(&editor).unwrap().snapshot().bytes().unwrap(),
        exported.bytes
    );
    assert_eq!(trees(&editor).len(), 3);
    assert_eq!(doc(&editor).unwrap().terrain([18, 20]).unwrap().level, 3);
    assert!(trees(&editor).values().any(|r| r.cell() == Some([18, 20])));
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":published["context"]["context_ref"],"direction":"undo","expected_token":published["transaction_ref"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,18]]}}),
    );
    let bad=agent.handle(&Call{client:"test".into(),tool:"region_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":"mirror-bad-batch","mode":"apply","scope_policy":"expand","operations":[{"op":"mirror","axis":"vertical","offset":0,"layers":{"trees":true}},{"op":"mirror","axis":"vertical","offset":19,"layers":{"trees":true}}]})},&mut editor,&scene);
    assert!(bad.get("error").is_some(), "{bad}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn candidate_continuation_checks_only_new_writes_but_keeps_scope_and_mission_guards() {
    let (_fixture, scene) = scene();
    let (mut editor, _, _root) = crate::test_support::editor();
    editor.attach(&scene);
    let document = editor.document_mut_for_test().unwrap();
    document
        .set_ini("CellTags", "20020", Some(b"TASKTAG".to_vec()))
        .unwrap();
    document
        .set_ini("CellTags", "20023", Some(b"TASKTAG".to_vec()))
        .unwrap();
    document.commit("mission cells");
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let first_scope = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    let parent = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":first_scope["context_ref"],"request_id":"scope-parent","mode":"preview","protection_policy":"allow_mission","operations":[{"op":"overlay","type_id":"TIB01","frame":3}]}),
    );
    let second_scope = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[22,20]]}}),
    );
    let child = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":second_scope["context_ref"],"request_id":"scope-child","mode":"preview","parent":{"plan_id":parent["plan_id"],"generation":1},"operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[22,20],"alias":"safe"}]}),
    );
    let child_id = child["plan_id"].as_str().unwrap();
    let cells = child["context"]["scope"]["cells"].as_array().unwrap();
    assert!(cells.contains(&json!([20, 20])) && cells.contains(&json!([22, 20])));
    let arguments = json!({"context_id":second_scope["context_ref"],"request_id":"scope-escape","mode":"preview","parent":{"plan_id":child_id,"generation":1},"operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[23,20]}]});
    let mut call = Call {
        client: "test".into(),
        tool: "objects_edit".into(),
        arguments,
    };
    let rejected = agent.handle(&call, &mut editor, &scene);
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scope_expansion_required"),
        "{rejected}"
    );
    call.arguments["request_id"] = json!("scope-expand-protected");
    call.arguments["scope_policy"] = json!("expand");
    let protected = agent.handle(&call, &mut editor, &scene);
    assert!(
        protected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("mission_content_protected"),
        "{protected}"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    call.arguments["request_id"] = json!("scope-expand-allowed");
    call.arguments["protection_policy"] = json!("allow_mission");
    let expanded = agent.handle(&call, &mut editor, &scene);
    assert!(expanded.get("error").is_none(), "{expanded}");
    let exported = agent
        .export_candidate(
            "test",
            expanded["plan_id"].as_str().unwrap(),
            &editor,
            &scene,
        )
        .unwrap();
    let published = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":expanded["plan_id"],"generation":1,"request_id":"scope-publish"}),
    );
    assert_eq!(
        doc(&editor).unwrap().snapshot().bytes().unwrap(),
        exported.bytes
    );
    assert_eq!(
        doc(&editor).unwrap().overlay([20, 20]),
        (scene.catalog.ore.unwrap(), 3)
    );
    assert_eq!(trees(&editor).len(), 2);
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":published["context"]["context_ref"],"direction":"undo","expected_token":published["transaction_ref"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
}

#[test]
fn unified_job_release_works_without_a_map_invalidates_descendants_and_never_undoes_applied_work() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = context(&mut agent, &mut editor, &scene);
    let first = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":context["context_ref"],"request_id":"job-parent","mode":"preview","operations":[{"op":"author","author":"preview parent"}]}),
    );
    let child = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":context["context_ref"],"request_id":"job-child","mode":"preview","parent":{"plan_id":first["plan_id"],"generation":1},"operations":[{"op":"rename","title":"child"}]}),
    );
    assert!(
        agent
            .job_status("different-client", "job-parent", None, None)
            .is_none()
    );
    assert_eq!(
        agent
            .job_status("test", "job-parent", editor.document(), Some(&scene))
            .unwrap()["status"],
        "ready"
    );
    assert_eq!(
        agent.release_job("test", "job-parent", None, None).unwrap()["status"],
        "discarded"
    );
    assert_eq!(
        agent.plan_status(
            "test",
            child["plan_id"].as_str().unwrap(),
            editor.document(),
            Some(&scene)
        )["status"],
        "stale"
    );
    assert_eq!(
        agent
            .retained(&Call {
                client: "test".into(),
                tool: "job_get".into(),
                arguments: json!({"ref":"job-parent"})
            })
            .unwrap()["status"],
        "discarded"
    );
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":context["context_ref"],"request_id":"job-apply","mode":"apply","operations":[{"op":"author","author":"applied"}]}),
    );
    let original = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    assert_eq!(
        agent.release_job("test", "job-apply", None, None).unwrap()["status"],
        "applied"
    );
    assert_eq!(
        agent
            .job_status("test", applied["plan_id"].as_str().unwrap(), None, None)
            .unwrap()["status"],
        "applied"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), original);
    assert_eq!(doc(&editor).unwrap().history_token(false), history);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn inline_reference_and_trigger_color_share_candidate_commit_and_preserve_opaque_metadata() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut trigger = String::new();
    editor
        .edit_document(&scene, "source", |doc| {
            trigger = mission::authoring::create(doc, mission::authoring::Template::Empty)?;
            doc.set_ini(
                "Actions",
                &trigger,
                Some(mission::encode_list(&[mission::action(56, "0")]).into_bytes()),
            )?;
            doc.set_ini(
                "EditorTriggerInfo",
                &trigger,
                Some(b" Red ,\xfe,,".to_vec()),
            )
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let plan = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c["context_ref"],"request_id":"inline-color","mode":"preview","operations":[{"op":"inline_create","slot":{"source_kind":"trigger","source_id":trigger,"field":"Actions","row":0,"index":2},"definition":{"kind":"variable","name":"Inline variable","owner":"Neutral"}},{"op":"trigger_color","triggers":[trigger],"color":"Sky Blue"}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let markers = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"candidate":{"plan_id":plan["plan_id"],"generation":1},"query":{"kind":"trigger_markers","trigger":trigger}}),
    );
    assert_eq!(markers["items"][0]["color"], "Sky Blue");
    assert_eq!(markers["items"][0]["has_opaque_tail"], true);
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"inline-apply"}),
    );
    assert_eq!(applied["applied"], true);
    assert_eq!(
        doc(&editor)
            .unwrap()
            .ini_value("EditorTriggerInfo", &trigger),
        Some(b" Sky Blue ,\xfe,,".to_vec())
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("VariableNames", "0"),
        "Inline variable,0"
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn package_roundtrip_requires_explicit_external_mapping_and_commits_exact_candidate_once() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut trigger = String::new();
    editor
        .edit_document(&scene, "source", |doc| {
            trigger = mission::authoring::create(doc, mission::authoring::Template::Empty)?;
            doc.set_ini(
                "Triggers",
                &trigger,
                Some("Neutral,<none>,Portable,0,1,1,1,0".to_string().into_bytes()),
            )?;
            doc.set_ini("EditorTriggerInfo", &trigger, Some(vec![0xfe, 0x81]))
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let expected = mission::portable::Package::export(doc(&editor).unwrap(), &trigger)
        .unwrap()
        .to_bytes()
        .unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let exported = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"mission_package_export","trigger":trigger}}),
    );
    let encoded = exported["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["data_base64"].as_str().unwrap())
        .collect::<String>();
    assert_eq!(STANDARD.decode(&encoded).unwrap(), expected);
    let unresolved = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"mission_package_preview","package_base64":encoded,"remaps":[]}}),
    );
    assert_eq!(unresolved["items"][0]["ready"], false);
    let requirements = unresolved["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["kind"] == "requirement")
        .collect::<Vec<_>>();
    assert_eq!(requirements.len(), 1);
    assert_eq!(requirements[0]["source"]["reference"]["category"], "house");
    let remaps = json!([{"source":requirements[0]["source"],"target":"Neutral"}]);
    let blocked=agent.handle(&Call{client:"test".into(),tool:"mission_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":"package-unresolved","mode":"apply","operations":[{"op":"package_import","package_base64":encoded,"remaps":[]}]})},&mut editor,&scene);
    assert!(blocked.get("error").is_some(), "{blocked}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"mission_package_preview","package_base64":encoded,"remaps":remaps}}),
    );
    assert_eq!(preview["items"][0]["ready"], true);
    let plan = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c["context_ref"],"request_id":"package-preview","mode":"preview","operations":[{"op":"package_import","package_base64":encoded,"remaps":remaps}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert!(
        plan.to_string().len() < encoded.len() + 16384,
        "Package payload should not be echoed into receipts"
    );
    let imported = preview["items"][0]["root"].as_str().unwrap();
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"package-apply"}),
    );
    assert_eq!(applied["applied"], true);
    assert!(
        doc(&editor)
            .unwrap()
            .ini_text("Triggers", imported)
            .contains("Portable")
    );
    assert_eq!(
        doc(&editor)
            .unwrap()
            .ini_value("EditorTriggerInfo", &trigger),
        Some(vec![0xfe, 0x81])
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    editor.history(true, &scene);
    assert!(
        doc(&editor)
            .unwrap()
            .ini_text("Triggers", imported)
            .contains("Portable")
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn invalid_inline_and_marker_batches_never_publish_partial_changes() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    for operation in [
        json!({"op":"inline_create","slot":{"source_kind":"trigger","source_id":"MISSING","field":"Actions","row":0,"index":2},"definition":{"kind":"variable","name":"No leak","owner":"Neutral"}}),
        json!({"op":"trigger_color","triggers":["MISSING"],"color":"Red"}),
        json!({"op":"package_import","package_base64":"bm90IGEgcGFja2FnZQ==","remaps":[]}),
    ] {
        let result=agent.handle(&Call{client:"test".into(),tool:"mission_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":identity("invalid-reuse"),"mode":"apply","operations":[{"op":"trigger_template","template":"empty"},operation]})},&mut editor,&scene);
        assert!(result.get("error").is_some(), "{result}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn room_options_share_validators_remove_legacy_locks_and_compose_one_history_step() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "old lobby", |doc| {
            doc.set_ini("ForcedOptions", "cmbCredits", Some(b"5".to_vec()))?;
            doc.set_ini("Basic", "Credits", Some(b"5000".to_vec()))?;
            doc.set_ini("ForcedOptions", "chkCrates", Some(b"yes".to_vec()))?;
            doc.set_ini("ForcedSpawnIniOptions", "Extension", Some(vec![0xfe, 0x81]))
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let query = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"room_options"}}),
    );
    assert_eq!(
        query["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["key"] == "Credits")
            .unwrap()["forced"],
        5000
    );
    let bad=agent.handle(&Call {client:"test".into(),tool:"map_settings_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":"bad-room","mode":"apply","operations":[{"op":"author","author":"Should not commit"},{"op":"room_option","key":"ShortGame","target":"forced","value":2}]})},&mut editor,&scene);
    assert!(bad.get("error").is_some(), "{bad}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let result = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":c["context_ref"],"request_id":"room","mode":"apply","operations":[{"op":"room_option","key":"Credits","target":"forced","value":20000},{"op":"room_option","key":"Crates","target":"forced","value":null},{"op":"room_option","key":"GameSpeed","target":"default","value":3}]}),
    );
    let draft = ra2_map_document::room_options::Draft::read(doc(&editor).unwrap());
    assert_eq!(draft.forced["Credits"], Some(20000));
    assert_eq!(draft.forced["Crates"], None);
    assert_eq!(draft.defaults["GameSpeed"], Some(3));
    assert!(
        doc(&editor)
            .unwrap()
            .ini_value("ForcedOptions", "cmbCredits")
            .is_none()
    );
    assert_eq!(
        doc(&editor)
            .unwrap()
            .ini_value("ForcedSpawnIniOptions", "Extension"),
        Some(vec![0xfe, 0x81])
    );
    assert_eq!(result["applied"], true);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn included_objects_are_queryable_but_never_alias_writable_root_records() {
    let (fixture, _) = scene();
    std::fs::write(
        fixture.0.join("agent-included.ini"),
        b"[Units]\n77=Neutral,TANK,256,20,20,64,Guard,None,0,-1,0,-1,1,1\n",
    )
    .unwrap();
    let mut bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(b"\n[$Include]\n0=agent-included.ini\n");
    let mut install = fixture.install();
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "agent.map",
        "test".into(),
        bytes,
        Instant::now(),
    )
    .unwrap();
    assert_eq!(scene.included_record_entries().count(), 1);
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let queried = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"objects","section":"Units"}}),
    );
    let object = &queried["items"][0];
    let id = object["object_id"].as_str().unwrap();
    assert!(id.starts_with("included:"));
    assert_eq!(object["writable"], false);
    assert!(object["object_ref"].is_null());
    let fields = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"query":{"kind":"object_properties","object_id":id}}),
    );
    assert!(
        fields["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["writable"] == false && f["source"] == "resolved_include")
    );
    let page = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({
            "context_id": c["context_ref"], "offset": 3, "limit": 2,
            "query": {"kind": "object_properties", "object_id": id},
        }),
    );
    assert_eq!(
        page["items"],
        json!([fields["items"][3], fields["items"][4]])
    );
    assert_eq!(page["total"], fields["total"]);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let bad=agent.handle(&Call {client:"test".into(),tool:"objects_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":"modify-include","mode":"apply","operations":[{"op":"move","object_id":id,"at":[21,20]}]})},&mut editor,&scene);
    assert!(bad.get("error").is_some(), "{bad}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn tunnel_commands_enforce_scope_preserve_entry_direction_and_restore_paired_routes_once() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    let route = json!({"op":"tunnel","path":[[20,20],[24,20]],"exit_facing":6,"auto_art":false});
    let arguments = json!({"context_id":c["context_ref"],"request_id":"strict-tunnel","mode":"apply","operations":[route.clone()]});
    let bad = agent.handle(
        &Call {
            client: "test".into(),
            tool: "terrain_edit".into(),
            arguments,
        },
        &mut editor,
        &scene,
    );
    assert!(
        bad["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scope_expansion_required"),
        "{bad}"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":c["context_ref"],"request_id":"tunnel-preview","mode":"preview","scope_policy":"expand","operations":[route]}),
    );
    let key = preview["results"][0]["result"]["key"].as_str().unwrap();
    let current = &preview["context"]["context_ref"];
    let second = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":current,"request_id":"facing-preview","mode":"preview","parent":{"plan_id":preview["plan_id"],"generation":1},"operations":[{"op":"tunnel_facing","key":key,"exit_facing":4,"auto_art":false}]}),
    );
    let query = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":current,"candidate":{"plan_id":second["plan_id"],"generation":1},"query":{"kind":"tunnels"}}),
    );
    assert_eq!(query["total"], 1);
    assert_eq!(query["items"][0]["entry_direction"], 2);
    assert_eq!(query["items"][0]["exit_facing"], 4);
    assert_eq!(query["items"][0]["path"].as_array().unwrap().len(), 5);
    assert!(query["items"][0]["generated_reverse_key"].is_string());
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":second["plan_id"],"generation":1,"request_id":"apply-tunnel"}),
    );
    assert_eq!(doc(&editor).unwrap().ini_entries("Tubes").len(), 2);
    let exact = doc(&editor).unwrap().snapshot().bytes().unwrap();
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":applied["context"]["context_ref"],"request_id":"delete-tunnel","mode":"apply","operations":[{"op":"tunnel_delete","key":key}]}),
    );
    assert!(doc(&editor).unwrap().ini_entries("Tubes").is_empty());
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), exact);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn map_ui_tree_commands_compose_preserve_raw_fields_reject_nested_containers_and_undo_once() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "source", |d| {
            d.set_ini("VeraUI", "Parts", Some(b"Old".to_vec()))?;
            d.set_ini("VeraUI.Old", "Type", Some(b"Text".to_vec()))?;
            d.set_ini("VeraUI.Old", "Label", Some(b"Keep".to_vec()))?;
            d.set_ini("VeraUI.Old", "Custom", Some(vec![0x81, 0xfe]))
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_ui_edit",
        json!({"context_id":c["context_ref"],"request_id":"ui-tree","mode":"preview","operations":[{"op":"create","name":"Panel","kind":"Row","fields":[]},{"op":"rename","name":"Old","new_name":"Caption"},{"op":"move","name":"Caption","parent":"Panel"},{"op":"create","name":"Counter","kind":"Text","parent":"Panel","fields":[{"key":"Value","value":{"op":"set","value":"Credits"}}]},{"op":"clone","name":"Counter","new_name":"OtherCounter"},{"op":"move","name":"OtherCounter","parent":"Panel","before":"Caption"}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let tree = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"candidate":{"plan_id":preview["plan_id"],"generation":1},"query":{"kind":"map_ui_tree"}}),
    );
    assert_eq!(tree["total"], 4);
    assert_eq!(
        tree["items"][0]["children"],
        json!(["OtherCounter", "Caption", "Counter"])
    );
    for operation in [
        json!({"op":"move","name":"Panel","parent":"Panel"}),
        json!({"op":"create","name":"Nested","kind":"Column","parent":"Panel","fields":[]}),
        json!({"op":"delete","name":"Panel"}),
    ] {
        let bad=agent.handle(&Call{client:"test".into(),tool:"map_ui_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":identity("invalid-ui"),"mode":"apply","parent":{"plan_id":preview["plan_id"],"generation":1},"operations":[operation]})},&mut editor,&scene);
        assert!(bad.get("error").is_some(), "{bad}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"apply-ui"}),
    );
    assert_eq!(
        doc(&editor).unwrap().ini_value("VeraUI.Caption", "Custom"),
        Some(vec![0x81, 0xfe])
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("VeraUI.Panel", "Parts"),
        "OtherCounter,Caption,Counter"
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
#[test]
fn map_ui_geometry_candidates_measure_exact_boxes_reject_atomic_failures_and_undo_once() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_ui_edit",
        json!({"context_id":c["context_ref"],"request_id":"geometry-create","mode":"preview","operations":[
            {"op":"create","name":"Box","kind":"Bar","layout":{"hold":"BottomRight","x":25,"y":5,"width":100},"fields":[{"key":"Anchor","value":{"op":"set","value":"OpaqueModMetadata"}}]},
            {"op":"layout","name":"Box","layout":{"height":40}},
            {"op":"drag","name":"Box","dx":10,"dy":0,"grid":"px8"},
            {"op":"resize","name":"Box","screen":{"width":800,"height":600},"handle":"right","dx":12,"dy":0,"grid":"px8"},
            {"op":"reanchor","name":"Box","screen":{"width":800,"height":600},"anchor":"TopLeft"}
        ]}),
    );
    let exact = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"candidate":{"plan_id":preview["plan_id"],"generation":1},"query":{"kind":"map_ui_geometry","screen":{"width":800,"height":600}}}),
    );
    assert_eq!(exact["items"][0]["rect"], json!([684, 555, 116, 40]));
    assert_eq!(exact["items"][0]["available"], true);
    assert_eq!(exact["items"][0]["hold"], "TopLeft");
    assert!(
        preview["results"][0]["notes"][0]
            .as_str()
            .unwrap()
            .contains("opaque")
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    for operation in [
        json!({"op":"create","name":"Duplicate","kind":"Bar","layout":{"width":10},"fields":[{"key":"width","value":{"op":"set","value":"20"}}]}),
        json!({"op":"layout","name":"Box","layout":{}}),
        json!({"op":"create","name":"TypeOverride","kind":"Bar","fields":[{"key":"type","value":{"op":"set","value":"Row"}}]}),
    ] {
        let rejected=agent.handle(&Call {client:"test".into(),tool:"map_ui_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":identity("typed-layout-invalid"),"mode":"apply","parent":{"plan_id":preview["plan_id"],"generation":1},"operations":[operation]})},&mut editor,&scene);
        assert!(rejected.get("error").is_some(), "{rejected}");
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
    let bad=agent.handle(&Call{client:"test".into(),tool:"map_ui_edit".into(),arguments:json!({"context_id":c["context_ref"],"request_id":"bad-geometry","mode":"apply","parent":{"plan_id":preview["plan_id"],"generation":1},"operations":[{"op":"drag","name":"Box","dx":5,"dy":0},{"op":"align","names":["Box","box"],"screen":{"width":800,"height":600},"alignment":"left"}]})},&mut editor,&scene);
    assert!(bad.get("error").is_some(), "{bad}");
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"geometry-apply"}),
    );
    assert_eq!(doc(&editor).unwrap().ini_text("VeraUI.Box", "Width"), "116");
    assert_eq!(
        doc(&editor).unwrap().ini_text("VeraUI.Box", "Anchor"),
        "OpaqueModMetadata"
    );
    assert_eq!(doc(&editor).unwrap().ini_text("VeraUI.Box", "X"), "684");
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
use std::{sync::Arc, time::Instant};

#[test]
fn whole_map_context_is_complete_bounded_and_inspection_is_pageable_without_selection() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    );
    let document = doc(&editor).unwrap();
    let side = document.base.header.cell_grid().side();
    let expected = (0..side)
        .flat_map(|x| (0..side).map(move |y| [x, y]))
        .filter(|&at| document.contains_cell(at))
        .collect::<BTreeSet<_>>();
    let expected_bounds: Option<([u16; 2], [u16; 2])> =
        expected.iter().fold(None, |bounds, &[x, y]| {
            Some(match bounds {
                Some(([left, top], [right, bottom])) => {
                    ([left.min(x), top.min(y)], [right.max(x), bottom.max(y)])
                }
                None => ([x, y], [x, y]),
            })
        });
    assert_eq!(agent.contexts.back().unwrap().cells, expected);
    assert_eq!(
        c["map"]["geometry"]["size_width"],
        document.base.header.width
    );
    assert_eq!(
        c["map"]["geometry"]["size_height"],
        document.base.header.height
    );
    assert_eq!(c["map"]["geometry"]["cell_grid_side"], side);
    assert_eq!(
        c["map"]["geometry"]["logical_bounds"],
        json!(expected_bounds)
    );
    assert_eq!(c["map"]["geometry"]["playable_cell_count"], expected.len());
    assert_eq!(c["map"]["geometry"]["size_is_rectangle"], false);
    assert_eq!(c["scope"]["count"], expected.len());
    assert_eq!(c["scope"]["scope_retained"], true);
    assert!(c["scope"]["cells"].as_array().unwrap().len() <= 128);
    assert_eq!(
        c["scope"]["preview_count"],
        c["scope"]["cells"].as_array().unwrap().len()
    );
    assert_eq!(c["scope"]["truncated"], expected.len() > 128);
    let a = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":c["context_ref"]}),
    );
    assert_eq!(a["items"].as_array().unwrap().len(), 100);
    assert_eq!(a["next_offset"], 100);
    let b = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":c["context_ref"],"offset":100}),
    );
    assert_ne!(a["items"][0], b["items"][0]);
    let empty = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":c["context_ref"],"offset":10000000}),
    );
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["next_offset"], Json::Null);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn snow_information_fields_support_typed_edits_and_undo() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let bytes = ra2_map_document::new_map::NewMapOptions {
        theater: "SNOW".into(),
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let baseline = ra2_map_document::document::Baseline::parse(bytes.clone().into(), &map).unwrap();
    editor.replace_document_for_test(Some(MapDocument::new(baseline)));
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let values = [
        ("IceGrowthRate", "1.25"),
        ("IceSolidifyFrameTime", "500"),
        ("VeraThinIceFrames", "60"),
    ];
    let operations: Vec<_> = values.iter().map(|(key,value)| json!({
        "op":"information","section":"AudioVisual","key":key,"value":{"op":"set","value":value}
    })).collect();
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":c["context_ref"],"request_id":"snow","mode":"apply","operations":operations}),
    );
    let query = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":applied["context"]["context_ref"],"query":{"kind":"information_fields"},"limit":100}),
    );
    for (key, value) in values {
        assert!(
            query["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|field| field["section"] == "AudioVisual"
                    && field["key"] == key
                    && field["value"] == value
                    && field["snow_only"] == true),
            "{key}"
        );
        assert_eq!(doc(&editor).unwrap().ini_text("AudioVisual", key), value);
    }
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), bytes);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn typed_map_information_validates_deliberate_edits_and_undoes_player_starts() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":c["context_ref"],"request_id":"info","mode":"apply","operations":[
            {"op":"players","count":4},
            {"op":"information","section":"Basic","key":"Briefing","value":{"op":"set","value":"First line\nSecond line"}},
            {"op":"information","section":"MultiplayerDialogSettings","key":"Money","value":{"op":"set","value":"12345"}},
            {"op":"information","section":"General","key":"DropshipDelivery","value":{"op":"set","value":"Trigger"}},
            {"op":"information","section":"Basic","key":"AllowableUnits","value":{"op":"set","value":"E1, MTNK"}}
        ]}),
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("Basic", "Briefing"),
        "First line@Second line"
    );
    assert_eq!(doc(&editor).unwrap().ini_text("Basic", "MaxPlayers"), "4");
    let query = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":applied["context"]["context_ref"],"query":{"kind":"information_fields"},"limit":100}),
    );
    assert!(
        query["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["key"] == "Money" && f["value"] == "12345")
    );
    let items = query["items"].as_array().unwrap();
    let delivery = items
        .iter()
        .find(|f| f["key"] == "DropshipDelivery")
        .unwrap();
    assert_eq!(delivery["section"], "General");
    assert_eq!(delivery["value"], "Trigger");
    assert_eq!(
        delivery["constraint"]["options"],
        json!(["Default", "Trigger", "Paradrop", "Chrono"])
    );
    let units = items.iter().find(|f| f["key"] == "AllowableUnits").unwrap();
    assert_eq!(units["value"], "E1,MTNK");
    assert_eq!(units["constraint"]["items"], "type_id");
    let exact = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let bad=agent.handle(&Call{client:"test".into(),tool:"map_settings_edit".into(),arguments:json!({"context_id":applied["context"]["context_ref"],"request_id":"bad-info","mode":"apply","operations":[{"op":"author","author":"must rollback"},{"op":"information","section":"MultiplayerDialogSettings","key":"GameSpeed","value":{"op":"set","value":"7"}}]})},&mut editor,&scene);
    assert!(bad.get("error").is_some());
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), exact);
    let records = doc(&editor).unwrap().records();
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({
            "context_id":applied["context"]["context_ref"], "request_id":"reduce-fixed-starts",
            "mode":"apply", "operations":[{"op":"players","count":2}]
        }),
    );
    let reduced = doc(&editor).unwrap();
    assert_eq!(reduced.ini_text("Basic", "MaxPlayers"), "2");
    assert_eq!(reduced.records(), records);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), exact);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mission_instruction_reorder_updates_branches_and_preserves_opaque_bytes() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.mission_definitions)
        .object_types
        .insert("E1".into());
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "source", |d| {
            mission::create(d, mission::Kind::Script, "SCRIPT1", "Neutral", None)?;
            mission::write_fields(
                d,
                mission::Kind::Script,
                "SCRIPT1",
                &[
                    ("0".into(), b"5,1".to_vec()),
                    ("1".into(), b"6,1".to_vec()),
                    ("ModOpaque".into(), vec![0x81, 0xfe]),
                ],
            )
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let p = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c["context_ref"],"request_id":"rows","mode":"apply","operations":[{"op":"instruction_rows","kind":"script","id":"SCRIPT1","edit":{"op":"insert","index":0}},{"op":"instruction_set","kind":"script","id":"SCRIPT1","index":0,"instruction":{"kind":"script","opcode":5,"parameter":20}}]}),
    );
    assert_eq!(doc(&editor).unwrap().ini_text("SCRIPT1", "0"), "5,20");
    assert_eq!(doc(&editor).unwrap().ini_text("SCRIPT1", "2"), "6,2");
    assert_eq!(
        doc(&editor).unwrap().ini_value("SCRIPT1", "ModOpaque"),
        Some(vec![0x81, 0xfe])
    );
    let current = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let bad=agent.handle(&Call{client:"test".into(),tool:"mission_edit".into(),arguments:json!({"context_id":p["context"]["context_ref"],"request_id":"delete-target","mode":"apply","operations":[{"op":"instruction_rows","kind":"script","id":"SCRIPT1","edit":{"op":"delete","index":1}}]})},&mut editor,&scene);
    assert!(bad.get("error").is_some());
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), current);
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn spatial_aliases_compose_exact_candidates_and_discarded_ancestors_cannot_render() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let parent = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":c["context_ref"],"request_id":"alias-parent","mode":"preview","operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[20,20],"alias":"first"}]}),
    );
    let child = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":c["context_ref"],"request_id":"alias-child","mode":"preview","parent":{"plan_id":parent["plan_id"],"generation":1},"operations":[{"op":"copy","object_id":"@first","cell":[21,20],"alias":"second"},{"op":"move","objects":["@second"],"delta":[1,0]}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let objects = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"candidate":{"plan_id":child["plan_id"],"generation":1},"query":{"kind":"objects","section":"Terrain"}}),
    );
    assert_eq!(objects["total"], 2);
    assert!(
        objects["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["cell"] == json!([22, 20]))
    );
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_discard",
        json!({"plan_id":parent["plan_id"],"generation":1,"request_id":"discard-parent"}),
    );
    assert!(
        agent
            .picture(
                "test",
                c["context_ref"].as_str().unwrap(),
                child["plan_id"].as_str(),
                &editor,
                &scene
            )
            .is_err()
    );
    assert_eq!(
        agent.plan_status(
            "test",
            child["plan_id"].as_str().unwrap(),
            editor.document(),
            Some(&scene)
        )["status"],
        "stale"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn infantry_subcells_share_ui_properties_and_invalid_batches_leave_no_records() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog)
        .object_types
        .insert("Infantry".into(), vec!["E1".into()]);
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":c["context_ref"],"request_id":"infantry","mode":"apply","operations":[{"op":"place","section":"Infantry","type_id":"E1","cell":[20,20],"alias":"a","properties":{"health":128,"facing":64,"fields":[{"index":5,"value":"0"}]}},{"op":"place","section":"Infantry","type_id":"E1","cell":[20,20],"alias":"b","properties":{"fields":[{"index":5,"value":"1"}]}}]}),
    );
    let a = applied["results"][0]["object_id"].as_str().unwrap();
    let b = applied["results"][1]["object_id"].as_str().unwrap();
    let properties = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":applied["context"]["context_ref"],"query":{"kind":"object_properties","object_id":a}}),
    );
    assert!(
        properties["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["key"] == "health" && p["value"] == "128")
    );
    let saved = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let error=agent.handle(&Call{client:"test".into(),tool:"objects_edit".into(),arguments:json!({"context_id":applied["context"]["context_ref"],"request_id":"overlap-rejected","mode":"apply","operations":[{"op":"patch","object_id":a,"properties":{"health":32}},{"op":"place","section":"Infantry","type_id":"E1","cell":[20,20]}]})},&mut editor,&scene);
    assert!(error.get("error").is_some());
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), saved);
    let moved = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":applied["context"]["context_ref"],"request_id":"move-subcells","mode":"apply","operations":[{"op":"move","objects":[a,b],"delta":[1,1]}]}),
    );
    for id in [a, b] {
        assert_eq!(
            doc(&editor)
                .unwrap()
                .record(id.parse().unwrap())
                .unwrap()
                .cell(),
            Some([21, 21])
        );
    }
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":moved["context"]["context_ref"],"direction":"undo","expected_token":moved["transaction_ref"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), saved);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn spatial_scope_expansion_and_mission_protection_are_explicit_and_atomic() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let document = editor.document_mut_for_test().unwrap();
    document
        .set_ini("CellTags", "20020", Some(b"TASKTAG".to_vec()))
        .unwrap();
    document.commit("mission");
    let mut agent = Agent::default();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let args = json!({"context_id":c["context_ref"],"request_id":"protect","mode":"apply","operations":[{"op":"overlay","type_id":"TIB01","frame":3}]});
    let error = agent.handle(
        &Call {
            client: "test".into(),
            tool: "terrain_edit".into(),
            arguments: args.clone(),
        },
        &mut editor,
        &scene,
    );
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("mission_content_protected")
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let mut allowed = args;
    allowed["request_id"] = json!("allow-mission");
    allowed["protection_policy"] = json!("allow_mission");
    let done = invoke(&mut agent, &mut editor, &scene, "terrain_edit", allowed);
    assert_eq!(
        doc(&editor).unwrap().overlay([20, 20]),
        (scene.catalog.ore.unwrap(), 3)
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("CellTags", "20020"),
        "TASKTAG"
    );
    let c = done["context"]["context_ref"].clone();
    let snapshot = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let args = json!({"context_id":c,"request_id":"strict-footprint","mode":"preview","protection_policy":"allow_mission","operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[25,20]}]});
    let error = agent.handle(
        &Call {
            client: "test".into(),
            tool: "objects_edit".into(),
            arguments: args.clone(),
        },
        &mut editor,
        &scene,
    );
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scope_expansion_required")
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), snapshot);
    let mut expanded = args;
    expanded["request_id"] = json!("expanded-footprint");
    expanded["scope_policy"] = json!("expand");
    let plan = invoke(&mut agent, &mut editor, &scene, "objects_edit", expanded);
    assert!(
        plan["context"]["scope"]["cells"]
            .as_array()
            .unwrap()
            .contains(&json!([25, 20]))
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), snapshot);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn region_copy_uses_exact_shared_transfer_and_one_history_entry() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let document = editor.document_mut_for_test().unwrap();
    document
        .add_record("Terrain", [20, 20], "Neutral", "TREE01")
        .unwrap();
    document.commit("source");
    let mut agent = Agent::default();
    let c = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let args = json!({"context_id":c["context_ref"],"request_id":"region-strict","mode":"apply","operations":[{"op":"copy","anchor":[22,20],"layers":{"trees":true}}]});
    let error = agent.handle(
        &Call {
            client: "test".into(),
            tool: "region_edit".into(),
            arguments: args.clone(),
        },
        &mut editor,
        &scene,
    );
    assert!(error.get("error").is_some());
    let mut args = args;
    args["request_id"] = json!("region-expanded");
    args["scope_policy"] = json!("expand");
    args["mode"] = json!("preview");
    let plan = invoke(&mut agent, &mut editor, &scene, "region_edit", args);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"region-commit"}),
    );
    assert_eq!(trees(&editor).len(), 2);
    assert!(trees(&editor).values().any(|r| r.cell() == Some([22, 20])));
    invoke(
        &mut agent,
        &mut editor,
        &scene,
        "history_step",
        json!({"context_ref":applied["context"]["context_ref"],"direction":"undo","expected_token":applied["transaction_ref"]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cross_domain_candidate_chain_commits_exact_settings_and_mission_once_and_undoes_once() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let settings = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":c["context_ref"],"request_id":"settings-preview","mode":"preview","operations":[{"op":"rename","title":"Mission map"},{"op":"lighting","key":"Ambient","value":{"op":"set","value":"0.7"}},{"op":"crate","key":"CrateMinimum","value":{"op":"set","value":"3"}},{"op":"crate","key":"CrateMaximum","value":{"op":"set","value":"4"}}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let query = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c["context_ref"],"candidate":{"plan_id":settings["plan_id"],"generation":1},"query":{"kind":"map_settings"}}),
    );
    assert_eq!(query["items"][0]["title"], "Mission map");
    assert_eq!(query["items"][0]["lighting"]["Ambient"], "0.7");
    let mission = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c["context_ref"],"request_id":"mission-preview","mode":"preview","parent":{"plan_id":settings["plan_id"],"generation":1},"operations":[{"op":"create","kind":"trigger","id":"TRIGGER1","owner":"Neutral"},{"op":"row_parameter","trigger":"TRIGGER1","list":"events","row":0,"index":2,"value":"300"}]}),
    );
    let sibling = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":c["context_ref"],"request_id":"sibling-preview","mode":"preview","parent":{"plan_id":settings["plan_id"],"generation":1},"operations":[{"op":"author","author":"Uncommitted sibling"}]}),
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    let applied = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":mission["plan_id"],"generation":1,"request_id":"commit-chain"}),
    );
    assert_eq!(applied["applied"], true);
    assert_eq!(
        doc(&editor).unwrap().ini_text("Basic", "Name"),
        "Mission map"
    );
    assert_eq!(
        doc(&editor).unwrap().ini_text("Events", "TRIGGER1"),
        "1,13,0,300"
    );
    assert_eq!(doc(&editor).unwrap().ini_text("Basic", "Author"), "");
    let ancestor = agent.plan_status(
        "test",
        settings["plan_id"].as_str().unwrap(),
        editor.document(),
        Some(&scene),
    );
    assert_eq!(ancestor["status"], "included_in_commit");
    assert_eq!(ancestor["transaction_ref"], applied["transaction_ref"]);
    assert_eq!(
        agent.plan_status(
            "test",
            sibling["plan_id"].as_str().unwrap(),
            editor.document(),
            Some(&scene)
        )["status"],
        "stale"
    );
    let repeated = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":settings["plan_id"],"generation":1,"request_id":"commit-included"}),
    );
    assert_eq!(repeated["status"], "included_in_commit");
    assert_eq!(
        doc(&editor).unwrap().history_token(false),
        applied["transaction_ref"].as_str().map(str::to_owned)
    );
    editor.history(false, &scene);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn invalid_domain_batch_rejects_every_change_and_mission_queries_preserve_unknown_fields() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    for (tool, operations) in [
        (
            "map_settings_edit",
            json!([{"op":"rename","title":"Must not apply"},{"op":"lighting","key":"Ambient","value":{"op":"set","value":"NaN"}}]),
        ),
        (
            "mission_edit",
            json!([{"op":"create","kind":"trigger","id":"TRIGGER1","owner":"Neutral"},{"op":"row_parameter","trigger":"TRIGGER1","list":"events","row":0,"index":2,"value":"-1"}]),
        ),
        (
            "map_settings_edit",
            json!([{"op":"ini","section":"Events","key":"TRIGGER1","value":{"op":"set","value":"0"}}]),
        ),
    ] {
        let call = Call {
            client: "test".into(),
            tool: tool.into(),
            arguments: json!({"context_id":c["context_ref"],"request_id":identity("invalid-domain"),"mode":"apply","operations":operations}),
        };
        assert!(
            agent
                .handle(&call, &mut editor, &scene)
                .get("error")
                .is_some()
        );
        assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    }
    let result = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c["context_ref"],"request_id":"custom-field","mode":"apply","operations":[{"op":"create","kind":"house","id":"TestHouse","owner":"Neutral"},{"op":"patch","kind":"house","id":"TestHouse","fields":[{"key":"CustomExtension","value":{"op":"set","value":"opaque,extension"}}]}]}),
    );
    let c = &result["context"]["context_ref"];
    let fields = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c,"query":{"kind":"mission_fields","category":"house","id":"TestHouse"},"limit":100}),
    );
    assert!(
        fields["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|field| field["key"] == "CustomExtension" && field["value"] == "opaque,extension")
    );
    let paged = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":c,"query":{"kind":"mission_fields","category":"house","id":"TestHouse"},"limit":1}),
    );
    assert_eq!(paged["items"].as_array().unwrap().len(), 1);
    assert_eq!(paged["next_offset"], 1);
    let error=agent.handle(&Call {client:"test".into(),tool:"mission_edit".into(),arguments:json!({"context_id":c,"request_id":"missing-ref","mode":"apply","operations":[{"op":"delete","kind":"house","id":"TestHouse","reference_policy":"detach"}]})},&mut editor,&scene);
    assert_eq!(error["error"]["code"], "invalid_arguments");
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn mission_reference_graph_rename_rewrites_exact_edges_and_delete_requires_no_references() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let created = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c["context_ref"],"request_id":"graph-create","mode":"apply","operations":[{"op":"create","kind":"trigger","id":"TRIGGER1","owner":"Neutral"}]}),
    );
    let c = &created["context"]["context_ref"];
    let blocked=agent.handle(&Call {client:"test".into(),tool:"mission_edit".into(),arguments:json!({"context_id":c,"request_id":"graph-delete","mode":"apply","operations":[{"op":"delete","kind":"trigger","id":"TRIGGER1","reference_policy":"reject"}]})},&mut editor,&scene);
    assert!(blocked.get("error").is_some());
    assert!(
        !ra2_map_document::mission::ids(
            doc(&editor).unwrap(),
            ra2_map_document::mission::Kind::Trigger
        )
        .is_empty()
    );
    let renamed = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "mission_edit",
        json!({"context_id":c,"request_id":"graph-rename","mode":"apply","operations":[{"op":"rename","kind":"trigger","id":"TRIGGER1","new_id":"RENAMED1"}]}),
    );
    let refs = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_query",
        json!({"context_id":renamed["context"]["context_ref"],"query":{"kind":"mission_references","id":"RENAMED1"}}),
    );
    assert!(
        refs["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["to"]["id"] == "RENAMED1")
    );
    assert!(
        ra2_map_document::mission::ids(
            doc(&editor).unwrap(),
            ra2_map_document::mission::Kind::Trigger
        )
        .contains(&"RENAMED1".to_owned())
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

fn scene() -> (ra2_map_assets::test_support::Fixture, MapScene) {
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    std::fs::write(fixture.0.join("temperatmd.ini"),b"[General]\nClearTile=0\nSandTile=1\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=1\n[TileSet0001]\nSetName=Sand\nFileName=sand\nTilesInSet=1\n").unwrap();
    std::fs::copy(fixture.0.join("clear01.tem"), fixture.0.join("sand01.tem")).unwrap();
    std::fs::write(fixture.0.join("rulesmd.ini"),b"[TerrainTypes]\n0=TREE01\n[SmudgeTypes]\n0=CRATER\n[OverlayTypes]\n0=TIB01\n1=GEM01\n[TREE01]\nImage=GI\nIsFlammable=yes\nStrength=100\n[CRATER]\nImage=GI\n[TIB01]\nImage=GI\nTiberium=yes\n[GEM01]\nImage=GI\nTiberium=yes\n").unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "agent.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    scene.sprites = Arc::new(ra2_map_assets::sprites::SpritePalette::load(
        &install,
        &scene.catalog,
    ));
    let kind = vera20k_core::rules::terrain_object_type::TerrainObjectType::from_ini_section(
        "TREE01",
        scene.catalog.rules.section_or_empty("TREE01"),
    );
    let mut radar = ra2_map_assets::radar::Palette::default();
    radar.terrain.insert("TREE01".into(), kind);
    Arc::make_mut(&mut scene.catalog).radar = Arc::new(radar);
    assert!(
        has_sprite(&scene, "Terrain", "TREE01"),
        "{:?}",
        scene.sprites.entries.keys().collect::<Vec<_>>()
    );
    (fixture, scene)
}

fn invoke(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    tool: &str,
    args: Json,
) -> Json {
    let result = agent.handle(
        &Call {
            client: "test".into(),
            tool: tool.into(),
            arguments: args,
        },
        editor,
        scene,
    );
    assert!(result.get("error").is_none(), "{tool}: {result}");
    ra2_map_mcp::tools::validate_output(tool, &result).unwrap();
    result
}
fn context(agent: &mut Agent, editor: &mut Editor, scene: &MapScene) -> Json {
    invoke(
        agent,
        editor,
        scene,
        "editor_get_context",
        json!({"scope":{"rectangle":[[17,17],[25,25]]}}),
    )
}
fn trees(editor: &Editor) -> BTreeMap<u64, Record> {
    editor
        .document()
        .unwrap()
        .record_iter()
        .filter(|(_, r)| r.section == "Terrain")
        .map(|(id, r)| (id, r.clone()))
        .collect()
}

#[test]
fn task_cell_protection_tracks_unsaved_edits_history_and_legacy_coordinates() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    for format in [4, 3] {
        let at = [18, 18];
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let bytes = String::from_utf8(bytes)
            .unwrap()
            .replace("NewINIFormat=4", &format!("NewINIFormat={format}"))
            .into_bytes();
        let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
        let baseline = ra2_map_document::document::Baseline::parse(bytes.into(), &map).unwrap();
        editor.replace_document_for_test(Some(MapDocument::new(baseline)));
        let key = ra2_map_document::mission::cell_key(doc(&editor).unwrap(), at).unwrap();
        assert!(!occupied(doc(&editor).unwrap(), &scene).contains(&at));
        editor
            .edit_document(&scene, "bind unsaved cell", |document| {
                document.set_ini("CellTags", &key, Some(b"TAG".to_vec()))
            })
            .unwrap();
        assert!(occupied(doc(&editor).unwrap(), &scene).contains(&at));
        editor
            .edit_document(&scene, "remove binding", |document| {
                document.set_ini("CellTags", &key, None)
            })
            .unwrap();
        assert!(!occupied(doc(&editor).unwrap(), &scene).contains(&at));
        editor.history(false, &scene);
        assert!(occupied(doc(&editor).unwrap(), &scene).contains(&at));
        editor.history(true, &scene);
        assert!(!occupied(doc(&editor).unwrap(), &scene).contains(&at));
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
