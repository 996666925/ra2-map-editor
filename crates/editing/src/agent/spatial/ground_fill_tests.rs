use super::*;
use crate::{agent::Agent, editing::Editor};
use ra2_map_mcp::Call;
use std::time::Instant;

fn setup() -> (
    ra2_map_assets::test_support::Fixture,
    MapScene,
    Editor,
    std::path::PathBuf,
    i32,
) {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    std::fs::write(fixture.0.join("temperatmd.ini"), b"[General]\nClearTile=0\nSandTile=1\n[TileSet0000]\nSetName=Clear\nFileName=clear\nTilesInSet=1\n[TileSet0001]\nSetName=Sand\nFileName=sand\nTilesInSet=1\n").unwrap();
    std::fs::copy(fixture.0.join("clear01.tem"), fixture.0.join("sand01.tem")).unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "ground-fill.map",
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
    let material = scene
        .brushes
        .iter()
        .find(|brush| brush.key.tile_id == 1 && brush.key.sub_tile == 0)
        .unwrap()
        .raw;
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    (fixture, scene, editor, root, material)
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
            client: "ground-fill-test".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}

#[test]
fn ground_fill_matches_gui_preview_scope_expansion_apply_and_single_undo() {
    for auto_lat in [false, true] {
        let (_fixture, scene, mut editor, root, material) = setup();
        let seed = [20, 20];
        let before = editor.document().unwrap().snapshot().bytes().unwrap();
        let mut expected = editor.document().unwrap().fork();
        let selected = fill_tools::connected(&expected, &scene, seed).unwrap();
        assert!(selected.len() > 1);
        let brush = scene
            .brushes
            .iter()
            .find(|brush| brush.raw == material && brush.key.sub_tile == 0)
            .unwrap();
        fill_tools::plan(&expected, &scene, brush, selected, auto_lat)
            .unwrap()
            .apply(&mut expected)
            .unwrap();
        let after = expected.snapshot().bytes().unwrap();
        assert_ne!(after, before);
        let mut agent = Agent::default();
        let context = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_get_context",
            json!({"scope":{"cells":[seed]}}),
        );
        assert!(context.get("error").is_none(), "{context}");
        let mut arguments = json!({"context_id":context["context_ref"],"request_id":"ground-strict","mode":"preview","operations":[{"op":"ground_fill","seed":seed,"material":material,"auto_lat":auto_lat}]});
        let strict = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            arguments.clone(),
        );
        assert!(
            strict["error"]["message"]
                .as_str()
                .unwrap()
                .contains("scope_expansion_required"),
            "{strict}"
        );
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        arguments["request_id"] = json!("ground-expand-protected");
        arguments["scope_policy"] = json!("expand");
        let protected = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            arguments.clone(),
        );
        assert!(
            protected["error"]["message"]
                .as_str()
                .unwrap()
                .contains("mission_content_protected"),
            "{protected}"
        );
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        arguments["request_id"] = json!("ground-expand-allowed");
        arguments["protection_policy"] = json!("allow_mission");
        let preview = invoke(&mut agent, &mut editor, &scene, "terrain_edit", arguments);
        assert!(preview.get("error").is_none(), "{preview}");
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let applied = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "edit_apply",
            json!({"plan_id":preview["plan_id"],"generation":1,"request_id":"ground-apply"}),
        );
        assert!(applied.get("error").is_none(), "{applied}");
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            after
        );
        editor.history(false, &scene);
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}

