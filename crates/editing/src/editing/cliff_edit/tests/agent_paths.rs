use super::*;
use crate::agent::Agent;
use ra2_map_mcp::{
    Call,
    contracts::{
        RoadStyle as AgentRoadStyle, SymmetryConfiguration, SymmetryMode as AgentSymmetryMode,
        TerrainPathConfiguration, TerrainPathDraftOperation as Op, TerrainPathMode, TerrainSide,
    },
};
use serde_json::{Value as Json, json};

fn bytes(editor: &Editor) -> Vec<u8> {
    editor.document().unwrap().snapshot().bytes().unwrap()
}
fn state(editor: &Editor, scene: &MapScene) -> Json {
    editor
        .terrain_path_draft()
        .state(editor.document().unwrap(), scene)
}

fn persistent(state: &Json) -> Json {
    let draft = &state["draft"];
    json!({"id":draft["id"],"change_id":draft["change_id"],"mode":draft["mode"],"path":draft["path"],"configuration":draft["configuration"],"resolved_base":draft["resolved_base"]})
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
            client: "terrain-path-tests".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}
fn success(value: Json) -> Json {
    assert!(value.get("error").is_none(), "{value}");
    value
}
fn edit(editor: &mut Editor, scene: &MapScene, op: Op) {
    let mut draft = editor.terrain_path_draft();
    draft
        .plan_operation(editor.document().unwrap(), scene, &op)
        .unwrap();
    editor.publish_terrain_path_draft(draft);
}
fn context(agent: &mut Agent, editor: &mut Editor, scene: &MapScene) -> Json {
    success(call(
        agent,
        editor,
        scene,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    ))
}
fn prepare(agent: &mut Agent, editor: &mut Editor, scene: &MapScene, request: &str) -> Json {
    let c = context(agent, editor, scene);
    let s = state(editor, scene);
    success(call(
        agent,
        editor,
        scene,
        "terrain_edit",
        json!({"context_id":c["context_ref"],"request_id":request,"mode":"preview","operations":[{"op":"path_draft","source_draft_id":s["draft"]["id"],"source_content_id":s["draft"]["content_id"]}]}),
    ))
}
fn apply(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    plan: &Json,
    request: &str,
) -> Json {
    call(
        agent,
        editor,
        scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":request}),
    )
}
fn configuration(mode: TerrainPathMode) -> TerrainPathConfiguration {
    TerrainPathConfiguration {
        mode,
        base: Some(4),
        high_side: TerrainSide::Left,
        road_style: AgentRoadStyle::Paved,
        symmetry: SymmetryConfiguration {
            mode: AgentSymmetryMode::Off,
            horizontal_offset: 0,
            vertical_offset: 0,
        },
    }
}

