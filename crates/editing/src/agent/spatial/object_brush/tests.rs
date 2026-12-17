use super::*;
use crate::{agent::Agent, editing::Editor};
use ra2_map_mcp::Call;
use std::sync::Arc;
use vera20k_core::rules::{art_data::ArtRegistry, ini_parser::IniFile};

fn setup() -> (Editor, MapScene, std::path::PathBuf) {
    let (mut editor, _, root) = crate::test_support::editor();
    let mut scene = crate::test_support::terrain_scene();
    let catalog = Arc::make_mut(&mut scene.catalog);
    for (section, ids) in [
        ("Units", vec!["HTNK"]),
        ("Infantry", vec!["E1"]),
        ("Structures", vec!["BUILDING"]),
        ("Terrain", vec!["TREE01", "TREE02"]),
    ] {
        catalog
            .object_types
            .insert(section.into(), ids.into_iter().map(str::to_owned).collect());
    }
    catalog.art = Arc::new(ArtRegistry::from_ini(&IniFile::from_str(
        "[BUILDING]\nFoundation=3x2\n",
    )));
    editor.attach(&scene);
    (editor, scene, root)
}

fn bytes(editor: &Editor) -> Vec<u8> {
    editor.document().unwrap().snapshot().bytes().unwrap()
}
fn scope() -> BTreeSet<Cell> {
    (18..=30)
        .flat_map(|x| (18..=28).map(move |y| [x, y]))
        .collect()
}
fn op(value: Json) -> ObjectOperation {
    serde_json::from_value(value).unwrap()
}
fn run(editor: &Editor, scene: &MapScene, value: Json) -> (MapDocument, Json) {
    let mut doc = editor.document().unwrap().fork();
    let report = objects(&mut doc, scene, &[op(value)], &scope(), &[])
        .unwrap()
        .remove(0);
    (doc, report)
}

