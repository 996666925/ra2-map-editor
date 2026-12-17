use super::*;
use crate::{agent::Agent, editing::Editor};
use ra2_map_mcp::Call;
use std::time::Instant;

fn setup() -> (
    ra2_map_assets::test_support::Fixture,
    MapScene,
    Editor,
    std::path::PathBuf,
) {
    let fixture = ra2_map_assets::test_support::Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "water-path.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            level: 4,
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

fn invoke(
    agent: &mut Agent,
    editor: &mut Editor,
    scene: &MapScene,
    tool: &str,
    arguments: Json,
) -> Json {
    agent.handle(
        &Call {
            client: "water-path-test".into(),
            tool: tool.into(),
            arguments,
        },
        editor,
        scene,
    )
}

#[test]
fn water_paths_preview_and_apply_match_gui_planners_and_undo_once() {
    for (kind, path) in [
        (
            "water_polyline",
            vec![[60, 60], [78, 60], [78, 66], [69, 66], [69, 78], [60, 78]],
        ),
        (
            "water_outline",
            vec![
                [60, 70],
                [63, 65],
                [68, 61],
                [72, 60],
                [75, 63],
                [79, 65],
                [81, 70],
                [80, 74],
                [76, 78],
                [71, 80],
                [66, 78],
                [62, 75],
            ],
        ),
    ] {
        let (_fixture, scene, mut editor, root) = setup();
        let before = editor.document().unwrap().snapshot().bytes().unwrap();
        let mut expected = editor.document().unwrap().fork();
        let plan = if kind == "water_polyline" {
            shore_tools::polyline(&expected, &scene, &path).unwrap()
        } else {
            shore_tools::outline(&expected, &scene, &path).unwrap()
        };
        assert!(!plan.edits.is_empty());
        let scope: Vec<_> = plan.edits.keys().copied().collect();
        plan.apply(&mut expected).unwrap();
        let after = expected.snapshot().bytes().unwrap();
        let mut agent = Agent::default();
        let context = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "editor_get_context",
            json!({"scope":{"cells":scope}}),
        );
        assert!(context.get("error").is_none(), "{context}");
        let prepared = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "terrain_edit",
            json!({"context_id":context["context_ref"],"request_id":"water-preview","mode":"preview","operations":[{"op":kind,"path":path}]}),
        );
        assert!(prepared.get("error").is_none(), "{prepared}");
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let applied = invoke(
            &mut agent,
            &mut editor,
            &scene,
            "edit_apply",
            json!({"plan_id":prepared["plan_id"],"generation":1,"request_id":"water-apply"}),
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
fn water_paths_enforce_scope_and_reject_invalid_batches_without_publishing() {
    let (_fixture, scene, mut editor, root) = setup();
    let before = editor.document().unwrap().snapshot().bytes().unwrap();
    let mut agent = Agent::default();
    let context = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "editor_get_context",
        json!({"scope":{"cells":[[60,60]]}}),
    );
    assert!(context.get("error").is_none(), "{context}");
    let valid = json!({"op":"water_polyline","path":[[60,60],[78,60],[78,78],[60,78]]});
    let mut arguments = json!({"context_id":context["context_ref"],"request_id":"water-strict","mode":"preview","operations":[valid.clone()]});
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
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    arguments["request_id"] = json!("water-expanded");
    arguments["scope_policy"] = json!("expand");
    let expanded = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        arguments.clone(),
    );
    assert!(expanded.get("error").is_none(), "{expanded}");
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    arguments["request_id"] = json!("water-invalid-batch");
    arguments["mode"] = json!("apply");
    arguments["operations"] =
        json!([valid, {"op":"water_polyline","path":[[60,60],[78,78],[60,78],[78,60]]}]);
    let invalid = invoke(
        &mut agent,
        &mut editor,
        &scene,
        "terrain_edit",
        arguments.clone(),
    );
    assert!(invalid.get("error").is_some(), "{invalid}");
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    arguments["request_id"] = json!("water-too-short");
    arguments["operations"] = json!([{"op":"water_outline","path":[[60,60],[78,60]]}]);
    let too_short = invoke(&mut agent, &mut editor, &scene, "terrain_edit", arguments);
    assert!(too_short.get("error").is_some(), "{too_short}");
    assert_eq!(
        editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(editor);
    let _ = std::fs::remove_dir_all(root);
}
