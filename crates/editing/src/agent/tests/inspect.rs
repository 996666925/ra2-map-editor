use super::*;
use vera20k_core::rules::{art_data::ArtRegistry, ini_parser::IniFile};

fn foundation(scene: &mut MapScene) {
    Arc::make_mut(&mut scene.catalog).art = Arc::new(ArtRegistry::from_ini(&IniFile::from_str(
        "[BUILDING]\nFoundation=3x2\n",
    )));
}

fn scoped(agent: &mut Agent, editor: &mut Editor, scene: &MapScene, cells: &[Cell]) -> Json {
    invoke(
        agent,
        editor,
        scene,
        "editor_get_context",
        json!({"scope":{"cells":cells}}),
    )
}

fn page(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    context: &Json,
    offset: usize,
) -> Json {
    invoke(
        agent,
        editor,
        scene,
        "map_inspect",
        json!({"context_ref":context["context_ref"],"offset":offset}),
    )
}

fn call(agent: &mut Agent, editor: &mut Editor, scene: &MapScene, tool: &str, args: Json) -> Json {
    agent.handle(
        &Call {
            client: "test".into(),
            tool: tool.into(),
            arguments: args,
        },
        editor,
        scene,
    )
}

#[test]
fn inspect_reads_candidate_across_map_without_expanding_write_scope() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &[[20, 20], [21, 20]]);
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let history = doc(&editor).unwrap().history_token(false);
    let outside_terrain = json!(terrain_tools::value(
        doc(&editor).unwrap(),
        &scene,
        [22, 20]
    ));
    let preview = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        json!({"context_id":context["context_ref"],"request_id":"inspect-candidate","mode":"preview","operations":[{"op":"height","mode":"set","change":{"op":"to","level":3},"smooth":false,"auto_lat":false}]}),
    );
    assert!(preview.get("error").is_none(), "{preview}");
    let prepared = agent.plans.back().unwrap();
    assert_eq!(
        prepared.context_id,
        context["context_ref"].as_str().unwrap()
    );
    let source_context = agent
        .contexts
        .iter()
        .find(|scope| scope.id == context["context_ref"].as_str().unwrap())
        .unwrap();
    assert_eq!(prepared.document, source_context.document);
    assert_eq!(prepared.revision, source_context.revision);
    assert_eq!(prepared.resources, source_context.resources);
    let scoped_cells = source_context.cells.clone();
    assert!(prepared.cells.is_subset(&scoped_cells));
    let identity = json!({"plan_id":preview["plan_id"],"generation":1});
    let inspect = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":context["context_ref"],"candidate":identity,"offset":0}),
    );
    assert!(inspect.get("error").is_none(), "{inspect}");
    let cells = inspect["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item.get("terrain").is_some())
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), 2);
    assert!(cells.iter().all(|item| item["terrain"]["level"] == 3));
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);

    let candidate_context = agent
        .capture_candidate_context(
            "test",
            preview["plan_id"].as_str().unwrap(),
            &editor,
            &scene,
        )
        .unwrap();
    let derived = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":candidate_context["context_ref"],"candidate":identity,"offset":0}),
    );
    assert!(derived.get("error").is_none(), "{derived}");
    assert_eq!(derived, inspect);
    let scoped_context = agent
        .capture_candidate_context_scoped(
            "test",
            &ra2_map_mcp::domains::PlanIdentity {
                plan_id: preview["plan_id"].as_str().unwrap().to_owned(),
                generation: 1,
            },
            Some(&json!({"kind":"cells","cells":[[20,20]]})),
            &editor,
            &scene,
        )
        .unwrap();
    assert_eq!(scoped_context["scope"]["count"], 1);
    let scoped_page = call(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":scoped_context["context_ref"],"candidate":identity,"offset":0}),
    );
    assert!(scoped_page.get("error").is_none(), "{scoped_page}");
    let scoped_terrain = scoped_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item.get("terrain").is_some())
        .collect::<Vec<_>>();
    assert_eq!(scoped_terrain.len(), 1);
    assert_eq!(scoped_terrain[0]["cell"], json!([20, 20]));
    assert_eq!(scoped_terrain[0]["terrain"]["level"], 3);
    for requested_scope in [
        json!({"kind":"cells","cells":[[22,20]]}),
        json!({"kind":"rectangle","rectangle":[[20,20],[22,20]]}),
        json!({"kind":"whole_map"}),
    ] {
        let read_context = agent
            .capture_candidate_context_scoped(
                "test",
                &ra2_map_mcp::domains::PlanIdentity {
                    plan_id: preview["plan_id"].as_str().unwrap().to_owned(),
                    generation: 1,
                },
                Some(&requested_scope),
                &editor,
                &scene,
            )
            .unwrap();
        let mut offset = 0;
        let mut items = Vec::new();
        loop {
            let result = invoke(
                &mut agent,
                &mut editor,
                &scene,
                "map_inspect",
                json!({"context_ref":read_context["context_ref"],"candidate":identity,"offset":offset}),
            );
            items.extend(result["items"].as_array().unwrap().iter().cloned());
            let Some(next) = result["next_offset"].as_u64() else {
                break;
            };
            offset = next;
        }
        assert_eq!(
            items
                .iter()
                .filter(|item| item.get("terrain").is_some())
                .count() as u64,
            read_context["scope"]["count"].as_u64().unwrap()
        );
        assert!(
            items
                .iter()
                .any(|item| item["cell"] == json!([22, 20]) && item["terrain"] == outside_terrain)
        );
        if requested_scope["kind"] != "cells" {
            assert!(
                items
                    .iter()
                    .any(|item| item["cell"] == json!([20, 20]) && item["terrain"]["level"] == 3)
            );
        }
        let picture = agent.image(
            "test",
            &serde_json::from_value(json!({"context_id":read_context["context_ref"],"candidate":identity,"rectangle":[[22,20],[22,20]]})).unwrap(),
            &editor, &scene,
        ).unwrap();
        assert_eq!(picture.cells, BTreeSet::from([[22, 20]]));
        let exported = agent
            .export_candidate(
                "test",
                preview["plan_id"].as_str().unwrap(),
                &editor,
                &scene,
            )
            .unwrap();
        assert_eq!(picture.bytes, exported.bytes);
        assert_eq!(
            agent
                .plan("test", preview["plan_id"].as_str().unwrap())
                .unwrap()
                .cells,
            scoped_cells
        );
    }
    let rejected_write = call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"outside-write-after-read","mode":"preview","operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[22,20]}]}),
    );
    assert!(
        rejected_write["error"]["message"]
            .as_str()
            .unwrap()
            .contains("scope_expansion_required"),
        "{rejected_write}"
    );
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    assert_eq!(doc(&editor).unwrap().history_token(false), history);
    let rejected_generation = agent.capture_candidate_context_scoped(
        "test",
        &ra2_map_mcp::domains::PlanIdentity {
            plan_id: preview["plan_id"].as_str().unwrap().to_owned(),
            generation: 2,
        },
        None,
        &editor,
        &scene,
    );
    assert!(rejected_generation.is_err());

    let other = scoped(&mut agent, &mut editor, &scene, &[[20, 20], [21, 21]]);
    let wrong_scope = call(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":other["context_ref"],"candidate":identity,"offset":0}),
    );
    assert!(wrong_scope.get("error").is_some());
    let wrong_generation = call(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":context["context_ref"],"candidate":{"plan_id":preview["plan_id"],"generation":2},"offset":0}),
    );
    assert!(wrong_generation.get("error").is_some());
    let object_plan = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"inspect-object-candidate","mode":"preview","operations":[{"op":"place","section":"Terrain","type_id":"TREE01","cell":[20,20]}]}),
    );
    assert!(object_plan.get("error").is_none(), "{object_plan}");
    let object_page = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "map_inspect",
        json!({"context_ref":context["context_ref"],"candidate":{"plan_id":object_plan["plan_id"],"generation":1},"offset":0}),
    );
    assert!(object_page.get("error").is_none(), "{object_page}");
    assert!(object_page["items"].as_array().unwrap().iter().any(|item| {
        item["section"] == "Terrain"
            && item["type_id"] == "TREE01"
            && item["cell"] == json!([20, 20])
    }));
    let other_client = agent.handle(
        &Call {
            client: "different-client".into(),
            tool: "map_inspect".into(),
            arguments: json!({"context_ref":context["context_ref"],"candidate":identity,"offset":0}),
        },
        &mut editor,
        &scene,
    );
    assert!(other_client.get("error").is_some());
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