#[test]
fn brush_interpolates_crossing_paths_and_tracks_failures_once() {
    let (mut editor, scene, root) = setup();
    editor
        .edit_document(&scene, "obstacle", |doc| {
            doc.add_record("Units", [22, 20], "Neutral", "HTNK")
        })
        .unwrap();
    let before = bytes(&editor);
    let (doc, report) = run(
        &editor,
        &scene,
        json!({"op":"brush","section":"Units","type_id":"HTNK","path":[[20,20],[24,20],[20,20]]}),
    );
    assert_eq!(bytes(&editor), before, "scratch preparation cannot publish");
    assert_eq!(report["path_samples"], 11);
    assert_eq!(report["visited"], 5);
    assert_eq!(report["duplicate_points"], 6);
    assert_eq!(report["placed"], 4);
    assert_eq!(report["skipped"], 1);
    assert_eq!(report["skip_counts"]["placement_invalid"], 1);
    assert_eq!(report["skips"][0]["cell"], json!([22, 20]));
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| r.section == "Units")
            .count(),
        5
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_deduplicates_foundations_even_with_overlap_and_preserves_existing_trees() {
    let (mut editor, scene, root) = setup();
    let (doc, report) = run(
        &editor,
        &scene,
        json!({"op":"brush","section":"Structures","type_id":"BUILDING","path":[[20,20],[26,20],[20,20]],"allow_overlap":true}),
    );
    assert_eq!(report["placed"], 3);
    assert_eq!(report["footprint_duplicates"], 4);
    assert_eq!(report["skipped"], 0);
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| r.section == "Structures")
            .filter_map(|(_, r)| r.cell())
            .collect::<Vec<_>>(),
        vec![[20, 20], [23, 20], [26, 20]]
    );
    editor
        .edit_document(&scene, "tree", |doc| {
            doc.add_record("Terrain", [21, 20], "Neutral", "TREE01")
        })
        .unwrap();
    let (doc, report) = run(
        &editor,
        &scene,
        json!({"op":"brush","section":"Terrain","type_id":"TREE02","path":[[20,20],[22,20]],"allow_overlap":true}),
    );
    assert_eq!(report["placed"], 2);
    assert_eq!(report["skip_counts"]["terrain_occupied"], 1);
    assert_eq!(
        doc.record_iter()
            .find(|(_, r)| r.section == "Terrain" && r.cell() == Some([21, 20]))
            .unwrap()
            .1
            .type_id(),
        "TREE01"
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_reuses_typed_subcells_and_rejects_invalid_configuration_before_search() {
    let (mut editor, scene, root) = setup();
    editor
        .edit_document(&scene, "subcell", |doc| {
            doc.add_record("Infantry", [20, 20], "Neutral", "E1")
        })
        .unwrap();
    let (doc, report) = run(
        &editor,
        &scene,
        json!({"op":"brush","section":"Infantry","type_id":"E1","path":[[20,20],[22,20]],"properties":{"fields":[{"index":5,"value":"1"}],"health":128}}),
    );
    assert_eq!(report["placed"], 3);
    for id in report["object_ids"].as_array().unwrap() {
        let record = doc.record(id.as_str().unwrap().parse().unwrap()).unwrap();
        assert_eq!(record.fields()[5], "1");
        assert_eq!(record.fields()[2], "128");
    }
    for properties in [
        json!({"health":300}),
        json!({"type_id":"E1"}),
        json!({"fields":[{"index":5,"value":"9"}]}),
    ] {
        let operation = op(
            json!({"op":"brush","section":"Infantry","type_id":"E1","path":[[65535,65535]],"properties":properties}),
        );
        let mut doc = editor.document().unwrap().fork();
        let before = doc.snapshot().bytes().unwrap();
        assert!(objects(&mut doc, &scene, &[operation], &scope(), &[]).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_budgets_expansion_and_bounds_skipped_details() {
    let (editor, scene, root) = setup();
    let operation =
        op(json!({"op":"brush","section":"Units","type_id":"HTNK","path":[[0,0],[65535,65535]]}));
    let mut doc = editor.document().unwrap().fork();
    let before = doc.snapshot().bytes().unwrap();
    let error = objects(&mut doc, &scene, &[operation], &scope(), &[]).unwrap_err();
    assert!(error.to_string().contains("4096"));
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    let (doc, report) = run(
        &editor,
        &scene,
        json!({"op":"brush","section":"Units","type_id":"HTNK","path":[[100,100],[150,100]]}),
    );
    assert_eq!(report["placed"], 0);
    assert_eq!(report["skipped"], 51);
    assert_eq!(report["skips"].as_array().unwrap().len(), 32);
    assert_eq!(report["skips_truncated"], 19);
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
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
            client: "object-brush-test".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}
fn ok(value: Json) -> Json {
    assert!(value.get("error").is_none(), "{value}");
    value
}

#[test]
fn brush_candidate_is_immutable_retryable_and_one_undo_step() {
    let (mut editor, scene, root) = setup();
    let mut agent = Agent::default();
    let before = bytes(&editor);
    let context = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":scope()}}),
    ));
    let arguments = json!({"context_id":context["context_ref"],"request_id":"brush-preview","mode":"preview","operations":[{"op":"brush","section":"Units","type_id":"HTNK","path":[[20,20],[24,20],[20,20]]}]});
    let plan = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        arguments.clone(),
    ));
    assert_eq!(bytes(&editor), before);
    assert_eq!(plan["results"][0]["placed"], 5);
    assert_eq!(
        ok(call(
            &mut agent,
            &mut editor,
            &scene,
            "objects_edit",
            arguments
        )),
        plan
    );
    let args = json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"brush-apply"});
    let applied = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        args.clone(),
    ));
    let after = bytes(&editor);
    assert_ne!(after, before);
    let token = editor.document().unwrap().history_token(false);
    assert_eq!(
        ok(call(&mut agent, &mut editor, &scene, "edit_apply", args)),
        applied
    );
    assert_eq!(bytes(&editor), after);
    assert_eq!(editor.document().unwrap().history_token(false), token);
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);
    editor.history(true, &scene);
    assert_eq!(bytes(&editor), after);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_never_silently_skips_scope_or_mission_policy_violations() {
    let (mut editor, scene, root) = setup();
    editor
        .edit_document(&scene, "mission cell", |doc| {
            doc.set_ini("CellTags", "20020", Some(b"TAG".to_vec()))
        })
        .unwrap();
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let context = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    ));
    let outside = call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"scope-deny","mode":"preview","operations":[{"op":"brush","section":"Units","type_id":"HTNK","path":[[20,20],[21,20]]}]}),
    );
    assert!(
        outside["error"]
            .to_string()
            .contains("scope_expansion_required"),
        "{outside}"
    );
    let protected = call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"mission-deny","mode":"preview","operations":[{"op":"brush","section":"Units","type_id":"HTNK","path":[[20,20]]}]}),
    );
    assert!(
        protected["error"]
            .to_string()
            .contains("mission_content_protected"),
        "{protected}"
    );
    assert_eq!(bytes(&editor), before);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_matches_gui_crossing_strokes_for_units_foundations_trees_and_subcells() {
    for (section, type_id, overlap, subcell) in [
        ("Units", "HTNK", false, 0),
        ("Units", "HTNK", true, 0),
        ("Structures", "BUILDING", true, 0),
        ("Terrain", "TREE01", true, 0),
        ("Infantry", "E1", false, 1),
    ] {
        let (mut editor, scene, root) = setup();
        editor
            .edit_document(&scene, "existing object", |doc| {
                doc.add_record(section, [22, 20], "Neutral", type_id)
            })
            .unwrap();
        let properties = if section == "Infantry" {
            json!({"fields":[{"index":5,"value":subcell.to_string()}]})
        } else {
            json!({})
        };
        let path = vec![[20, 20], [26, 20], [20, 20], [23, 23]];
        let (expected, _) = run(
            &editor,
            &scene,
            json!({"op":"brush","section":section,"type_id":type_id,"path":path,"allow_overlap":overlap,"properties":properties}),
        );
        editor.tool = crate::editing::Tool::Place;
        editor.section = section.into();
        editor.type_id = type_id.into();
        editor.owner = "Neutral".into();
        editor.infantry_subcell = subcell;
        editor.allow_overlap = overlap;
        for (index, &cell) in path.iter().enumerate() {
            editor.pointer(&scene, Some(cell), index == 0, true, false, None);
        }
        editor.pointer(&scene, path.last().copied(), false, false, true, None);
        assert_eq!(
            bytes(&editor),
            expected.snapshot().bytes().unwrap(),
            "{section} overlap={overlap}"
        );
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn fully_skipped_brush_apply_keeps_history_unchanged() {
    let (mut editor, scene, root) = setup();
    editor
        .edit_document(&scene, "existing object", |doc| {
            doc.add_record("Units", [20, 20], "Neutral", "HTNK")
        })
        .unwrap();
    let before = bytes(&editor);
    let token = editor.document().unwrap().history_token(false);
    let mut agent = Agent::default();
    let context = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":scope()}}),
    ));
    let result = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"noop-brush","mode":"apply","operations":[{"op":"brush","section":"Units","type_id":"HTNK","path":[[20,20],[20,20]]}]}),
    ));
    assert_eq!(result["changed_targets"], 0);
    assert!(result["transaction_ref"].is_null());
    assert_eq!(result["results"][0]["skipped"], 1);
    assert_eq!(bytes(&editor), before);
    assert_eq!(editor.document().unwrap().history_token(false), token);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_gate_wall_reconnections_share_the_placement_history_transaction() {
    let (mut editor, mut scene, root) = setup();
    let catalog = Arc::make_mut(&mut scene.catalog);
    catalog.overlays = vec!["WALL".into()];
    catalog.rules = IniFile::from_str("[WALL]\nWall=yes\n");
    catalog.wall_buildings.gdi_gate_one = Some("BUILDING".into());
    editor.attach(&scene);
    editor
        .edit_document(&scene, "wall fixture", |doc| {
            for cell in [[19, 21], [23, 21]] {
                doc.set(Target::Overlay(cell), Some(Value::Overlay(0, 0x20)))?;
            }
            Ok(())
        })
        .unwrap();
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let context = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":scope()}}),
    ));
    let result = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"gate-brush","mode":"apply","operations":[{"op":"brush","section":"Structures","type_id":"BUILDING","path":[[20,20],[21,20]],"auto_walls":true}]}),
    ));
    assert_eq!(result["results"][0]["placed"], 1);
    assert_eq!(editor.document().unwrap().overlay([19, 21]), (0, 0x22));
    assert_eq!(editor.document().unwrap().overlay([23, 21]), (0, 0x28));
    let after = bytes(&editor);
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);
    editor.history(true, &scene);
    assert_eq!(bytes(&editor), after);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn legacy_terrain_probe_does_not_reject_valid_path_because_scope_x_is_unrepresentable() {
    let (editor, scene, root) = setup();
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 160,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let bytes = String::from_utf8(bytes)
        .unwrap()
        .replace("NewINIFormat=4", "NewINIFormat=3")
        .into_bytes();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse("legacy-brush.map".into(), "test".into(), bytes)
            .unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    assert_eq!(doc.ini_text("Basic", "NewINIFormat"), "3");
    let scope = BTreeSet::from([[130, 31]]);
    assert!(doc.contains_cell([130, 31]));
    let operation = op(
        json!({"op":"brush","section":"Terrain","type_id":"TREE01","path":[[128,40],[125,40]],"allow_overlap":true}),
    );
    let report = objects(&mut doc, &scene, &[operation], &scope, &[])
        .unwrap()
        .remove(0);
    assert_eq!(report["placed"], 3);
    assert_eq!(report["skipped"], 1);
    assert_eq!(report["skip_counts"]["placement_invalid"], 1);
    assert_eq!(report["placements"][0]["cell"], json!([127, 40]));
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn brush_skips_included_foundations_and_never_materializes_or_writes_include_records() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let include_path = fixture.0.join("brush-include.ini");
    let include_bytes = b"[Structures]\n77=Neutral,BUILDING,256,20,20,0,None,0,0,1\n";
    std::fs::write(&include_path, include_bytes).unwrap();
    let mut map = ra2_map_document::new_map::NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    map.extend_from_slice(b"\n[$Include]\n0=brush-include.ini\n");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "brush-include.map",
        "test".into(),
        map,
        std::time::Instant::now(),
    )
    .unwrap();
    let catalog = Arc::make_mut(&mut scene.catalog);
    catalog
        .object_types
        .insert("Units".into(), vec!["HTNK".into()]);
    catalog.art = Arc::new(ArtRegistry::from_ini(&IniFile::from_str(
        "[BUILDING]\nFoundation=3x2\n",
    )));
    assert_eq!(scene.included_records().count(), 1);
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let before = bytes(&editor);
    let mut agent = Agent::default();
    let context = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":scope()}}),
    ));
    let plan = ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "objects_edit",
        json!({"context_id":context["context_ref"],"request_id":"include-brush-preview","mode":"preview","operations":[{"op":"brush","section":"Units","type_id":"HTNK","path":[[22,21],[24,21]]}]}),
    ));
    assert_eq!(plan["results"][0]["placed"], 2);
    assert_eq!(plan["results"][0]["skipped"], 1);
    assert_eq!(plan["results"][0]["skip_counts"]["placement_invalid"], 1);
    assert_eq!(bytes(&editor), before);
    ok(call(
        &mut agent,
        &mut editor,
        &scene,
        "edit_apply",
        json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"include-brush-apply"}),
    ));
    let doc = editor.document().unwrap();
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| r.section == "Units")
            .filter_map(|(_, r)| r.cell())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from([[23, 21], [24, 21]])
    );
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| r.section == "Structures")
            .count(),
        0
    );
    assert_eq!(std::fs::read(&include_path).unwrap(), include_bytes);
    editor.history(false, &scene);
    assert_eq!(bytes(&editor), before);
    assert_eq!(std::fs::read(&include_path).unwrap(), include_bytes);
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
