use super::*;

#[test]
fn live_and_prepared_pages_match_through_the_last_row_and_beyond() {
    let (_fixture, scene) = scene();
    let (mut editor, _, root) = crate::test_support::editor();
    editor.attach(&scene);
    let mut agent = Agent::default();
    let ctx = context(&mut agent, &mut editor, &scene);
    let candidate = json!({"plan_id": "prepared", "generation": 3});

    for (query, opcodes, has_parameter_type) in [
        (
            json!({"kind": "script_opcodes"}),
            mission::schema::scripts::opcodes().collect::<Vec<_>>(),
            false,
        ),
        (
            json!({"kind": "mission_opcodes", "list": "events"}),
            mission::schema::opcodes(true).collect::<Vec<_>>(),
            true,
        ),
    ] {
        let total = opcodes.len();
        for offset in [0, 2, total - 1, total, u32::MAX as usize] {
            let mut args = json!({
                "context_id": ctx["context_ref"], "query": query,
                "offset": offset, "limit": 2,
            });
            let live = invoke(
                &mut agent,
                &mut editor,
                &scene,
                "editor_query",
                args.clone(),
            );
            assert_eq!(live["document_id"], doc(&editor).unwrap().id.to_string());
            assert_eq!(
                live["document_revision"],
                doc(&editor).unwrap().edit_revision().to_string()
            );
            assert!(live["candidate"].is_null());
            assert_eq!(live["total"], total);
            let end = offset.saturating_add(2);
            assert_eq!(live["next_offset"], json!((end < total).then_some(end)));
            let items = live["items"].as_array().unwrap();
            assert_eq!(items.len(), total.saturating_sub(offset).min(2));
            for (row, opcode) in items.iter().zip(opcodes.iter().skip(offset)) {
                assert_eq!(row["opcode"], opcode.id);
                assert_eq!(row.get("parameter_type").is_some(), has_parameter_type);
            }

            args["candidate"] = candidate.clone();
            let request = serde_json::from_value(args).unwrap();
            let prepared = Agent::query_prepared_scene(&scene, &request).unwrap();
            for key in ["items", "total", "next_offset", "resource_revision"] {
                assert_eq!(prepared[key], live[key], "{query} offset {offset}, {key}");
            }
            assert_eq!(prepared["source"], "exact_prepared_document");
            assert_eq!(prepared["snapshot_id"], "prepared:3");
            assert_eq!(prepared["candidate"], candidate);
            assert_eq!(prepared.get("document_id"), Some(&Json::Null));
            assert_eq!(prepared.get("document_revision"), Some(&Json::Null));
        }
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlay_filter_pages_keep_catalog_indexes_and_sort_frames() {
    let (_fixture, mut scene) = scene();
    Arc::make_mut(&mut scene.catalog).overlays =
        vec!["GEM02".into(), "TIB01".into(), "GEM01".into()];
    let sprites = Arc::make_mut(&mut scene.sprites);
    let image = sprites
        .get("Terrain", "TREE01")
        .unwrap()
        .image
        .clone()
        .unwrap();
    sprites.overlay_frames = [
        (("GEM01".into(), 9), image.clone()),
        (("TIB01".into(), 3), image.clone()),
        (("GEM01".into(), 1), image),
    ]
    .into();
    let request = serde_json::from_value(json!({
        "context_id": "prepared", "offset": 1, "limit": 1,
        "query": {"kind": "overlay_types", "filter": "gEm"},
    }))
    .unwrap();
    let page = Agent::query_prepared_scene(&scene, &request).unwrap();
    assert_eq!(page["total"], 2);
    assert!(page["next_offset"].is_null());
    let row = &page["items"][0];
    assert_eq!(row["type_id"], "GEM01");
    assert_eq!(row["index"], 2);
    assert_eq!(row["prepared_frames"], json!([1, 9]));
}

#[test]
fn paged_package_export_matches_whole_package_base64() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let (_fixture, scene) = scene();
    let mut document = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let mut linked = String::from("<none>");
    for i in 0..20 {
        let id = format!("TR{i}");
        let header = format!("Neutral,{linked},{},0,1,1,1,0", "x".repeat(360));
        document
            .set_ini("Triggers", &id, Some(header.into_bytes()))
            .unwrap();
        document
            .set_ini("Events", &id, Some(b"0".to_vec()))
            .unwrap();
        document
            .set_ini("Actions", &id, Some(b"0".to_vec()))
            .unwrap();
        linked = id;
    }
    let bytes = mission::portable::Package::export(&document, &linked)
        .unwrap()
        .to_bytes()
        .unwrap();
    let expected = STANDARD.encode(&bytes);
    let chunks = expected.as_bytes().chunks(32_768);
    let count = chunks.len();
    assert!(count > 1);
    for (offset, expected) in chunks.enumerate() {
        let request = serde_json::from_value(json!({
            "context_id": "test", "offset": offset, "limit": 1,
            "query": {"kind": "mission_package_export", "trigger": linked},
        }))
        .unwrap();
        let page = query::run(&document, &scene, &request).unwrap();
        assert_eq!(page["total"], count);
        let row = &page["items"][0];
        assert_eq!(row["chunk"], offset);
        assert_eq!(row["chunks"], count);
        assert_eq!(row["byte_length"], bytes.len());
        assert_eq!(row["data_base64"].as_str().unwrap().as_bytes(), expected);
    }
}
