use super::*;

impl MapView {
    // In-memory import receipt for the app surface routing test; no path is read.
    pub(crate) fn agent_fixture_composition_retained_source(
        &mut self,
        client: &str,
        path: &str,
    ) -> usize {
        let document = self.editor.document().unwrap();
        let bytes = document.snapshot().bytes().unwrap();
        let provenance = SourceProvenance::new(path.into(), &bytes).unwrap();
        let output = serde_json::to_value(&provenance).unwrap();
        let management = &mut self.workbench.management;
        let workspace = management.workspace.as_mut().unwrap();
        workspace
            .import_with_provenance("retained-source.map".into(), document, provenance)
            .unwrap();
        let index = workspace.pieces.len() - 1;
        management.changed();
        management.agent_jobs.push_back(serde_json::json!({
            "client":client,"job_id":"retained-import","operation":"import","status":"complete","output":output
        }));
        index
    }
}

#[test]
fn layer_page_bounds_source_display_and_layer_pack_keeps_full_provenance() {
    let (mut view, ctx, _fixture, root) = setup(None);
    let source = doc(20, 20, 0, "TEMPERATE");
    let path = format!("H:\\{}\\source.map", "很长的来源目录".repeat(60));
    let provenance =
        SourceProvenance::new(path.clone(), &source.snapshot().bytes().unwrap()).unwrap();
    let workspace = view.workbench.management.workspace.as_mut().unwrap();
    workspace
        .import_with_provenance("long source".into(), &source, provenance)
        .unwrap();
    let index = workspace.pieces.len() - 1;
    let page = view.agent_composition_page(index, 10).unwrap();
    let display = &page["layers"]["items"][0]["provenance"];
    assert_eq!(display["source_truncated"], true);
    assert_eq!(display["source"].as_str().unwrap().chars().count(), 240);
    assert!(serde_json::to_vec(&page).unwrap().len() <= 1800);
    let digest = vera20k_core::util::sha256::sha256_hex(path.as_bytes());
    assert_eq!(display["source_content_id"], digest);
    assert_eq!(display["source_total_utf8_bytes"], path.len());
    let mut request: ra2_map_mcp::contracts::CompositionSourcePage =
        serde_json::from_value(display["source_read"]["arguments"]["source_page"].clone()).unwrap();
    request.limit = 127;
    let before = view.agent_composition_state(&ctx);
    let before_bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut collected = String::new();
    let mut pages = 0;
    loop {
        let page = view.agent_composition_source_page(&request).unwrap();
        let text = page["text"].as_str().unwrap();
        assert_eq!(page["content_id"], digest);
        assert_eq!(page["full_sha256"], digest);
        assert_eq!(page["total_utf8_bytes"], path.len());
        assert_eq!(page["offset_units"], "utf8_bytes");
        assert_eq!(page["offset"], collected.len());
        assert_eq!(page["utf8_bytes"], text.len());
        assert!(text.len() <= usize::from(request.limit));
        collected.push_str(text);
        pages += 1;
        let Some(next) = page["next_offset"].as_u64() else {
            assert!(page["next_arguments"].is_null());
            break;
        };
        assert!(next > request.offset);
        assert_eq!(next as usize, collected.len());
        request = serde_json::from_value(page["next_arguments"]["source_page"].clone()).unwrap();
        assert_eq!(request.offset, next);
    }
    assert!(pages > 1);
    assert_eq!(collected, path);
    assert_eq!(view.agent_composition_state(&ctx), before);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before_bytes
    );
    let composition = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .compose(&Default::default())
        .unwrap();
    let (parsed, _) =
        SourceMap::parse("saved.map".into(), "test".into(), composition.bytes).unwrap();
    let (restored, _) = Workspace::restore(&MapDocument::new(parsed.edit_base.unwrap()))
        .unwrap()
        .unwrap();
    assert_eq!(
        restored.pieces[index].provenance.as_ref().unwrap().source,
        path
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn source_pages_reject_changed_paths_reordered_indices_and_invalid_utf8_offsets() {
    use ra2_map_mcp::contracts::CompositionSourcePage;
    let (mut view, _ctx, _fixture, root) = setup(None);
    let source = doc(20, 20, 0, "TEMPERATE");
    let path = format!("H:\\{}\\source.map", "中文目录".repeat(80));
    let bytes = source.snapshot().bytes().unwrap();
    let workspace = view.workbench.management.workspace.as_mut().unwrap();
    let index = workspace.pieces.len();
    workspace
        .import_with_provenance(
            "source".into(),
            &source,
            SourceProvenance::new(path.clone(), &bytes).unwrap(),
        )
        .unwrap();
    workspace
        .import_with_provenance(
            "another".into(),
            &source,
            SourceProvenance::new("H:\\another.map".into(), &bytes).unwrap(),
        )
        .unwrap();
    let request = CompositionSourcePage {
        layer_index: index,
        content_id: vera20k_core::util::sha256::sha256_hex(path.as_bytes()),
        offset: 0,
        limit: 4,
    };
    assert!(
        !view.agent_composition_source_page(&request).unwrap()["text"]
            .as_str()
            .unwrap()
            .is_empty()
    );
    for invalid in [
        CompositionSourcePage {
            limit: 3,
            ..request.clone()
        },
        CompositionSourcePage {
            limit: 2049,
            ..request.clone()
        },
        CompositionSourcePage {
            offset: 4,
            ..request.clone()
        },
        CompositionSourcePage {
            offset: u64::MAX,
            ..request.clone()
        },
        CompositionSourcePage {
            layer_index: usize::MAX,
            ..request.clone()
        },
        CompositionSourcePage {
            content_id: "0".repeat(64),
            ..request.clone()
        },
    ] {
        assert!(view.agent_composition_source_page(&invalid).is_err());
    }
    let at_end = view
        .agent_composition_source_page(&CompositionSourcePage {
            offset: path.len() as u64,
            ..request.clone()
        })
        .unwrap();
    assert_eq!(at_end["text"], "");
    assert_eq!(at_end["utf8_bytes"], 0);
    assert!(at_end["next_offset"].is_null());
    view.workbench.management.workspace.as_mut().unwrap().pieces[index]
        .provenance
        .as_mut()
        .unwrap()
        .source = "changed source".into();
    assert!(view.agent_composition_source_page(&request).is_err());
    view.workbench.management.workspace.as_mut().unwrap().pieces[index]
        .provenance
        .as_mut()
        .unwrap()
        .source = path;
    view.workbench
        .management
        .layer_commands(&[LayerCommand::Reorder {
            index,
            to: index + 1,
        }])
        .unwrap();
    assert!(view.agent_composition_source_page(&request).is_err());
    let moved = CompositionSourcePage {
        layer_index: index + 1,
        ..request
    };
    assert!(view.agent_composition_source_page(&moved).is_ok());
    let page = view.agent_composition_page(index + 1, 1).unwrap();
    assert_eq!(
        page["layers"]["items"][0]["provenance"]["source_content_id"],
        moved.content_id
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn gui_import_source_preserves_read_provenance_after_source_change_and_pack_restore() {
    let (mut view, _ctx, _fixture, root) = setup(None);
    let source = root.join("原始来源.map");
    let bytes = doc(20, 20, 2, "TEMPERATE").snapshot().bytes().unwrap();
    std::fs::write(&source, &bytes).unwrap();
    let m = &mut view.workbench.management;
    m.import_source(&source, false).unwrap();
    let index = m.selected;
    let provenance = m.workspace.as_ref().unwrap().pieces[index]
        .provenance
        .clone()
        .unwrap();
    assert_eq!(provenance.source, source.display().to_string());
    assert_eq!(provenance.byte_length, bytes.len() as u64);
    assert_eq!(
        provenance.source_sha256,
        vera20k_core::util::sha256::sha256_hex(&bytes)
    );
    std::fs::write(&source, b"replaced after import").unwrap();
    m.layer_commands(&[
        LayerCommand::Rename {
            index,
            name: "renamed".into(),
        },
        LayerCommand::Offset {
            index,
            value: [-5, 6],
        },
    ])
    .unwrap();
    let composition = m
        .workspace
        .as_ref()
        .unwrap()
        .compose(&Default::default())
        .unwrap();
    std::fs::remove_file(&source).unwrap();
    let (parsed, _) =
        SourceMap::parse("saved.map".into(), "test".into(), composition.bytes).unwrap();
    let reopened = MapDocument::new(parsed.edit_base.unwrap());
    let (restored, _) = Workspace::restore(&reopened).unwrap().unwrap();
    assert_eq!(
        restored.pieces[index].provenance.as_ref(),
        Some(&provenance)
    );
    assert_eq!(restored.pieces[index].name, "renamed");
    assert_eq!(restored.pieces[index].offset, [-5, 6]);
    view.workbench.management.workspace = Some(restored);
    let layer_page = view.agent_composition_page(index, 1).unwrap();
    let source_page = &layer_page["layers"]["items"][0]["provenance"];
    assert_eq!(source_page["source"], provenance.source);
    assert_eq!(source_page["source_sha256"], provenance.source_sha256);
    assert_eq!(source_page["byte_length"], provenance.byte_length);
    assert_eq!(source_page["source_truncated"], false);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_layer_commands_are_atomic_keep_selection_and_preserve_document() {
    let (mut view, ctx, _fixture, root) = setup(None);
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let m = &mut view.workbench.management;
    m.import_document("third.map".into(), &doc(20, 20, 0, "TEMPERATE"))
        .unwrap();
    let initial = m
        .workspace
        .as_ref()
        .unwrap()
        .pieces
        .iter()
        .map(|p| (p.name.clone(), p.offset, Arc::as_ptr(&p.clip)))
        .collect::<Vec<_>>();
    let revision = m.revision;
    let selected = m.selected;
    assert!(
        m.layer_commands(&[
            LayerCommand::Offset {
                index: 1,
                value: [99, 88]
            },
            LayerCommand::Remove(0)
        ])
        .is_err()
    );
    assert_eq!(m.revision, revision);
    assert_eq!(m.selected, selected);
    assert_eq!(
        m.workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| (p.name.clone(), p.offset, Arc::as_ptr(&p.clip)))
            .collect::<Vec<_>>(),
        initial
    );
    for bad in [
        LayerCommand::Offset {
            index: 1,
            value: [1025, 0],
        },
        LayerCommand::Select(99),
        LayerCommand::Reorder { index: 1, to: 0 },
        LayerCommand::Rename {
            index: 1,
            name: "bad\nname".into(),
        },
    ] {
        assert!(m.layer_commands(&[bad]).is_err());
        assert_eq!(m.revision, revision);
    }
    m.layer_commands(&[LayerCommand::Select(1)]).unwrap();
    assert_eq!(m.revision, revision);
    m.layer_commands(&[
        LayerCommand::Rename {
            index: 1,
            name: "中文图层".into(),
        },
        LayerCommand::Offset {
            index: 1,
            value: [-40, 35],
        },
        LayerCommand::Reorder { index: 1, to: 2 },
    ])
    .unwrap();
    assert_eq!(m.revision, revision + 1);
    assert_eq!(m.selected, 2);
    let piece = &m.workspace.as_ref().unwrap().pieces[2];
    assert_eq!(piece.name, "中文图层");
    assert_eq!(piece.offset, [-40, 35]);
    assert_eq!(Arc::as_ptr(&piece.clip), initial[1].2);
    m.layer_commands(&[LayerCommand::Remove(1)]).unwrap();
    assert_eq!(m.selected, 1);
    assert_eq!(m.workspace.as_ref().unwrap().pieces.len(), 2);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(ctx);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shared_rename_is_not_lost_by_unchanged_layout_shortcut_and_survives_map_pack_restore() {
    let (mut view, ctx, _fixture, root) = setup(None);
    view.workbench
        .management
        .layer_commands(&[LayerCommand::Remove(1)])
        .unwrap();
    assert!(
        view.workbench
            .management
            .layout_unchanged(view.editor.document().unwrap())
    );
    view.workbench
        .management
        .layer_commands(&[LayerCommand::Rename {
            index: 0,
            name: "改名基础地图".into(),
        }])
        .unwrap();
    assert!(
        !view
            .workbench
            .management
            .layout_unchanged(view.editor.document().unwrap())
    );
    view.workbench.management.apply_requested = true;
    view.workbench.management.dirty = true;
    settle(&mut view, &ctx, None);
    let restored = Workspace::restore(view.editor.document().unwrap())
        .unwrap()
        .unwrap()
        .0;
    assert_eq!(restored.pieces[0].name, "改名基础地图");
    assert!(!view.workbench.management.open);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
