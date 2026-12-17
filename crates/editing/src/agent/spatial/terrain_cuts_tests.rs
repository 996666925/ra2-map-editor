use super::*;
use crate::{agent::Agent, editing::Editor};
use ra2_map_mcp::Call;
use std::time::Instant;

fn setup(
    fixture: ra2_map_assets::test_support::Fixture,
    size: u16,
    level: u8,
) -> (
    ra2_map_assets::test_support::Fixture,
    MapScene,
    Editor,
    std::path::PathBuf,
) {
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "terrain-cuts.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: size,
            height: size,
            level,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    (fixture, scene, editor, root)
}

fn seed_plateaus(editor: &mut Editor, scene: &MapScene, tiers: &[(Cell, Cell, u8)]) {
    editor
        .edit_document(scene, "cut fixture", |doc| {
            for &(start, end, base) in tiers {
                cliff_authoring::reshape(
                    doc,
                    scene,
                    ra2_map_scene::cliff_tools::rectangle(start, end),
                    base,
                    false,
                )?
                .apply(doc)?;
            }
            Ok(())
        })
        .unwrap();
}

fn invoke(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    tool: &str,
    arguments: Json,
) -> Json {
    agent.handle(
        &Call {
            client: "terrain-cuts-test".into(),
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

fn bytes(editor: &Editor) -> Vec<u8> {
    editor.document().unwrap().snapshot().bytes().unwrap()
}

#[test]
fn rejected_road_reports_the_operation_and_conflict_cell_without_publishing() {
    let (_fixture, scene, mut editor, root) =
        setup(ra2_map_assets::test_support::Fixture::with_joining(), 60, 4);
    let before = bytes(&editor);
    let history = editor.document().unwrap().history_token(false);
    let mut agent = Agent::default();
    let c = success(invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"kind":"whole_map"}}),
    ));
    let error = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":c["context_ref"],"request_id":"tight-road","mode":"apply","scope_policy":"expand","operations":[{"op":"road","style":"paved","path":[[30,40],[40,40],[40,41],[50,41]]}]}),
    );
    assert_eq!(error["error"]["operation_index"], 0, "{error}");
    assert_eq!(error["error"]["op"], "road");
    let conflicts: Vec<Cell> =
        serde_json::from_value(error["error"]["conflict_cells"].clone()).unwrap();
    assert!(!conflicts.is_empty());
    for cell in conflicts {
        editor.document().unwrap().check_cell(cell).unwrap();
    }
    assert_eq!(bytes(&editor), before);
    assert_eq!(editor.document().unwrap().history_token(false), history);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn published_plateau_examples_build_cliffs_and_fill_interiors_in_one_edit() {
    let catalog = ra2_map_mcp::tools::list();
    let examples = catalog
        .iter()
        .find(|tool| tool["name"] == "terrain_edit")
        .unwrap()["inputSchema"]["examples"]
        .as_array()
        .unwrap();
    let examples: Vec<_> = examples
        .iter()
        .filter(|example| {
            matches!(
                example["operations"][0]["op"].as_str(),
                Some("plateau" | "cliff_polyline")
            )
        })
        .collect();
    assert_eq!(examples.len(), 2);
    for example in examples {
        let (_fixture, scene, mut editor, root) = setup(
            ra2_map_assets::test_support::Fixture::with_authoring(),
            60,
            4,
        );
        let before = bytes(&editor);
        let scope = ra2_map_scene::cliff_tools::rectangle([40, 40], [64, 64]);
        let mut agent = Agent::default();
        let context = success(invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_get_context",
            json!({"scope":{"cells":scope}}),
        ));
        assert_eq!(
            context["terrain_authoring"],
            ra2_map_mcp::tools::CLIFF_AUTHORING_GUIDANCE
        );
        assert_eq!(example["operations"].as_array().unwrap().len(), 1);
        let mut request = example.clone();
        request["context_id"] = context["context_ref"].clone();
        let applied = success(invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            request.clone(),
        ));
        assert_eq!(applied["applied"], true);
        let document = editor.document().unwrap();
        // Check cells well inside and well outside the contour, independently of
        // the planner's chosen cliff templates and corner footprints.
        for at in [[48, 48], [50, 50], [56, 56]] {
            assert_eq!(terrain_tools::value(document, &scene, at).level, 8);
        }
        for at in [[34, 34], [70, 50], [50, 70]] {
            assert_eq!(terrain_tools::value(document, &scene, at).level, 4);
        }
        assert!(scene.cells.iter().any(|cell| {
            let at = [cell.rx, cell.ry];
            let value = terrain_tools::value(document, &scene, at);
            scene.palette.raw_ids.get(&value.tile).is_some_and(|tile| {
                scene.palette.groups.get(tile).is_some_and(|group| {
                    group.category == ra2_map_assets::terrain_library::TerrainCategory::Cliff
                })
            })
        }));
        let after = bytes(&editor);
        assert_eq!(
            success(invoke(
                &mut agent,
                &mut editor,
                &scene,
                "terrain_edit",
                request
            )),
            applied
        );
        assert_eq!(bytes(&editor), after);
        editor.history(false, &scene);
        assert_eq!(bytes(&editor), before, "one undo removes cliffs and fill");
        editor.history(true, &scene);
        assert_eq!(bytes(&editor), after);
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

