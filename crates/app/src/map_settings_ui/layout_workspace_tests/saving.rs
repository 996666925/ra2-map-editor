use super::*;

#[test]
fn focused_save_flushes_to_document_and_disk_with_multicomponent_workspace_captures() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    assert_eq!(
        harness.state().form.ui_layout.as_ref().unwrap().parts.len(),
        8
    );
    let before = bytes(&harness);
    for (size, filename) in [
        ([1280., 800.], "workspace-template-1280x800.png"),
        ([900., 600.], "workspace-template-900x600.png"),
    ] {
        harness.set_size(size.into());
        harness.run();
        for label in [
            "组件层级",
            "属性",
            "保存地图",
            "选择组件 Card",
            "选择组件 Metrics",
        ] {
            assert!(
                harness.query_by_label(label).is_some(),
                "missing {label} at {size:?}"
            );
        }
        let canvas = response_rect(
            &harness,
            egui::Id::unique(("map-interface-preview-part", 0usize)),
        );
        let name = harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称")
            .rect();
        let search = harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索组件")
            .rect();
        assert!(
            search.right() < canvas.left(),
            "tree must remain left of canvas at {size:?}"
        );
        assert!(
            canvas.right() < name.left(),
            "inspector must remain right of canvas at {size:?}"
        );
        assert!(
            name.right() <= size[0] && name.width() > 100.,
            "inspector field clipped at {size:?}"
        );
        #[cfg(feature = "ui-test-video")]
        {
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
            std::fs::create_dir_all(&output).unwrap();
            harness
                .render()
                .unwrap()
                .save(output.join(filename))
                .unwrap();
        }
        #[cfg(not(feature = "ui-test-video"))]
        let _ = filename;
        assert_eq!(
            bytes(&harness),
            before,
            "window resizing must not edit the document"
        );
    }
    harness.set_size([1280., 800.].into());
    harness.run();
    replace_input(&mut harness, "按钮文字", "部署增援：准备就绪");
    assert_eq!(bytes(&harness), before);
    assert_eq!(harness.state().editor.save_request(), None);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(harness.state_mut().editor.take_save_request(), Some(false));
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Label"),
        "部署增援：准备就绪"
    );
    assert_eq!(
        harness.state().form.ui_layout,
        harness.state().form.original_ui_layout
    );
    assert_unknown_fields(doc(&harness));
    let saved_bytes = bytes(&harness);
    let path = harness.state().root.join("workspace-template.map");
    let ctx = harness.ctx.clone();
    // This fixture has no installed game resources for the preview publisher.
    // Exercise the real snapshot validator and background disk writer directly.
    harness
        .state()
        .editor
        .io
        .send(ra2_map_io::editor_io::Job::Save {
            directory: None,
            source: None,
            snapshot: doc(&harness).snapshot(),
            path: path.clone(),
            expected: ra2_map_io::editor_io::Expected::Exact(None),
        })
        .unwrap();
    harness.state_mut().editor.saving = true;
    assert!(harness.state().editor.saving);
    let deadline = Instant::now() + Duration::from_secs(10);
    while harness.state().editor.saving {
        harness.state_mut().editor.poll(&ctx);
        assert!(
            Instant::now() < deadline,
            "save timed out: {}",
            harness.state().editor.status
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        harness.state().editor.saved,
        "save failed: {}",
        harness.state().editor.status
    );
    let disk = std::fs::read(&path).unwrap();
    let published_bytes = ra2_map_document::digest::embed(&saved_bytes).unwrap();
    assert_eq!(disk, published_bytes);
    // The derived footer belongs to the saved file, not the undo snapshot.
    assert_eq!(bytes(&harness), saved_bytes);
    let map = ra2_map_io::editor_io::validate(&disk).unwrap();
    let reopened =
        MapDocument::new(ra2_map_document::document::Baseline::parse(disk.into(), &map).unwrap());
    assert_eq!(
        reopened.ini_text("VeraUI.Card", "Label"),
        "部署增援：准备就绪"
    );
    assert_eq!(
        reopened.ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction,Counter"
    );
    assert_unknown_fields(&reopened);
    assert!(!doc(&harness).dirty());
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert!(
        doc(&harness).dirty(),
        "undo must move away from the saved native state"
    );
    assert_eq!(std::fs::read(&path).unwrap(), published_bytes);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), saved_bytes);
    assert!(!doc(&harness).dirty());
    finish(harness);
}

#[test]
fn final_text_and_save_in_one_frame_keeps_the_final_input() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    replace_input(&mut harness, "按钮文字", "部署");
    harness.event(egui::Event::Text("：已就绪".into()));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Label"),
        "部署：已就绪"
    );
    assert_eq!(harness.state().editor.save_request(), Some(false));
    finish(harness);
}
