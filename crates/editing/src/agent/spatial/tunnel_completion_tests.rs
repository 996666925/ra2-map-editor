use super::*;
use crate::{agent::Agent, editing::Editor};
use ra2_map_mcp::{
    Call,
    contracts::{TunnelArt, TunnelConfiguration, TunnelDraftOperation as Op},
};

fn setup() -> (Editor, MapScene, std::path::PathBuf) {
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    draft_edit(
        &mut editor,
        &scene,
        Op::Configuration {
            configuration: TunnelConfiguration {
                auto_art: false,
                art: TunnelArt::Auto,
            },
        },
    );
    draft_edit(&mut editor, &scene, Op::New);
    draft_edit(
        &mut editor,
        &scene,
        Op::Path {
            points: vec![[20, 20], [22, 20]],
            exit_facing: 2,
        },
    );
    (editor, scene, root)
}

fn draft_edit(editor: &mut Editor, scene: &MapScene, operation: Op) {
    let mut draft = editor.tunnel_draft();
    draft
        .plan_operation(editor.document().unwrap(), scene, &operation)
        .unwrap();
    editor.publish_tunnel_draft(draft);
}

fn draft(editor: &Editor, scene: &MapScene) -> Json {
    editor
        .tunnel_draft()
        .state(editor.document().unwrap(), scene)
}

fn bytes(editor: &Editor) -> Vec<u8> {
    editor.document().unwrap().snapshot().bytes().unwrap()
}

fn call(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    tool: &str,
    arguments: Json,
) -> Json {
    agent.handle(
        &Call {
            client: "tunnel-completion".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}

fn ok(result: Json) -> Json {
    assert!(result.get("error").is_none(), "{result}");
    result
}

fn context(agent: &mut Agent, editor: &mut Editor, scene: &MapScene) -> Json {
    ok(call(
        agent,
        editor,
        scene,
        "editor_get_context",
        json!({"scope":{"rectangle":[[18,18],[24,24]]}}),
    ))
}

fn operation(editor: &Editor, scene: &MapScene) -> Json {
    let state = draft(editor, scene);
    json!({"op":"tunnel","source_draft_id":state["draft"]["id"],"path":state["draft"]["path"],
        "replace_key":state["draft"]["replace_key"],"exit_facing":state["draft"]["exit_facing"],"auto_art":false})
}

fn preview(agent: &mut Agent, editor: &mut Editor, scene: &MapScene) -> Json {
    let context = context(agent, editor, scene);
    let operation = operation(editor, scene);
    ok(call(
        agent,
        editor,
        scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"prepare","mode":"preview","operations":[operation]}),
    ))
}

fn apply(agent: &mut Agent, editor: &mut Editor, scene: &MapScene, plan: &Json) -> Json {
    call(
        agent,
        editor,
        scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"publish"}),
    )
}