/// Exercise the public candidate pipeline, rather than mutating a scratch document alone.
fn preview_apply_undo(
    editor: &mut Editor,
    scene: &MapScene,
    operation: Json,
    expected: PlateauPlan,
) -> Json {
    let before = bytes(editor);
    let mut expected_doc = editor.document().unwrap().fork();
    let scope: BTreeSet<_> = expected
        .edits
        .keys()
        .chain(expected.overlays.keys())
        .copied()
        .collect();
    assert!(!scope.is_empty());
    expected.apply(&mut expected_doc).unwrap();
    let changes = crate::agent::diff(editor.document().unwrap(), &expected_doc).len();
    let after = expected_doc.snapshot().bytes().unwrap();
    assert_ne!(after, before);
    let mut agent = Agent::default();
    let context = success(invoke(
        &mut agent,
        editor,
        scene,
        "editor_get_context",
        json!({"scope":{"cells":scope}}),
    ));
    let arguments = json!({"context_id":context["context_ref"],"request_id":"cut-preview","mode":"preview","operations":[operation]});
    let prepared = success(invoke(
        &mut agent,
        editor,
        scene,
        "terrain_edit",
        arguments.clone(),
    ));
    assert_eq!(prepared["changed_targets"], changes);
    assert_eq!(bytes(editor), before);
    assert_eq!(
        success(invoke(&mut agent, editor, scene, "terrain_edit", arguments)),
        prepared
    );
    let apply = json!({"plan_id":prepared["plan_id"],"generation":prepared["generation"],"request_id":"cut-apply"});
    success(invoke(
        &mut agent,
        editor,
        scene,
        "edit_apply",
        apply.clone(),
    ));
    assert_eq!(bytes(editor), after);
    success(invoke(&mut agent, editor, scene, "edit_apply", apply));
    assert_eq!(bytes(editor), after);
    editor.history(false, scene);
    assert_eq!(
        bytes(editor),
        before,
        "one undo restores the complete pre-cut document"
    );
    editor.history(true, scene);
    assert_eq!(bytes(editor), after);
    editor.history(false, scene);
    prepared
}

