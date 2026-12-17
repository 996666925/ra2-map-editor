use super::*;

fn call(arguments: Value) -> Call {
    Call {
        client: "terrain-path-pages".into(),
        tool: "editor_map_view_state".into(),
        arguments,
    }
}

#[test]
fn long_gui_path_pages_reconstruct_every_vertex_and_reject_stale_content_without_edits() {
    let ctx = egui::Context::default();
    let (mut view, root) = crate::test_support::map_view();
    let scene = crate::test_support::terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    view.agent_view_edit(&[MapViewOperation::TerrainPath {
        operation: TerrainPathDraftOperation::New {
            start: [20, 20],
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
    let mut expected = vec![[20, 20]];
    for index in 0..300 {
        let cell = [21 + (index % 2) as u16, 20];
        view.editor.pointer(
            view.scene.as_ref().unwrap(),
            Some(cell),
            true,
            false,
            false,
            None,
        );
        expected.push(cell);
    }
    let mut surface = Surface::default();
    let initial = surface
        .handle_view(&call(json!({})), &mut view, &ctx)
        .unwrap();
    let summary = &initial["state"]["terrain_path"]["draft"];
    assert_eq!(summary["path_total"], expected.len());
    assert_eq!(summary["path_truncated"], true);
    assert_eq!(summary["path"], json!(&expected[..256]));
    let content = summary["content_id"].as_str().unwrap().to_owned();
    let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let revision = view.editor.document().unwrap().edit_revision();
    let undo = view.editor.document().unwrap().history_token(false);
    let dirty = view.editor.dirty();
    let mut restored = Vec::new();
    let mut offset = 0;
    loop {
        let page = surface
            .handle_view(
                &call(json!({"terrain_path":{
                    "content_id":content,"offset":offset,"limit":73
                }})),
                &mut view,
                &ctx,
            )
            .unwrap();
        assert_eq!(page["view_context_id"], initial["view_context_id"]);
        let page = &page["state"]["terrain_path"]["page"];
        assert_eq!(page["total"], expected.len());
        assert_eq!(page["content_id"], content);
        assert_eq!(page["offset"], offset);
        restored.extend(serde_json::from_value::<Vec<[u16; 2]>>(page["cells"].clone()).unwrap());
        let Some(next) = page["next_offset"].as_u64() else {
            break;
        };
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(restored, expected);
    let terminal = surface
        .handle_view(
            &call(json!({"terrain_path":{
                "content_id":content,"offset":expected.len(),"limit":1
            }})),
            &mut view,
            &ctx,
        )
        .unwrap();
    assert_eq!(
        terminal["state"]["terrain_path"]["page"]["cells"],
        json!([])
    );
    assert!(terminal["state"]["terrain_path"]["page"]["next_offset"].is_null());
    for query in [
        json!({"content_id":content,"offset":expected.len()+1,"limit":1}),
        json!({"content_id":content,"limit":0}),
        json!({"content_id":content,"limit":257}),
    ] {
        assert!(
            surface
                .handle_view(&call(json!({"terrain_path":query})), &mut view, &ctx)
                .is_err()
        );
    }
    let road = surface
        .handle_view(
            &call(json!({"terrain_path":{
                "content_id":content,"part":"accepted_road_path","offset":0,"limit":256
            }})),
            &mut view,
            &ctx,
        )
        .unwrap();
    assert_eq!(road["state"]["terrain_path"]["page"]["cells"], json!([]));
    assert_eq!(
        surface
            .handle_view(&call(json!({})), &mut view, &ctx)
            .unwrap(),
        initial
    );
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        bytes
    );
    assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
    assert_eq!(view.editor.document().unwrap().history_token(false), undo);
    assert_eq!(view.editor.dirty(), dirty);

    // Preserve the same geometry after an explicit edit/restore, but invalidate its old pages.
    view.agent_view_edit(&[MapViewOperation::TerrainPath {
        operation: TerrainPathDraftOperation::Truncate { keep: 256 },
    }])
    .unwrap();
    for cell in &expected[256..] {
        view.editor.pointer(
            view.scene.as_ref().unwrap(),
            Some(*cell),
            true,
            false,
            false,
            None,
        );
    }
    let after_aba = surface
        .handle_view(&call(json!({})), &mut view, &ctx)
        .unwrap();
    assert_eq!(
        after_aba["state"]["terrain_path"]["draft"]["path"],
        summary["path"]
    );
    assert_eq!(
        after_aba["state"]["terrain_path"]["draft"]["id"],
        summary["id"]
    );
    assert_ne!(
        after_aba["state"]["terrain_path"]["draft"]["content_id"],
        content
    );
    assert!(
        surface
            .handle_view(
                &call(json!({"terrain_path":{
                    "content_id":content,"offset":73,"limit":73
                }})),
                &mut view,
                &ctx
            )
            .is_err()
    );
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        bytes
    );
    assert_eq!(view.editor.document().unwrap().history_token(false), undo);
    drop(view);
    let _ = std::fs::remove_dir_all(root);
}