fn codes(item: &Json) -> BTreeSet<&str> {
    item["protection_reasons"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reason| reason["code"].as_str().unwrap())
        .collect()
}

#[test]
fn inspect_intersecting_foundation_keeps_anchor_identity_and_does_not_edit() {
    let (_fixture, mut scene) = scene();
    foundation(&mut scene);
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut id = 0;
    editor
        .edit_document(&scene, "building", |document| {
            id = document.add_record("Structures", [20, 20], "Neutral", "BUILDING")?;
            Ok(())
        })
        .unwrap();
    let before = doc(&editor).unwrap().snapshot().bytes().unwrap();
    let revision = doc(&editor).unwrap().edit_revision();
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &[[22, 21]]);
    let result = page(&mut agent, &mut editor, &scene, &context, 0);
    let items = result["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    let object = &items[0];
    assert_eq!(object["object_id"], id.to_string());
    assert_eq!(object["object_ref"], id);
    assert_eq!(object["cell"], json!([20, 20]));
    assert_eq!(
        object["footprint"],
        json!([[20, 20], [20, 21], [21, 20], [21, 21], [22, 20], [22, 21]])
    );
    assert_eq!(object["footprint_in_scope"], json!([[22, 21]]));
    assert_eq!(object["footprint_complete"], true);
    assert_eq!(object["source"], "current_document");
    assert_eq!(object["writable"], true);
    assert_eq!(object["read_only"], false);
    assert_eq!(items[1]["cell"], json!([22, 21]));
    assert!(items[1].get("terrain").is_some());
    assert!(items[1].get("overlay").is_some());
    assert_eq!(result["next_offset"], Json::Null);
    assert_eq!(doc(&editor).unwrap().edit_revision(), revision);
    assert_eq!(doc(&editor).unwrap().snapshot().bytes().unwrap(), before);
    editor.history(false, &scene);
    assert!(
        doc(&editor).unwrap().record(id).is_none(),
        "inspection must not add undo entries"
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

fn included_scene() -> (ra2_map_assets::test_support::Fixture, MapScene) {
    let (fixture, _) = scene();
    std::fs::write(fixture.0.join("inspect-include.ini"),
        b"[Structures]\n77=Neutral,BUILDING,256,20,20,0,None,0,0,1\n[Infantry]\n88=Neutral,GI,256,22,21,3,Guard,64,None,0,-1,1,-1\n").unwrap();
    let mut bytes = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(b"\n[$Include]\n0=inspect-include.ini\n");
    let mut install = fixture.install();
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "inspect.map",
        "test".into(),
        bytes,
        Instant::now(),
    )
    .unwrap();
    foundation(&mut scene);
    assert_eq!(scene.included_record_entries().count(), 2);
    (fixture, scene)
}

#[test]
fn inspect_included_foundation_and_infantry_have_read_only_namespaced_identity() {
    let (_fixture, scene) = included_scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut local_id = 0;
    editor
        .edit_document(&scene, "local unit", |document| {
            local_id = document.add_record("Units", [22, 21], "Neutral", "TANK")?;
            Ok(())
        })
        .unwrap();
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &[[22, 21]]);
    let result = page(&mut agent, &mut editor, &scene, &context, 0);
    let objects = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item.get("object_id").is_some())
        .collect::<Vec<_>>();
    assert_eq!(objects.len(), 3);
    assert_eq!(objects[0]["object_ref"], local_id);
    for object in &objects[1..] {
        assert!(
            object["object_id"]
                .as_str()
                .unwrap()
                .starts_with("included:")
        );
        assert!(object["object_ref"].is_null());
        assert_eq!(object["included"], true);
        assert_eq!(object["source"], "resolved_include");
        assert_eq!(object["writable"], false);
        assert_eq!(object["read_only"], true);
        assert!(codes(object).contains("included_read_only"));
    }
    let building = objects
        .iter()
        .find(|item| item["section"] == "Structures")
        .unwrap();
    assert_eq!(building["cell"], json!([20, 20]));
    assert_eq!(building["footprint"].as_array().unwrap().len(), 6);
    let infantry = objects
        .iter()
        .find(|item| item["section"] == "Infantry")
        .unwrap();
    assert_eq!(infantry["subcell"], 3);
    assert_eq!(infantry["on_bridge"], true);
    assert_eq!(infantry["mission_protected"], false);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn inspect_explains_unsaved_cell_tags_waypoints_and_tagged_foundations() {
    let (_fixture, mut scene) = scene();
    foundation(&mut scene);
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let at = [22, 21];
    let mut building_id = 0;
    let mut waypoint_id = 0;
    editor
        .edit_document(&scene, "mission bindings", |document| {
            building_id = document.add_record("Structures", [20, 20], "Neutral", "BUILDING")?;
            let record = document.record(building_id).unwrap();
            let column = ra2_map_document::startup_owner::tag_column("Structures").unwrap();
            let record = record.patched(&[(column, "OBJECT_TAG".into())])?;
            document.set(Target::Record(building_id), Some(Value::Record(record)))?;
            waypoint_id = document.insert_record(Record {
                section: "Waypoints".into(),
                key: "0".into(),
                value: (u32::from(at[1]) * 1000 + u32::from(at[0]))
                    .to_string()
                    .into_bytes(),
                coordinate_radix: 1000,
                derelict: false,
            })?;
            let key = mission::cell_key(document, at)?;
            document.set_ini("CellTags", &key, Some(b"CELL_TAG".to_vec()))
        })
        .unwrap();
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &[at]);
    let result = page(&mut agent, &mut editor, &scene, &context, 0);
    for item in result["items"].as_array().unwrap() {
        assert_eq!(item["mission_protected"], true);
        assert_eq!(
            codes(item),
            BTreeSet::from(["mission_cell_tag", "mission_object_tag", "mission_waypoint"])
        );
        assert!(
            item["protection_reasons"]
                .as_array()
                .unwrap()
                .iter()
                .all(|reason| reason["required_policy"] == "allow_mission")
        );
    }
    let building = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| {
            item["object_id"]
                .as_str()
                .and_then(|id| id.parse::<u64>().ok())
                == Some(building_id)
        })
        .unwrap();
    assert_eq!(
        building["writable"], true,
        "mission policy is separate from source mutability"
    );
    editor
        .edit_document(&scene, "remove bindings", |document| {
            let column = ra2_map_document::startup_owner::tag_column("Structures").unwrap();
            let record = document
                .record(building_id)
                .unwrap()
                .patched(&[(column, "None".into())])?;
            document.set(Target::Record(building_id), Some(Value::Record(record)))?;
            document.set(Target::Record(waypoint_id), None)?;
            let key = mission::cell_key(document, at)?;
            document.set_ini("CellTags", &key, None)
        })
        .unwrap();
    let context = scoped(&mut agent, &mut editor, &scene, &[at]);
    let clear = page(&mut agent, &mut editor, &scene, &context, 0);
    assert!(
        clear["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|item| item["mission_protected"] == false && codes(item).is_empty())
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn inspect_pages_all_intersecting_objects_includes_and_cells_once_in_stable_order() {
    let (_fixture, scene) = included_scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    // The editor fixture also contains unrelated records. Define the expected
    // scoped identities from our known placements, not a global object query.
    let mut expected = Vec::new();
    let mut outside = doc(&editor)
        .unwrap()
        .record_iter()
        .map(|(id, _)| id.to_string())
        .collect::<Vec<_>>();
    editor
        .edit_document(&scene, "many records", |document| {
            for _ in 0..105 {
                expected.push(
                    document
                        .add_record("Units", [22, 21], "Neutral", "TANK")?
                        .to_string(),
                );
            }
            expected.push(
                document
                    .add_record("Structures", [20, 20], "Neutral", "BUILDING")?
                    .to_string(),
            );
            outside.push(
                document
                    .add_record("Units", [18, 18], "Neutral", "TANK")?
                    .to_string(),
            );
            outside.push(
                document
                    .add_record("Structures", [16, 16], "Neutral", "BUILDING")?
                    .to_string(),
            );
            Ok(())
        })
        .unwrap();
    expected.extend(
        scene
            .included_record_entries()
            .map(|(id, _)| format!("included:{id}")),
    );
    let cells = [[21, 20], [21, 21], [22, 20], [22, 21]];
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &cells);
    let first = page(&mut agent, &mut editor, &scene, &context, 0);
    assert_eq!(first["items"].as_array().unwrap().len(), 100);
    assert_eq!(first["next_offset"], 100);
    let repeated = page(&mut agent, &mut editor, &scene, &context, 0);
    assert_eq!(first, repeated);
    let second = page(&mut agent, &mut editor, &scene, &context, 100);
    assert_eq!(second["next_offset"], Json::Null);
    let items = first["items"]
        .as_array()
        .unwrap()
        .iter()
        .chain(second["items"].as_array().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(items.len(), 112);
    let actual = items
        .iter()
        .filter_map(|item| item["object_id"].as_str().map(str::to_owned))
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    assert!(
        outside.iter().all(|id| !actual.contains(id)),
        "outside control objects must not leak into scoped pages"
    );
    assert_eq!(actual.iter().collect::<BTreeSet<_>>().len(), actual.len());
    let actual_cells = items
        .iter()
        .filter(|item| item.get("terrain").is_some())
        .map(|item| serde_json::from_value::<Cell>(item["cell"].clone()).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(actual_cells, cells);
    let boundary = page(&mut agent, &mut editor, &scene, &context, 99);
    assert_eq!(
        boundary["items"]
            .as_array()
            .unwrap()
            .iter()
            .collect::<Vec<_>>(),
        items[99..]
    );
    let empty = page(&mut agent, &mut editor, &scene, &context, 112);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["next_offset"], Json::Null);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn inspect_reports_incomplete_footprint_metadata_without_hiding_the_anchor() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "unknown terrain", |document| {
            document.add_record("Terrain", [20, 20], "Neutral", "UNKNOWN")?;
            Ok(())
        })
        .unwrap();
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &[[20, 20]]);
    let result = page(&mut agent, &mut editor, &scene, &context, 0);
    let object = &result["items"][0];
    assert_eq!(object["footprint"], json!([[20, 20]]));
    assert_eq!(object["footprint_complete"], false);
    assert!(
        object["footprint_error"]
            .as_str()
            .unwrap()
            .contains("metadata missing")
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn inspect_bounds_dense_mission_reasons_and_reports_the_full_count() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    editor
        .edit_document(&scene, "dense task bindings", |document| {
            for index in 0..40 {
                let id = document.add_record("Units", [20, 20], "Neutral", "TANK")?;
                let column = ra2_map_document::startup_owner::tag_column("Units").unwrap();
                let record = document
                    .record(id)
                    .unwrap()
                    .patched(&[(column, format!("TAG{index}"))])?;
                document.set(Target::Record(id), Some(Value::Record(record)))?;
            }
            Ok(())
        })
        .unwrap();
    let mut agent = Agent::default();
    let context = scoped(&mut agent, &mut editor, &scene, &[[20, 20]]);
    let result = page(&mut agent, &mut editor, &scene, &context, 0);
    assert_eq!(result["items"].as_array().unwrap().len(), 41);
    for item in result["items"].as_array().unwrap() {
        assert_eq!(item["mission_protected"], true);
        assert_eq!(item["protection_reason_count"], 40);
        assert_eq!(item["protection_reasons_truncated"], true);
        assert_eq!(item["protection_reasons"].as_array().unwrap().len(), 16);
    }
    assert!(serde_json::to_vec(&result).unwrap().len() < 200_000);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
