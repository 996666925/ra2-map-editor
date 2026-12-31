use super::*;
use ra2_map_mcp::contracts::{
    MapViewOperation, RoadStyle, SymmetryConfiguration, SymmetryMode, TerrainPathConfiguration,
    TerrainPathDraftOperation, TerrainPathMode, TerrainSide,
};

#[test]
fn publishing_an_older_candidate_refreshes_without_cancelling_a_newer_terrain_path() {
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    for name in [
        "ra2md.mix",
        "ra2.mix",
        "cachemd.mix",
        "cache.mix",
        "localmd.mix",
        "local.mix",
        "conqmd.mix",
        "conquer.mix",
        "cameomd.mix",
        "cameo.mix",
    ] {
        std::fs::write(fixture.0.join(name), [0u8; 10]).unwrap();
    }
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "retained-path.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut view, root) = super::super::test_support::view();
    view.directory = fixture.0.clone();
    view.preview_directory = fixture.0.clone();
    view.name = "retained-path.map".into();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let ctx = egui::Context::default();
    let discovery = tempfile::tempdir().unwrap();
    let mut agent = AgentUi {
        enabled: true,
        server: Some(Server::start(discovery.path(), || {}).unwrap()),
        ..Default::default()
    };
    // A stalled renderer must not delay candidate creation or publication.
    let (render, render_requests) = mpsc::sync_channel(2);
    let (_done, rendered) = mpsc::channel();
    agent.worker = Some((render, rendered));
    let context = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    );
    view.agent_view_edit(&[
        MapViewOperation::TerrainPath {
            operation: TerrainPathDraftOperation::New {
                start: [30, 30],
                configuration: TerrainPathConfiguration {
                    mode: TerrainPathMode::CliffPolyline,
                    base: Some(4),
                    high_side: TerrainSide::Left,
                    road_style: RoadStyle::Paved,
                    symmetry: SymmetryConfiguration {
                        mode: SymmetryMode::Off,
                        horizontal_offset: 0,
                        vertical_offset: 0,
                    },
                },
            },
        },
        MapViewOperation::TerrainPath {
            operation: TerrainPathDraftOperation::Append {
                points: vec![[46, 30], [46, 46]],
            },
        },
    ])
    .unwrap();
    let source = view.agent_view_state()["terrain_path"]["draft"].clone();
    let plan = request(
        &mut agent,
        &mut view,
        &ctx,
        "terrain_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"retained-path-preview","mode":"preview","scope_policy":"expand",
            "operations":[{"op":"path_draft","source_draft_id":source["id"],"source_content_id":source["content_id"]}]
        }),
    );
    assert!(plan.get("error").is_none(), "{plan}");
    assert_eq!(plan["preview_status"], "not_requested");
    assert!(render_requests.try_recv().is_err());
    let bounded_image = json!({"tool":"editor_image","arguments":{"context_id":plan["context"]["context_ref"],"candidate":{"plan_id":plan["plan_id"],"generation":1},"rectangle":[[30,30],[46,46]]}});
    let query = plan.get("image_query").unwrap_or(&bounded_image);
    let image_call = Call {
        client: "path-descendants".into(),
        tool: query["tool"].as_str().unwrap().into(),
        arguments: query["arguments"].clone(),
    };
    let endpoint = agent.server.as_ref().unwrap().endpoint.clone();
    let image_request =
        std::thread::spawn(move || transport::request(&endpoint, image_call).unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    let (pending, render) = loop {
        agent.poll(&mut view, &ctx);
        if let Ok(render) = render_requests.try_recv() {
            break render;
        }
        assert!(
            Instant::now() < deadline,
            "Explicit candidate image was not queued"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let exact = agent
        .state
        .export_candidate(
            "path-descendants",
            plan["plan_id"].as_str().unwrap(),
            &view.editor,
            view.scene.as_ref().unwrap(),
        )
        .unwrap();
    assert_eq!(render.picture.bytes, exact.bytes);
    pending
        .reply
        .send(json!({"preview_status":"failed","preview_error":"injected renderer failure"}))
        .unwrap();
    assert_eq!(image_request.join().unwrap()["preview_status"], "failed");
    assert_eq!(
        agent
            .state
            .retained(&Call {
                client: "path-descendants".into(),
                tool: "job_get".into(),
                arguments: json!({"ref":"retained-path-preview"})
            })
            .unwrap(),
        plan
    );
    view.agent_view_edit(&[MapViewOperation::TerrainPath {
        operation: TerrainPathDraftOperation::Append {
            points: vec![[42, 48]],
        },
    }])
    .unwrap();
    let newer = view.agent_view_state()["terrain_path"]["draft"].clone();
    let applied = request(
        &mut agent,
        &mut view,
        &ctx,
        "edit_apply",
        json!({
            "plan_id":plan["plan_id"],"generation":1,"request_id":"retained-path-apply"
        }),
    );
    assert!(applied.get("error").is_none(), "{applied}");
    assert_eq!(
        applied["terrain_path_draft_completion"][0]["completed"],
        false
    );
    let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
    assert!(view.editor.refresh);
    assert!(view.editor.terrain_path_candidate_allowed());
    view.poll(&ctx);
    assert!(
        !view.editor.refresh,
        "A deferred path must not block the published scene refresh"
    );
    let deadline = Instant::now() + Duration::from_secs(25);
    while (view.loading || view.sprite_library_pending) && Instant::now() < deadline {
        view.poll(&ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        !view.loading && !view.sprite_library_pending,
        "{:?}",
        view.error
    );
    assert!(view.error.is_none(), "{:?}", view.error);
    let after = view.agent_view_state()["terrain_path"]["draft"].clone();
    for key in ["id", "change_id", "path", "configuration"] {
        assert_eq!(after[key], newer[key], "The refresh changed draft {key}");
    }
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        bytes
    );
    let readable = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    );
    assert!(readable.get("error").is_none(), "{readable}");
    assert_eq!(readable["undo_token"], applied["transaction_ref"]);
    drop(agent);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

fn request(
    agent: &mut AgentUi,
    view: &mut MapView,
    ctx: &egui::Context,
    tool: &str,
    arguments: Value,
) -> Value {
    let endpoint = agent.server.as_ref().unwrap().endpoint.clone();
    let call = Call {
        client: "path-descendants".into(),
        tool: tool.into(),
        arguments,
    };
    let worker = std::thread::spawn(move || transport::request(&endpoint, call).unwrap());
    let deadline = Instant::now() + Duration::from_secs(25);
    while !worker.is_finished() && Instant::now() < deadline {
        agent.poll(view, ctx);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(worker.is_finished(), "terrain-path request did not finish");
    let result = worker.join().unwrap();
    ra2_map_mcp::tools::validate_output(tool, &result).unwrap();
    result
}

#[test]
fn app_history_validates_then_cancels_only_deferred_paths_and_restores_the_map() {
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "path-history.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut view, root) = super::super::test_support::view();
    view.directory = fixture.0.clone();
    view.preview_directory = fixture.0.clone();
    view.name = "retained-path.map".into();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let ctx = egui::Context::default();
    let discovery = tempfile::tempdir().unwrap();
    let mut agent = AgentUi {
        enabled: true,
        server: Some(Server::start(discovery.path(), || {}).unwrap()),
        ..Default::default()
    };
    let mut stale = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    );
    assert!(stale.get("error").is_none(), "{stale}");
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut terrain = view.editor.document().unwrap().terrain([30, 30]).unwrap();
    terrain.level = 5;
    view.editor
        .edit_document(
            view.scene.as_ref().unwrap(),
            "terrain and metadata",
            |doc| {
                doc.set(
                    ra2_map_document::document::Target::Terrain([30, 30]),
                    Some(ra2_map_document::document::Value::Terrain(terrain)),
                )?;
                doc.set_ini("Basic", "Author", Some(b"History regression".to_vec()))
            },
        )
        .unwrap();
    view.editor.refresh = false;
    let after = view.editor.document().unwrap().snapshot().bytes().unwrap();
    assert_ne!(before, after);
    for (direction, expected) in [("undo", &before), ("redo", &after)] {
        let current = request(
            &mut agent,
            &mut view,
            &ctx,
            "editor_get_context",
            json!({"scope":{"kind":"whole_map"}}),
        );
        assert!(current.get("error").is_none(), "{current}");
        view.agent_view_edit(&[MapViewOperation::TerrainPath {
            operation: TerrainPathDraftOperation::New {
                start: [34, 34],
                configuration: TerrainPathConfiguration {
                    mode: TerrainPathMode::CliffPolyline,
                    base: Some(4),
                    high_side: TerrainSide::Left,
                    road_style: RoadStyle::Paved,
                    symmetry: SymmetryConfiguration {
                        mode: SymmetryMode::Off,
                        horizontal_offset: 0,
                        vertical_offset: 0,
                    },
                },
            },
        }])
        .unwrap();
        let draft = view.agent_view_state()["terrain_path"].clone();
        let unchanged = view.editor.document().unwrap().snapshot().bytes().unwrap();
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
            let refused = request(
                &mut agent,
                &mut view,
                &ctx,
                "history_step",
                json!({"context_ref":context["context_ref"],"direction":direction,"expected_token":expected_token}),
            );
            assert_eq!(refused["error"]["code"], "edit_rejected", "{refused}");
            assert_eq!(view.agent_view_state()["terrain_path"], draft);
            assert_eq!(
                view.editor.document().unwrap().snapshot().bytes().unwrap(),
                unchanged
            );
        }
        let arguments = json!({"context_ref":current["context_ref"],"direction":direction,"expected_token":token});
        for blocker in ["pan", "saving", "dialog"] {
            view.workbench.canvas_drag = if blocker == "pan" {
                navigation::CanvasDrag::pan(egui::PointerButton::Primary)
            } else {
                navigation::CanvasDrag::Idle
            };
            view.editor.saving = blocker == "saving";
            view.workbench.help = blocker == "dialog";
            let refused = request(
                &mut agent,
                &mut view,
                &ctx,
                "history_step",
                arguments.clone(),
            );
            assert_eq!(
                refused["error"]["code"], "editor_busy",
                "{blocker}: {refused}"
            );
            assert_eq!(view.agent_view_state()["terrain_path"], draft);
            assert_eq!(
                view.editor.document().unwrap().snapshot().bytes().unwrap(),
                unchanged
            );
        }
        view.workbench.canvas_drag = Default::default();
        view.editor.saving = false;
        view.workbench.help = false;
        let result = request(&mut agent, &mut view, &ctx, "history_step", arguments);
        assert!(result.get("error").is_none(), "{result}");
        assert!(view.agent_view_state()["terrain_path"]["draft"].is_null());
        assert!(!view.editor.gesture_active());
        assert_eq!(
            &view.editor.document().unwrap().snapshot().bytes().unwrap(),
            expected
        );
        assert_eq!(
            result[if direction == "undo" {
                "redo_token"
            } else {
                "undo_token"
            }],
            *token
        );
        view.editor.refresh = false;
        stale = current;
    }
    let current = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    );
    assert!(current.get("error").is_none(), "{current}");
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Plateau);
    view.editor.pointer(
        view.scene.as_ref().unwrap(),
        Some([30, 30]),
        true,
        true,
        false,
        None,
    );
    assert!(view.editor.gesture_active());
    assert!(!view.editor.terrain_path_candidate_allowed());
    let interaction = view.editor.interaction_state();
    let unchanged = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let refused = request(
        &mut agent,
        &mut view,
        &ctx,
        "history_step",
        json!({"context_ref":current["context_ref"],"direction":"undo","expected_token":current["undo_token"]}),
    );
    assert_eq!(refused["error"]["code"], "editor_busy", "{refused}");
    assert_eq!(view.editor.interaction_state(), interaction);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        unchanged
    );
    drop(agent);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn app_routes_bound_cross_domain_path_descendants_and_rejects_unbound_parents_or_other_input() {
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "path-descendants.map",
        "test".into(),
        crate::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut view, root) = super::super::test_support::view();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    view.preview_directory = fixture.0.clone();
    let ctx = egui::Context::default();
    let discovery = tempfile::tempdir().unwrap();
    let mut agent = AgentUi {
        enabled: true,
        server: Some(Server::start(discovery.path(), || {}).unwrap()),
        ..Default::default()
    };
    let context = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    );
    assert!(context.get("error").is_none(), "{context}");
    let ordinary = request(
        &mut agent,
        &mut view,
        &ctx,
        "map_settings_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"ordinary-parent","mode":"preview",
            "operations":[{"op":"author","author":"Ordinary parent"}]
        }),
    );
    assert!(ordinary.get("error").is_none(), "{ordinary}");
    view.agent_view_edit(&[
        MapViewOperation::TerrainPath {
            operation: TerrainPathDraftOperation::New {
                start: [30, 30],
                configuration: TerrainPathConfiguration {
                    mode: TerrainPathMode::CliffPolyline,
                    base: Some(4),
                    high_side: TerrainSide::Left,
                    road_style: RoadStyle::Paved,
                    symmetry: SymmetryConfiguration {
                        mode: SymmetryMode::Off,
                        horizontal_offset: 0,
                        vertical_offset: 0,
                    },
                },
            },
        },
        MapViewOperation::TerrainPath {
            operation: TerrainPathDraftOperation::Append {
                points: vec![[46, 30], [46, 46]],
            },
        },
    ])
    .unwrap();
    let before = view.agent_view_state();
    let source = &before["terrain_path"]["draft"];
    assert_eq!(source["valid"], true, "{source}");
    let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let root_plan = request(
        &mut agent,
        &mut view,
        &ctx,
        "terrain_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"path-root","mode":"preview","scope_policy":"expand",
            "operations":[{"op":"path_draft","source_draft_id":source["id"],"source_content_id":source["content_id"]}]
        }),
    );
    assert!(root_plan.get("error").is_none(), "{root_plan}");
    let candidate_context = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"candidate":{"plan_id":root_plan["plan_id"],"generation":1}}),
    );
    assert!(
        candidate_context.get("error").is_none(),
        "{candidate_context}"
    );
    let mut inspected = Vec::new();
    for offset in (0usize..).step_by(100) {
        let page = request(
            &mut agent,
            &mut view,
            &ctx,
            "map_inspect",
            json!({"context_ref":candidate_context["context_ref"],"candidate":{"plan_id":root_plan["plan_id"],"generation":1},"offset":offset}),
        );
        assert!(page.get("error").is_none(), "{page}");
        inspected.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| item.get("terrain").is_some())
                .cloned(),
        );
        if page["next_offset"].is_null() {
            break;
        }
        assert_eq!(page["next_offset"], offset + 100);
    }
    assert!(
        !inspected.is_empty(),
        "candidate inspection must return terrain from the spatial plan"
    );
    let settings = request(
        &mut agent,
        &mut view,
        &ctx,
        "map_settings_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"path-settings","mode":"preview",
            "parent":{"plan_id":root_plan["plan_id"],"generation":1},
            "operations":[{"op":"author","author":"Bound descendant"}]
        }),
    );
    assert!(settings.get("error").is_none(), "{settings}");
    let objects = request(
        &mut agent,
        &mut view,
        &ctx,
        "objects_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"path-objects","mode":"preview","scope_policy":"expand",
            "parent":{"plan_id":settings["plan_id"],"generation":1},
            "operations":[{"op":"waypoint","index":7,"cell":[34,34]}]
        }),
    );
    assert!(objects.get("error").is_none(), "{objects}");
    assert_eq!(view.agent_view_state(), before);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        bytes
    );
    for (id, parent) in [
        ("unbound-parent", ordinary["plan_id"].clone()),
        ("unknown-parent", json!("missing")),
    ] {
        let result = request(
            &mut agent,
            &mut view,
            &ctx,
            "map_settings_edit",
            json!({
                "context_id":context["context_ref"],"request_id":id,"mode":"preview",
                "parent":{"plan_id":parent,"generation":1},"operations":[{"op":"author","author":"Refused"}]
            }),
        );
        assert!(result.get("error").is_some(), "{result}");
    }
    view.workbench.canvas_drag = navigation::CanvasDrag::pan(egui::PointerButton::Primary);
    let camera = request(
        &mut agent,
        &mut view,
        &ctx,
        "map_settings_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"camera-busy","mode":"preview",
            "parent":{"plan_id":objects["plan_id"],"generation":1},"operations":[{"op":"author","author":"Refused"}]
        }),
    );
    assert_eq!(camera["error"]["code"], "editor_busy", "{camera}");
    view.workbench.canvas_drag = Default::default();
    view.editor.cancel_operation(view.scene.as_ref().unwrap());
    let narrow_context = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"scope":{"kind":"cells","cells":[[30,30]]}}),
    );
    assert!(narrow_context.get("error").is_none(), "{narrow_context}");
    let narrow_plan = request(
        &mut agent,
        &mut view,
        &ctx,
        "terrain_edit",
        json!({"context_id":narrow_context["context_ref"],"request_id":"narrow-candidate","mode":"preview","operations":[{"op":"height","mode":"set","change":{"op":"to","level":3},"smooth":false,"auto_lat":false}]}),
    );
    assert!(narrow_plan.get("error").is_none(), "{narrow_plan}");
    let scoped_candidate_context = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"candidate":{"plan_id":narrow_plan["plan_id"],"generation":1},"scope":{"kind":"cells","cells":[[30,30]]}}),
    );
    assert!(
        scoped_candidate_context.get("error").is_none(),
        "{scoped_candidate_context}"
    );
    assert_eq!(scoped_candidate_context["scope"]["count"], 1);
    let rejected = request(
        &mut agent,
        &mut view,
        &ctx,
        "editor_get_context",
        json!({"candidate":{"plan_id":narrow_plan["plan_id"],"generation":2}}),
    );
    assert!(rejected.get("error").is_some(), "{rejected}");
    for scope in [
        json!({"kind":"cells","cells":[[31,30]]}),
        json!({"kind":"whole_map"}),
    ] {
        let read_context = request(
            &mut agent,
            &mut view,
            &ctx,
            "editor_get_context",
            json!({"candidate":{"plan_id":narrow_plan["plan_id"],"generation":1},"scope":scope}),
        );
        assert!(read_context.get("error").is_none(), "{read_context}");
        let readback = request(
            &mut agent,
            &mut view,
            &ctx,
            "map_inspect",
            json!({"context_ref":read_context["context_ref"],"candidate":{"plan_id":narrow_plan["plan_id"],"generation":1},"offset":0}),
        );
        assert!(readback.get("error").is_none(), "{readback}");
    }
    let scoped_readback = request(
        &mut agent,
        &mut view,
        &ctx,
        "map_inspect",
        json!({"context_ref":scoped_candidate_context["context_ref"],"candidate":{"plan_id":narrow_plan["plan_id"],"generation":1},"offset":0}),
    );
    assert!(scoped_readback.get("error").is_none(), "{scoped_readback}");
    assert!(
        scoped_readback["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| { item["cell"] == json!([30, 30]) && item["terrain"]["level"] == 3 })
    );
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Plateau);
    view.editor.pointer(
        view.scene.as_ref().unwrap(),
        Some([30, 30]),
        true,
        true,
        false,
        None,
    );
    assert!(view.editor.gesture_active());
    assert!(!view.editor.terrain_path_candidate_allowed());
    let stroke = request(
        &mut agent,
        &mut view,
        &ctx,
        "map_settings_edit",
        json!({
            "context_id":context["context_ref"],"request_id":"stroke-busy","mode":"preview",
            "parent":{"plan_id":objects["plan_id"],"generation":1},"operations":[{"op":"author","author":"Refused"}]
        }),
    );
    assert_eq!(stroke["error"]["code"], "editor_busy", "{stroke}");
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        bytes
    );
    drop(agent);
    drop(view);
    let _ = std::fs::remove_dir_all(root);
}