#[test]
fn explicit_history_validates_before_cancelling_paths_and_restores_exact_terrain() {
    for (mode, points) in [
        (
            TerrainPathMode::CliffPolyline,
            vec![[30, 30], [46, 30], [46, 46]],
        ),
        (
            TerrainPathMode::WaterPolyline,
            vec![[28, 28], [46, 28], [46, 40], [28, 40]],
        ),
        (
            TerrainPathMode::RoadPolyline,
            vec![[38, 28], [48, 38], [28, 44]],
        ),
    ] {
        let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
        let (mut editor, _, root) = editor();
        editor.attach(&scene);
        let object = editor
            .edit_document(&scene, "existing object", |doc| {
                doc.add_record("Terrain", [25, 25], "Neutral", "TREE01")
            })
            .unwrap();
        let before = bytes(&editor);
        let mut agent = Agent::default();
        let mut stale = context(&mut agent, &mut editor, &scene);
        edit(
            &mut editor,
            &scene,
            Op::New {
                start: points[0],
                configuration: configuration(mode),
            },
        );
        edit(
            &mut editor,
            &scene,
            Op::Append {
                points: points[1..].to_vec(),
            },
        );
        let plan = prepare(&mut agent, &mut editor, &scene, "history-path");
        success(apply(
            &mut agent,
            &mut editor,
            &scene,
            &plan,
            "history-publish",
        ));
        let after = bytes(&editor);
        assert_ne!(after, before);
        for (direction, expected) in [("undo", &before), ("redo", &after)] {
            let current = context(&mut agent, &mut editor, &scene);
            edit(
                &mut editor,
                &scene,
                Op::New {
                    start: [34, 34],
                    configuration: configuration(TerrainPathMode::CliffPolyline),
                },
            );
            let draft = state(&editor, &scene);
            let unchanged = bytes(&editor);
            let token = &current[if direction == "undo" {
                "undo_token"
            } else {
                "redo_token"
            }];
            assert!(token.is_string());
            for (context, expected_token) in [
                (&current, json!("wrong-history-token")),
                (&stale, token.clone()),
            ] {
                let result = call(
                    &mut agent,
                    &mut editor,
                    &scene,
                    "history_step",
                    json!({"context_ref":context["context_ref"],"direction":direction,"expected_token":expected_token}),
                );
                assert!(result.get("error").is_some(), "{result}");
                assert_eq!(state(&editor, &scene), draft);
                assert_eq!(bytes(&editor), unchanged);
            }
            let arguments = json!({"context_ref":current["context_ref"],"direction":direction,"expected_token":token});
            editor.saving = true;
            let saving = call(
                &mut agent,
                &mut editor,
                &scene,
                "history_step",
                arguments.clone(),
            );
            assert!(saving.get("error").is_some(), "{saving}");
            assert_eq!(state(&editor, &scene), draft);
            assert_eq!(bytes(&editor), unchanged);
            editor.saving = false;
            editor.select(Some(object));
            editor.property_draft.type_id = "INVALID".into();
            assert!(editor.object_properties_dirty());
            let properties = call(
                &mut agent,
                &mut editor,
                &scene,
                "history_step",
                arguments.clone(),
            );
            assert!(properties.get("error").is_some(), "{properties}");
            assert_eq!(editor.property_draft.type_id, "INVALID");
            assert_eq!(state(&editor, &scene), draft);
            assert_eq!(bytes(&editor), unchanged);
            editor.select(Some(object));
            let result = success(call(
                &mut agent,
                &mut editor,
                &scene,
                "history_step",
                arguments,
            ));
            assert!(state(&editor, &scene)["draft"].is_null());
            assert!(!editor.gesture_active());
            assert_eq!(&bytes(&editor), expected);
            assert_eq!(
                result[if direction == "undo" {
                    "redo_token"
                } else {
                    "undo_token"
                }],
                *token
            );
            stale = current;
        }
        let current = context(&mut agent, &mut editor, &scene);
        editor.activate_terrain_mode(TerrainMode::Plateau);
        editor.pointer(&scene, Some([30, 30]), true, true, false, None);
        assert!(editor.gesture_active());
        assert!(!editor.terrain_path_candidate_allowed());
        let interaction = editor.interaction_state();
        let unchanged = bytes(&editor);
        let refused = call(
            &mut agent,
            &mut editor,
            &scene,
            "history_step",
            json!({"context_ref":current["context_ref"],"direction":"undo","expected_token":current["undo_token"]}),
        );
        assert!(refused.get("error").is_some(), "{refused}");
        assert_eq!(editor.interaction_state(), interaction);
        assert_eq!(bytes(&editor), unchanged);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn gui_paths_continue_through_exact_candidates_without_replanning_and_share_history() {
    for (mode, points) in [
        (
            TerrainMode::CliffPolyline,
            vec![[30, 30], [46, 30], [46, 46]],
        ),
        (
            TerrainMode::WaterPolyline,
            vec![[28, 28], [46, 28], [46, 40], [28, 40]],
        ),
        (
            TerrainMode::RoadPolyline,
            vec![[38, 28], [48, 38], [28, 44]],
        ),
    ] {
        let scene = scene_from_fixture(&ra2_map_assets::test_support::Fixture::with_joining(), 4);
        let (mut editor, _, root) = editor();
        editor.attach(&scene);
        editor.activate_terrain_mode(mode);
        let before = bytes(&editor);
        editor.pointer(&scene, Some(points[0]), true, true, false, None);
        if mode == TerrainMode::RoadPolyline {
            editor.plateau_preview_plan(&scene, points[1]).unwrap();
            editor.pointer(&scene, Some(points[1]), false, false, true, None);
            editor.plateau_preview_plan(&scene, points[1]).unwrap();
        } else {
            editor.pointer(&scene, Some(points[1]), true, false, false, None);
        }
        let gui = state(&editor, &scene);
        edit(
            &mut editor,
            &scene,
            Op::Append {
                points: points[2..].to_vec(),
            },
        );
        assert_eq!(state(&editor, &scene)["draft"]["id"], gui["draft"]["id"]);
        assert_ne!(
            state(&editor, &scene)["draft"]["change_id"],
            gui["draft"]["change_id"]
        );
        assert_eq!(bytes(&editor), before);
        let expected_plan = editor
            .plateau_preview_plan(&scene, *points.last().unwrap())
            .unwrap();
        let mut expected = editor.document().unwrap().fork();
        expected_plan.apply(&mut expected).unwrap();
        if mode == TerrainMode::RoadPolyline {
            let replanned = road_tools::plan_polyline(
                editor.document().unwrap(),
                &scene,
                &points,
                RoadStyle::Paved,
            )
            .unwrap();
            assert_ne!(
                expected_plan.edits, replanned.edits,
                "fixture must distinguish accepted-prefix continuation from whole-path planning"
            );
        }
        let mut agent = Agent::default();
        let initial = state(&editor, &scene);
        let plan = prepare(&mut agent, &mut editor, &scene, "prepare");
        assert_eq!(bytes(&editor), before);
        assert_eq!(state(&editor, &scene), initial);
        let applied = success(apply(&mut agent, &mut editor, &scene, &plan, "apply"));
        assert_eq!(bytes(&editor), expected.snapshot().bytes().unwrap());
        assert_eq!(
            applied["terrain_path_draft_completion"][0]["completed"],
            true
        );
        assert!(state(&editor, &scene)["draft"].is_null());
        let after = bytes(&editor);
        let token = editor.document().unwrap().history_token(false);
        edit(
            &mut editor,
            &scene,
            Op::New {
                start: [34, 34],
                configuration: configuration(TerrainPathMode::CliffPolyline),
            },
        );
        let newer = state(&editor, &scene);
        assert_eq!(
            success(apply(&mut agent, &mut editor, &scene, &plan, "apply")),
            applied
        );
        assert_eq!(persistent(&state(&editor, &scene)), persistent(&newer));
        assert_eq!(bytes(&editor), after);
        assert_eq!(editor.document().unwrap().history_token(false), token);
        editor.history(false, &scene);
        assert!(state(&editor, &scene)["draft"].is_null());
        assert_eq!(bytes(&editor), after);
        assert_eq!(editor.document().unwrap().history_token(false), token);
        editor.history(false, &scene);
        assert_eq!(bytes(&editor), before);
        editor.history(true, &scene);
        assert_eq!(bytes(&editor), after);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn path_aba_new_identity_and_configuration_changes_preserve_later_drafts() {
    for change in ["path", "configuration", "identity"] {
        let scene = scene();
        let (mut editor, _, root) = editor();
        editor.attach(&scene);
        edit(
            &mut editor,
            &scene,
            Op::New {
                start: [30, 30],
                configuration: configuration(TerrainPathMode::CliffPolyline),
            },
        );
        edit(
            &mut editor,
            &scene,
            Op::Append {
                points: vec![[46, 30], [46, 46]],
            },
        );
        let initial = state(&editor, &scene);
        let before = bytes(&editor);
        let mut agent = Agent::default();
        let plan = prepare(&mut agent, &mut editor, &scene, "prepare");
        match change {
            "path" => {
                edit(&mut editor, &scene, Op::Truncate { keep: 2 });
                edit(
                    &mut editor,
                    &scene,
                    Op::Append {
                        points: vec![[46, 46]],
                    },
                );
            }
            "configuration" => {
                let mut c = configuration(TerrainPathMode::CliffPolyline);
                c.base = Some(3);
                edit(&mut editor, &scene, Op::Configuration { configuration: c });
                edit(
                    &mut editor,
                    &scene,
                    Op::Configuration {
                        configuration: configuration(TerrainPathMode::CliffPolyline),
                    },
                );
            }
            _ => {
                editor.cancel_active(&scene);
                edit(
                    &mut editor,
                    &scene,
                    Op::New {
                        start: [30, 30],
                        configuration: configuration(TerrainPathMode::CliffPolyline),
                    },
                );
                edit(
                    &mut editor,
                    &scene,
                    Op::Append {
                        points: vec![[46, 30], [46, 46]],
                    },
                );
            }
        }
        let newer = state(&editor, &scene);
        assert_ne!(initial["draft"]["content_id"], newer["draft"]["content_id"]);
        let applied = success(apply(&mut agent, &mut editor, &scene, &plan, "publish"));
        assert_eq!(
            applied["terrain_path_draft_completion"][0]["completed"],
            false
        );
        assert_eq!(
            applied["terrain_path_draft_completion"][0]["reason"],
            "draft_changed_or_replaced"
        );
        assert_eq!(persistent(&state(&editor, &scene)), persistent(&newer));
        assert_ne!(bytes(&editor), before);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn unrelated_candidates_stale_source_and_failed_geometry_never_touch_a_gui_path() {
    let scene = scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let c = context(&mut agent, &mut editor, &scene);
    let unrelated = success(call(
        &mut agent,
        &mut editor,
        &scene,
        "map_settings_edit",
        json!({"context_id":c["context_ref"],"request_id":"unrelated","mode":"preview","operations":[{"op":"author","author":"Unrelated candidate"}]}),
    ));
    edit(
        &mut editor,
        &scene,
        Op::New {
            start: [30, 30],
            configuration: configuration(TerrainPathMode::CliffPolyline),
        },
    );
    let initial = state(&editor, &scene);
    let before = bytes(&editor);
    let token = editor.document().unwrap().history_token(false);
    assert!(
        apply(
            &mut agent,
            &mut editor,
            &scene,
            &unrelated,
            "unrelated-apply"
        )
        .get("error")
        .is_some()
    );
    let invalid = call(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":c["context_ref"],"request_id":"invalid","mode":"preview","operations":[{"op":"path_draft","source_draft_id":initial["draft"]["id"],"source_content_id":initial["draft"]["content_id"]}]}),
    );
    assert!(invalid.get("error").is_some());
    edit(
        &mut editor,
        &scene,
        Op::Append {
            points: vec![[46, 30], [46, 46]],
        },
    );
    let changed = state(&editor, &scene);
    let stale = call(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":c["context_ref"],"request_id":"stale","mode":"preview","operations":[{"op":"path_draft","source_draft_id":initial["draft"]["id"],"source_content_id":initial["draft"]["content_id"]}]}),
    );
    assert!(stale.get("error").is_some());
    let plan = prepare(&mut agent, &mut editor, &scene, "valid");
    success(call(
        &mut agent,
        &mut editor,
        &scene,
        "edit_discard",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"discard"}),
    ));
    assert!(
        apply(&mut agent, &mut editor, &scene, &plan, "discarded-apply")
            .get("error")
            .is_some()
    );
    assert_eq!(bytes(&editor), before);
    assert_eq!(state(&editor, &scene), changed);
    assert_eq!(editor.document().unwrap().history_token(false), token);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn gui_backspace_changes_the_exact_identity_even_when_geometry_is_restored() {
    let scene = scene();
    let (mut editor, ctx, root) = editor();
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::CliffPolyline);
    for at in [[30, 30], [46, 30], [46, 46]] {
        editor.pointer(&scene, Some(at), true, false, false, None);
    }
    let before = state(&editor, &scene);
    polyline_key(&mut editor, &ctx, &scene, egui::Key::Backspace);
    editor.pointer(&scene, Some([46, 46]), true, false, false, None);
    let after = state(&editor, &scene);
    assert_eq!(before["draft"]["id"], after["draft"]["id"]);
    assert_eq!(before["draft"]["path"], after["draft"]["path"]);
    assert_ne!(before["draft"]["change_id"], after["draft"]["change_id"]);
    assert_ne!(before["draft"]["content_id"], after["draft"]["content_id"]);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn descendants_inherit_exact_path_completion_but_overwrites_preserve_the_draft() {
    for overwrite in [false, true] {
        let scene = scene();
        let (mut editor, _, root) = editor();
        editor.attach(&scene);
        edit(
            &mut editor,
            &scene,
            Op::New {
                start: [30, 30],
                configuration: configuration(TerrainPathMode::CliffPolyline),
            },
        );
        edit(
            &mut editor,
            &scene,
            Op::Append {
                points: vec![[46, 30], [46, 46]],
            },
        );
        let before = bytes(&editor);
        let initial = state(&editor, &scene);
        let mut agent = Agent::default();
        let parent = prepare(&mut agent, &mut editor, &scene, "parent");
        let c = context(&mut agent, &mut editor, &scene);
        let (tool, operations) = if overwrite {
            let plan = editor.plateau_preview_plan(&scene, [46, 46]).unwrap();
            let cell = *plan.edits.keys().next().unwrap();
            let tile = scene.palette.tile_ids.unwrap().clear;
            (
                "terrain_edit",
                json!([{"op":"stamp","tile_id":tile,"cell":cell,"whole_template":false,"base_level":0,"auto_lat":false}]),
            )
        } else {
            (
                "map_settings_edit",
                json!([{"op":"author","author":"Path descendant"}]),
            )
        };
        let child = success(call(
            &mut agent,
            &mut editor,
            &scene,
            tool,
            json!({"context_id":c["context_ref"],"request_id":"child","mode":"preview","parent":{"plan_id":parent["plan_id"],"generation":1},"operations":operations}),
        ));
        assert_eq!(bytes(&editor), before);
        assert_eq!(state(&editor, &scene), initial);
        let applied = success(apply(&mut agent, &mut editor, &scene, &child, "publish"));
        assert_eq!(
            applied["terrain_path_draft_completion"][0]["completed"],
            !overwrite
        );
        if overwrite {
            assert_eq!(
                applied["terrain_path_draft_completion"][0]["reason"],
                "terrain_changed_in_descendant"
            );
            assert_eq!(persistent(&state(&editor, &scene)), persistent(&initial));
        } else {
            assert!(state(&editor, &scene)["draft"].is_null());
            assert_eq!(
                editor.document().unwrap().ini_text("Basic", "Author"),
                "Path descendant"
            );
        }
        if overwrite {
            let after = bytes(&editor);
            let token = editor.document().unwrap().history_token(false);
            editor.history(false, &scene);
            assert!(state(&editor, &scene)["draft"].is_null());
            assert_eq!(bytes(&editor), after);
            assert_eq!(editor.document().unwrap().history_token(false), token);
        }
        editor.history(false, &scene);
        assert_eq!(bytes(&editor), before);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