#[test]
fn ground_fill_rejects_bad_seeds_materials_and_batches_without_publication() {
    let (_fixture, scene, mut editor, root, material) = setup();
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[20,20]]}}),
    );
    assert!(context.get("error").is_none(), "{context}");
    for (request_id, operations) in [
        (
            "ground-outside-seed",
            json!([{"op":"ground_fill","seed":[21,20],"material":material}]),
        ),
        (
            "ground-invalid-seed",
            json!([{"op":"ground_fill","seed":[0,0],"material":material}]),
        ),
        (
            "ground-unknown-material",
            json!([{"op":"ground_fill","seed":[20,20],"material":i32::MAX}]),
        ),
        (
            "ground-invalid-batch",
            json!([{"op":"ground_fill","seed":[20,20],"material":material},{"op":"ground_fill","seed":[20,20],"material":i32::MAX}]),
        ),
    ] {
        let result = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            json!({"context_id":context["context_ref"],"request_id":request_id,"mode":"apply","scope_policy":"expand","operations":operations}),
        );
        assert!(result.get("error").is_some(), "{request_id}: {result}");
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
    }
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ground_fill_rectangle_rejection_suggests_bounded_ground_without_changing_history() {
    for mode in ["preview", "apply"] {
        let (_fixture, scene, mut editor, root, material) = setup();
        let mut agent = Agent::default();
        let context = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_get_context",
            json!({"scope":{"rectangle":[[17,18],[18,19]]}}),
        );
        assert!(context.get("error").is_none(), "{context}");
        assert!(
            context["ground_authoring"]
                .as_str()
                .unwrap()
                .contains("ground_fill")
        );
        let selected = BTreeSet::from([[17, 18], [17, 19], [18, 18], [18, 19]]);
        let before = editor.document().unwrap().fork();
        let history = before.history_token(false);
        let connected = fill_tools::connected(&before, &scene, [17, 18]).unwrap();
        assert!(connected.len() > selected.len());
        let original = json!({"context_id":context["context_ref"],"request_id":"rectangle-flood","mode":mode,"operations":[{"op":"ground_fill","seed":[17,18],"material":material,"auto_lat":false}]});
        let rejected = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            original.clone(),
        );
        ra2_map_mcp::tools::validate_output("terrain_edit", &rejected).unwrap();
        let error = &rejected["error"];
        assert_eq!(error["reason"], "scope_expansion_required");
        assert_eq!(error["scope_cells"], selected.len());
        assert!(error["outside_scope_cells"].as_u64().unwrap() > 0);
        assert_eq!(
            error["changed_cells"].as_u64().unwrap(),
            error["outside_scope_cells"].as_u64().unwrap() + selected.len() as u64
        );
        assert!(error["conflict_cells"].as_array().unwrap().len() <= 12);
        assert!(error["message"].as_str().unwrap().contains("does not clip"));
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before.snapshot().bytes().unwrap()
        );
        assert_eq!(editor.document().unwrap().history_token(false), history);
        assert!(agent.plans.is_empty());
        assert_eq!(
            invoke(
                &mut agent,
                &mut editor,
                &scene,
                "terrain_edit",
                original.clone()
            ),
            rejected
        );
        let replacement = &error["suggested_operations"][0];
        assert_eq!(replacement["operation_index"], 0);
        assert_eq!(
            replacement["operation"],
            json!({"op":"ground","material":material,"auto_lat":false})
        );
        let mut corrected = original;
        corrected["request_id"] = json!("rectangle-ground");
        corrected["mode"] = json!("apply");
        corrected["operations"][0] = replacement["operation"].clone();
        ra2_map_mcp::tools::validate("terrain_edit", &corrected).unwrap();
        let applied = invoke(&mut agent, &mut editor, &scene, "terrain_edit", corrected);
        assert!(applied.get("error").is_none(), "{applied}");
        assert_eq!(applied["applied"], true);
        let after = editor.document().unwrap();
        for at in connected {
            if selected.contains(&at) {
                assert_eq!(after.terrain(at).unwrap().tile, material);
            } else {
                assert_eq!(after.terrain(at), before.terrain(at), "outside cell {at:?}");
            }
        }
        editor.history(false, &scene);
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before.snapshot().bytes().unwrap()
        );
        drop(editor);
        let _ = std::fs::remove_dir_all(root);
    }
}