#[test]
fn rectangle_cut_auto_and_fixed_tier_match_gui_with_one_history_step() {
    let (_fixture, scene, mut editor, root) = setup(
        ra2_map_assets::test_support::Fixture::with_authoring(),
        40,
        0,
    );
    seed_plateaus(
        &mut editor,
        &scene,
        &[([28, 28], [54, 54], 0), ([36, 36], [46, 46], 4)],
    );
    for (start, end, base) in [([32, 40], [40, 43], None), ([40, 43], [32, 40], Some(4))] {
        let expected = cliff_authoring::rectangle_cut(
            editor.document().unwrap(),
            &scene,
            start,
            ra2_map_scene::cliff_tools::rectangle(start, end),
            base,
        )
        .unwrap();
        assert_eq!(expected.base, 4);
        let prepared = preview_apply_undo(
            &mut editor,
            &scene,
            json!({"op":"plateau_cut_rectangle","start":start,"end":end,"base":base}),
            expected,
        );
        assert_eq!(prepared["results"][0]["resolved"]["base"], 4);
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn line_cut_uses_first_crossed_component_side_and_gui_target_clamp() {
    let (_fixture, scene, mut editor, root) = setup(
        ra2_map_assets::test_support::Fixture::with_authoring(),
        60,
        4,
    );
    seed_plateaus(&mut editor, &scene, &[([40, 40], [64, 64], 4)]);
    let (start, end) = ([52, 36], [52, 66]);
    let wall =
        cliff_authoring::CliffCut::first_wall(editor.document().unwrap(), &scene, start, end)
            .unwrap();
    assert_eq!(wall, [52, 39]);
    for (side, requested, resolved) in [
        ("left", None, 4),
        ("right", Some(0), 4),
        ("left", Some(127), 7),
    ] {
        let selected =
            cliff_authoring::CliffCut::select(editor.document().unwrap(), &scene, wall).unwrap();
        let expected = selected
            .plan_line(
                editor.document().unwrap(),
                &scene,
                [start, end],
                if side == "left" {
                    cliff_authoring::CutSide::Left
                } else {
                    cliff_authoring::CutSide::Right
                },
                Some(resolved),
            )
            .unwrap();
        let mut result = editor.document().unwrap().fork();
        expected.apply(&mut result).unwrap();
        let (lowered, kept) = if side == "left" {
            ([59, 52], [45, 52])
        } else {
            ([45, 52], [59, 52])
        };
        assert_eq!(
            terrain_tools::value(&result, &scene, lowered).level,
            resolved
        );
        assert_eq!(
            terrain_tools::value(&result, &scene, kept),
            terrain_tools::value(editor.document().unwrap(), &scene, kept)
        );
        let prepared = preview_apply_undo(
            &mut editor,
            &scene,
            json!({"op":"cliff_cut_line","start":start,"end":end,"side":side,"target":requested}),
            expected,
        );
        assert_eq!(
            prepared["results"][0]["resolved"],
            json!({"wall":wall,"base":4,"target":resolved})
        );
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn cut_scope_mission_and_invalid_batches_never_publish_partial_writes() {
    let (_fixture, scene, mut editor, root) = setup(
        ra2_map_assets::test_support::Fixture::with_authoring(),
        60,
        4,
    );
    seed_plateaus(&mut editor, &scene, &[([40, 40], [64, 64], 4)]);
    let mut agent = Agent::default();
    let context = success(invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[52,52]]}}),
    ));
    let before = bytes(&editor);
    let cut = json!({"op":"cliff_cut_line","start":[52,36],"end":[52,66],"side":"left"});
    let mut arguments = json!({"context_id":context["context_ref"],"request_id":"strict-cut","mode":"apply","operations":[cut]});
    let rejected = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        arguments.clone(),
    );
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scope_expansion_required"),
        "{rejected}"
    );
    assert_eq!(bytes(&editor), before);
    arguments["scope_policy"] = json!("expand");
    for (id, invalid) in [
        (
            "same-point",
            json!({"op":"cliff_cut_line","start":[52,36],"end":[52,36],"side":"left"}),
        ),
        (
            "no-wall",
            json!({"op":"cliff_cut_line","start":[30,40],"end":[30,60],"side":"left"}),
        ),
        (
            "bad-target",
            json!({"op":"cliff_cut_line","start":[52,36],"end":[52,66],"side":"left","target":128}),
        ),
        (
            "wrong-tier",
            json!({"op":"plateau_cut_rectangle","start":[40,40],"end":[44,44],"base":0}),
        ),
    ] {
        arguments["request_id"] = json!(id);
        arguments["operations"] = json!([cut, invalid]);
        let rejected = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            arguments.clone(),
        );
        assert!(rejected.get("error").is_some(), "{id}: {rejected}");
        assert_eq!(bytes(&editor), before, "{id}");
    }
    editor
        .edit_document(&scene, "protected task", |doc| {
            let key = ra2_map_document::mission::cell_key(doc, [59, 52])?;
            doc.set_ini("CellTags", &key, Some(b"TASK".to_vec()))
        })
        .unwrap();
    // This marker lies in the part removed by the line.
    let protected = bytes(&editor);
    let context = success(invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[52,52]]}}),
    ));
    arguments["context_id"] = context["context_ref"].clone();
    arguments["request_id"] = json!("mission-protected-cut");
    arguments["operations"] = json!([cut]);
    let rejected = invoke(&mut agent, &mut editor, &scene, "terrain_edit", arguments);
    assert!(
        rejected["error"]["message"]
            .as_str()
            .unwrap()
            .contains("mission_content_protected"),
        "{rejected}"
    );
    assert_eq!(bytes(&editor), protected);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn road_segment_axis_lock_matches_gui_and_keeps_old_polyline_contract() {
    let (_fixture, scene, mut editor, root) =
        setup(ra2_map_assets::test_support::Fixture::with_joining(), 60, 4);
    let (start, end) = ([40, 50], [58, 59]);
    let mut outputs = Vec::new();
    for lock in [false, true] {
        let expected = road_tools::plan_segment(
            editor.document().unwrap(),
            &scene,
            start,
            end,
            road_tools::RoadStyle::Paved,
            false,
            lock,
        )
        .unwrap();
        outputs.push(expected.edits.clone());
        preview_apply_undo(
            &mut editor,
            &scene,
            json!({"op":"road_segment","start":start,"end":end,"style":"paved","axis_lock":lock}),
            expected,
        );
    }
    assert_ne!(
        outputs[0], outputs[1],
        "the fixture must exercise actual endpoint locking"
    );
    let expected = road_tools::plan_polyline(
        editor.document().unwrap(),
        &scene,
        &[start, end],
        road_tools::RoadStyle::Paved,
    )
    .unwrap();
    preview_apply_undo(
        &mut editor,
        &scene,
        json!({"op":"road","path":[start,end],"style":"paved"}),
        expected,
    );
    editor
        .edit_document(&scene, "road to cut", |doc| {
            road_tools::plan_segment(
                doc,
                &scene,
                [35, 50],
                [65, 50],
                road_tools::RoadStyle::Paved,
                false,
                true,
            )?
            .apply(doc)?;
            Ok(())
        })
        .unwrap();
    let mut cut_outputs = Vec::new();
    for lock in [false, true] {
        let expected = road_tools::plan_segment(
            editor.document().unwrap(),
            &scene,
            [44, 50],
            [55, 54],
            road_tools::RoadStyle::Paved,
            true,
            lock,
        )
        .unwrap();
        cut_outputs.push(expected.edits.clone());
        preview_apply_undo(
            &mut editor,
            &scene,
            json!({"op":"road_segment","start":[44,50],"end":[55,54],"style":"paved","cut":true,"axis_lock":lock}),
            expected,
        );
    }
    assert_eq!(
        cut_outputs[0], cut_outputs[1],
        "GUI road removal always locks to its principal axis"
    );
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let context = success(invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[44,50]]}}),
    ));
    let rejected = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"bad-road-batch","scope_policy":"expand","mode":"apply","operations":[
            {"op":"road_segment","start":[44,50],"end":[55,54],"style":"paved","cut":true},
            {"op":"road_segment","start":[40,40],"end":[40,40],"style":"paved"}
        ]}),
    );
    assert!(rejected.get("error").is_some(), "{rejected}");
    assert_eq!(bytes(&editor), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn published_terrain_schema_accepts_cut_operations_and_rejects_ambiguous_shapes() {
    let request = |operation: Json| json!({"context_id":"map","request_id":"schema","mode":"preview","operations":[operation]});
    for operation in [
        json!({"op":"plateau_cut_rectangle","start":[32,40],"end":[40,43]}),
        json!({"op":"cliff_cut_line","start":[52,36],"end":[52,66],"side":"left","target":127}),
        json!({"op":"road_segment","start":[40,50],"end":[58,59],"style":"paved","axis_lock":true}),
        json!({"op":"road","path":[[40,50],[58,59]],"style":"paved"}),
    ] {
        assert!(
            ra2_map_mcp::tools::validate("terrain_edit", &request(operation.clone())).is_ok(),
            "{operation}"
        );
    }
    for operation in [
        json!({"op":"plateau_cut_rectangle","start":[32,40],"end":[40,43],"base":124}),
        json!({"op":"cliff_cut_line","start":[52,36],"end":[52,66],"side":"left","target":128}),
        json!({"op":"cliff_cut_line","start":[52,36],"end":[52,66],"side":"east"}),
        json!({"op":"cliff_cut_line","start":[52,36],"end":[52,66]}),
        json!({"op":"road_segment","path":[[40,50],[58,59]],"style":"paved"}),
    ] {
        assert!(
            ra2_map_mcp::tools::validate("terrain_edit", &request(operation.clone())).is_err(),
            "{operation}"
        );
    }
}