#[test]
fn exact_tunnel_handoff_completes_only_after_apply_and_retry_never_cancels_new_draft() {
    let (mut editor, scene, root) = setup();
    let initial = draft(&editor, &scene);
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let plan = preview(&mut agent, &mut editor, &scene);
    assert_eq!(bytes(&editor), before);
    assert_eq!(draft(&editor, &scene), initial);
    let applied = ok(apply(&mut agent, &mut editor, &scene, &plan));
    assert_eq!(applied["tunnel_draft_completion"][0]["completed"], true);
    assert!(draft(&editor, &scene)["draft"].is_null());
    assert_eq!(
        draft(&editor, &scene)["selected_key"],
        applied["results"][0]["result"]["key"]
    );
    let after = bytes(&editor);
    let token = editor.document().unwrap().history_token(false);
    draft_edit(&mut editor, &scene, Op::New);
    draft_edit(
        &mut editor,
        &scene,
        Op::Path {
            points: vec![[20, 21], [22, 21]],
            exit_facing: 3,
        },
    );
    let newer = draft(&editor, &scene);
    assert_eq!(ok(apply(&mut agent, &mut editor, &scene, &plan)), applied);
    assert_eq!(draft(&editor, &scene), newer);
    assert_eq!(bytes(&editor), after);
    assert_eq!(editor.document().unwrap().history_token(false), token);
    // Explicit map history uses the shared GUI lifecycle, which cancels drafts.
    // That user action is separate from the retry above, which must preserve them.
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);
    assert!(
        draft(&editor, &scene)["draft"].is_null(),
        "explicit undo cancels the current interaction draft"
    );
    editor.history(true, &scene);
    assert_eq!(bytes(&editor), after);
    assert!(
        draft(&editor, &scene)["draft"].is_null(),
        "redo must not recreate the completed or later cancelled draft"
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cross_domain_descendant_inherits_completion_and_publishes_one_history_step() {
    let (mut editor, scene, root) = setup();
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let parent = preview(&mut agent, &mut editor, &scene);
    let context = context(&mut agent, &mut editor, &scene);
    let child = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":context["context_ref"],"request_id":"child","mode":"preview",
        "parent":{"plan_id":parent["plan_id"],"generation":1},"operations":[{"op":"author","author":"Descendant"}]}),
    ));
    assert!(draft(&editor, &scene)["draft"].is_object());
    let applied = ok(apply(&mut agent, &mut editor, &scene, &child));
    assert_eq!(applied["tunnel_draft_completion"][0]["completed"], true);
    assert_eq!(
        editor.document().unwrap().ini_text("Basic", "Author"),
        "Descendant"
    );
    assert!(draft(&editor, &scene)["draft"].is_null());
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn modified_restored_and_same_content_new_drafts_are_preserved_without_blocking_candidate() {
    for change in ["path", "configuration", "new_identity"] {
        let (mut editor, scene, root) = setup();
        let initial = draft(&editor, &scene);
        let before = bytes(&editor);
        let mut agent = Agent::default();
        let plan = preview(&mut agent, &mut editor, &scene);
        match change {
            "path" => {
                draft_edit(
                    &mut editor,
                    &scene,
                    Op::Path {
                        points: vec![[20, 20], [22, 21]],
                        exit_facing: 4,
                    },
                );
                draft_edit(
                    &mut editor,
                    &scene,
                    Op::Path {
                        points: vec![[20, 20], [22, 20]],
                        exit_facing: 2,
                    },
                );
            }
            "configuration" => {
                draft_edit(
                    &mut editor,
                    &scene,
                    Op::Configuration {
                        configuration: TunnelConfiguration {
                            auto_art: true,
                            art: TunnelArt::Auto,
                        },
                    },
                );
                draft_edit(
                    &mut editor,
                    &scene,
                    Op::Configuration {
                        configuration: TunnelConfiguration {
                            auto_art: false,
                            art: TunnelArt::Auto,
                        },
                    },
                );
            }
            _ => {
                editor.cancel_operation(&scene);
                draft_edit(&mut editor, &scene, Op::New);
                draft_edit(
                    &mut editor,
                    &scene,
                    Op::Path {
                        points: vec![[20, 20], [22, 20]],
                        exit_facing: 2,
                    },
                );
            }
        }
        let changed = draft(&editor, &scene);
        assert_eq!(changed["draft"]["path"], initial["draft"]["path"]);
        assert_ne!(changed["draft"]["change_id"], initial["draft"]["change_id"]);
        let applied = ok(apply(&mut agent, &mut editor, &scene, &plan));
        assert_eq!(
            applied["tunnel_draft_completion"][0]["completed"], false,
            "{change}"
        );
        assert_ne!(bytes(&editor), before);
        assert_eq!(draft(&editor, &scene), changed, "{change}");
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn failed_prepare_discard_and_stale_apply_preserve_the_original_draft() {
    let (mut editor, scene, root) = setup();
    let initial = draft(&editor, &scene);
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let context = context(&mut agent, &mut editor, &scene);
    let bound = operation(&editor, &scene);
    let mut wrong = bound.clone();
    wrong["exit_facing"] = json!(3);
    let mut wrong_id = bound.clone();
    wrong_id["source_draft_id"] = json!("replaced-draft");
    let mut wrong_configuration = bound.clone();
    wrong_configuration["auto_art"] = json!(true);
    for (id, operations) in [
        ("mismatched-draft", json!([wrong])),
        ("mismatched-identity", json!([wrong_id])),
        ("mismatched-configuration", json!([wrong_configuration])),
        (
            "failed-batch",
            json!([bound,{"op":"tunnel","path":[[20,20],[21,20]],"exit_facing":2,"auto_art":false}]),
        ),
    ] {
        let result = call(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            json!({"context_id":context["context_ref"],"request_id":id,"mode":"apply","operations":operations}),
        );
        assert!(result.get("error").is_some(), "{result}");
        assert_eq!(draft(&editor, &scene), initial);
        assert_eq!(bytes(&editor), before);
    }
    let plan = preview(&mut agent, &mut editor, &scene);
    ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "edit_discard",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"discard"}),
    ));
    assert_eq!(draft(&editor, &scene), initial);
    assert_eq!(bytes(&editor), before);
    assert!(
        apply(&mut agent, &mut editor, &scene, &plan)
            .get("error")
            .is_some()
    );
    assert_eq!(draft(&editor, &scene), initial);
    // A new agent permits another preparation; a later unrelated edit stales it.
    let mut agent = Agent::default();
    let plan = preview(&mut agent, &mut editor, &scene);
    editor
        .edit_document(&scene, "intervening edit", |doc| {
            doc.set_ini("Basic", "Author", Some(b"User".to_vec()))
        })
        .unwrap();
    let changed = bytes(&editor);
    assert!(
        apply(&mut agent, &mut editor, &scene, &plan)
            .get("error")
            .is_some()
    );
    assert_eq!(draft(&editor, &scene), initial);
    assert_eq!(bytes(&editor), changed);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ordinary_tunnel_candidates_never_claim_gui_drafts_and_handoffs_do_not_clear_other_interactions()
{
    for bound in [false, true] {
        let (mut editor, scene, root) = setup();
        let mut agent = Agent::default();
        let initial = draft(&editor, &scene);
        let context = context(&mut agent, &mut editor, &scene);
        let mut operation = operation(&editor, &scene);
        if !bound {
            operation.as_object_mut().unwrap().remove("source_draft_id");
        }
        let plan = ok(call(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            json!({"context_id":context["context_ref"],"request_id":"prepare","mode":"preview","operations":[operation]}),
        ));
        editor.set_height_picking(true);
        let applied = ok(apply(&mut agent, &mut editor, &scene, &plan));
        assert!(
            editor.height_picking(),
            "completion must not call generic cancel_operation"
        );
        if bound {
            assert_eq!(applied["tunnel_draft_completion"][0]["completed"], true);
        } else {
            assert_eq!(draft(&editor, &scene), initial);
            assert!(applied.get("tunnel_draft_completion").is_none());
        }
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn overwritten_route_in_same_batch_or_descendant_preserves_source_draft() {
    for same_batch in [false, true] {
        let (mut editor, scene, root) = setup();
        let initial = draft(&editor, &scene);
        let before = bytes(&editor);
        let mut agent = Agent::default();
        let plan = if same_batch {
            let context = context(&mut agent, &mut editor, &scene);
            let bound = operation(&editor, &scene);
            ok(call(
                &mut agent,
                &mut editor,
                &scene,
                "terrain_edit",
                json!({
                    "context_id":context["context_ref"],"request_id":"prepare","mode":"preview",
                    "operations":[bound,{"op":"tunnel_facing","key":"0","exit_facing":4,"auto_art":false}]
                }),
            ))
        } else {
            let parent = preview(&mut agent, &mut editor, &scene);
            let context = context(&mut agent, &mut editor, &scene);
            ok(call(
                &mut agent,
                &mut editor,
                &scene,
                "terrain_edit",
                json!({
                    "context_id":context["context_ref"],"request_id":"descendant","mode":"preview",
                    "parent":{"plan_id":parent["plan_id"],"generation":1},
                    "operations":[{"op":"tunnel_facing","key":parent["results"][0]["result"]["key"],"exit_facing":4,"auto_art":false}]
                }),
            ))
        };
        let applied = ok(apply(&mut agent, &mut editor, &scene, &plan));
        assert_eq!(applied["tunnel_draft_completion"][0]["completed"], false);
        assert_eq!(
            applied["tunnel_draft_completion"][0]["reason"],
            "route_changed_in_descendant"
        );
        assert_eq!(draft(&editor, &scene), initial);
        assert_eq!(
            editor
                .document()
                .unwrap()
                .ini_text("TunnelPortalFacing", "0"),
            "4"
        );
        editor.history(false, &scene);
        assert_eq!(bytes(&editor), before);
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn cross_document_candidate_and_missing_explicit_draft_cannot_complete_an_interaction() {
    let (mut editor, scene, root) = setup();
    let mut agent = Agent::default();
    let old_draft = editor.tunnel_draft();
    let plan = preview(&mut agent, &mut editor, &scene);
    let bound = operation(&editor, &scene);
    editor.attach(&scene);
    let before = bytes(&editor);
    let context = context(&mut agent, &mut editor, &scene);
    let rejected = call(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"no-source-draft","mode":"apply","operations":[bound]
        }),
    );
    assert!(rejected.get("error").is_some(), "{rejected}");
    assert!(draft(&editor, &scene)["draft"].is_null());
    // Even copying identical interaction state cannot carry a candidate to a new map identity.
    editor.publish_tunnel_draft(old_draft);
    let current = draft(&editor, &scene);
    assert!(
        apply(&mut agent, &mut editor, &scene, &plan)
            .get("error")
            .is_some()
    );
    assert_eq!(draft(&editor, &scene), current);
    assert_eq!(bytes(&editor), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn active_region_rejection_leaves_draft_and_candidate_available_for_later_publication() {
    let (mut editor, scene, root) = setup();
    let initial = draft(&editor, &scene);
    let saved = editor.tunnel_draft();
    let mut agent = Agent::default();
    let plan = preview(&mut agent, &mut editor, &scene);
    editor.tool = crate::editing::Tool::Region;
    editor.pointer(&scene, Some([19, 20]), true, true, false, None);
    assert!(editor.gesture_active());
    let before = bytes(&editor);
    let rejected = apply(&mut agent, &mut editor, &scene, &plan);
    assert!(rejected.get("error").is_some(), "{rejected}");
    assert_eq!(draft(&editor, &scene), initial);
    assert_eq!(bytes(&editor), before);
    editor.cancel_active(&scene);
    editor.publish_tunnel_draft(saved);
    let applied = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({
            "plan_id":plan["plan_id"],"generation":1,"request_id":"publish-after-region"
        }),
    ));
    assert_eq!(applied["tunnel_draft_completion"][0]["completed"], true);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn redraw_handoff_completes_with_existing_key_and_undo_restores_original_route() {
    let (mut editor, scene, root) = setup();
    let mut agent = Agent::default();
    let plan = preview(&mut agent, &mut editor, &scene);
    let applied = ok(apply(&mut agent, &mut editor, &scene, &plan));
    let key = applied["results"][0]["result"]["key"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = bytes(&editor);
    draft_edit(&mut editor, &scene, Op::Redraw { key: key.clone() });
    draft_edit(
        &mut editor,
        &scene,
        Op::Path {
            points: vec![[20, 20], [22, 21]],
            exit_facing: 3,
        },
    );
    let mut agent = Agent::default();
    let plan = preview(&mut agent, &mut editor, &scene);
    let applied = ok(apply(&mut agent, &mut editor, &scene, &plan));
    assert_eq!(applied["tunnel_draft_completion"][0]["completed"], true);
    assert_eq!(draft(&editor, &scene)["selected_key"], key);
    assert!(draft(&editor, &scene)["draft"].is_null());
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
