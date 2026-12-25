use super::*;

#[test]
fn png_import_registers_map_resources_selects_art_and_preserves_native_history() {
    use crate::map_ui_layout::art_import;
    use ra2_map_assets::{assets::Install, map_resources::MapResources, ui_art::ArtPreview};
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    open_art_picker(&mut harness);
    assert!(
        harness
            .get_by_label("导入图片…")
            .accesskit_node()
            .is_disabled()
    );
    harness.get_by_label("关闭素材选择").click();
    harness.run();
    let root = harness.state().root.clone();
    let map = root.join("mission.yrm");
    let before = bytes(&harness);
    std::fs::write(&map, &before).unwrap();
    harness
        .state_mut()
        .editor
        .set_target_for_test(Some(map.clone()));
    let source = root.join("透明图标.png");
    let mut rgba = Vec::new();
    for y in 0..40 {
        for x in 0..96 {
            rgba.extend(if x < 4 || y < 4 {
                [0, 0, 0, 0]
            } else {
                [255, 0, 255, 128]
            });
        }
    }
    image::save_buffer_with_format(
        &source,
        &rgba,
        96,
        40,
        image::ColorType::Rgba8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let original_png = std::fs::read(&source).unwrap();
    harness.run();
    open_art_picker(&mut harness);
    assert!(
        !harness
            .get_by_label("导入图片…")
            .accesskit_node()
            .is_disabled()
    );
    let button = harness.get_by_label("导入图片…").rect();
    assert!(button.left() >= 0. && button.right() <= 1280.);
    harness.get_by_label("关闭素材选择").click();
    harness.run();
    // Simulate the native file chooser result, through the same request boundary.
    let part = harness.state().form.ui_layout.as_ref().unwrap().parts[0].clone();
    assert!(art_import::queue(&harness.ctx, &part, source.clone()));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        harness.step();
        if !doc(&harness).ini_text("VeraUI.Card", "Art").is_empty() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "import never completed"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    harness.run();
    let imported = doc(&harness).ini_text("VeraUI.Card", "Art");
    assert!(imported.ends_with(".png") && imported.is_ascii());
    let status = |h: &WorkspaceHarness| {
        crate::map_ui_layout::view::selected_geometry(
            &h.ctx,
            h.state().form.ui_layout.as_ref().unwrap(),
            Some(&h.state().scene.mission_resources),
        )
        .unwrap()
        .unwrap()
        .art_status
    };
    assert_eq!(status(&harness), "pending");
    assert!(
        harness
            .query_by_label(&format!("无法预览图像 {imported}"))
            .is_none()
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Height"), "64");
    let folder = harness
        .state_mut()
        .form
        .take_layout_art_resources()
        .expect("resource refresh requested");
    assert_eq!(std::fs::read(folder.join(&imported)).unwrap(), original_png);
    assert!(
        harness
            .state_mut()
            .form
            .take_layout_art_resources()
            .is_none()
    );
    assert_eq!(
        std::fs::read(&map).unwrap(),
        before,
        "only explicit Save writes the map"
    );
    assert_eq!(std::fs::read(&source).unwrap(), original_png);
    assert_unknown_fields(doc(&harness));
    assert_eq!(doc(&harness).undo_name(), Some("地图界面布局"));
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(
        folder.join(&imported).exists(),
        "undoing Art must not delete shared resources"
    );
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    // Mirror the production resource refresh and verify browser + canvas use
    // the imported PNG from the saved sidecar, without an editor-only overlay.
    let game = ra2_map_assets::test_support::Fixture::new();
    // Empty, valid MIX headers provide the stock archive chain while loose
    // synthetic theater files supply the real resource loader's inputs.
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
        std::fs::write(game.0.join(name), [0u8; 10]).unwrap();
    }
    let install =
        Install::open_with_resources(&game.0, MapResources::read(&map).unwrap(), &|| false)
            .unwrap();
    let resources = install.mission_resources();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        match resources.ui_art.request(&imported, &harness.ctx) {
            ArtPreview::Ready(image) => {
                assert_eq!(image.original_size, [96, 40]);
                assert_eq!(image.image.pixels()[0].a(), 0);
                assert_eq!(image.image.pixels()[500].a(), 128);
                break;
            }
            ArtPreview::Unavailable => panic!("imported PNG missing"),
            ArtPreview::Pending => {
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
    harness.state_mut().scene.mission_resources = resources;
    harness.run();
    select(&mut harness, "Card");
    assert_eq!(status(&harness), "ready");
    assert!(
        harness
            .query_by_label(&format!("图像预览 {imported}"))
            .is_some()
    );
    let rect = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    );
    assert!(harness.output().shapes.iter().any(|shape| matches!(
        &shape.shape,
        egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
            && (mesh.calc_bounds().min - rect.min).length() < 0.1
            && (mesh.calc_bounds().max - rect.max).length() < 0.1
    )));
    open_art_picker(&mut harness);
    harness.get_by_label(&format!("选择图像 {imported}"));
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("png-import-picker.png"))
            .unwrap();
    }
    finish(harness);
}

#[test]
fn invalid_png_reports_an_error_without_changing_map_or_history() {
    use crate::map_ui_layout::art_import;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    let root = harness.state().root.clone();
    let map = root.join("mission.yrm");
    let before = bytes(&harness);
    std::fs::write(&map, &before).unwrap();
    harness
        .state_mut()
        .editor
        .set_target_for_test(Some(map.clone()));
    let source = root.join("broken.png");
    std::fs::write(&source, b"broken PNG").unwrap();
    harness.run();
    let part = harness.state().form.ui_layout.as_ref().unwrap().parts[0].clone();
    assert!(art_import::queue(&harness.ctx, &part, source));
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        harness.step();
        if harness.query_by_label("导入图片失败").is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "import error never appeared"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(!ra2_map_assets::map_resources::MapResources::sidecar(&map).exists());
    assert!(
        harness
            .state_mut()
            .form
            .take_layout_art_resources()
            .is_none()
    );
    harness.get_by_label("关闭").click();
    harness.run();
    assert!(harness.query_by_label("导入图片失败").is_none());
    finish(harness);
}

#[test]
fn pending_png_import_blocks_save_as_navigation_and_queued_history_commands() {
    use crate::map_ui_layout::art_import;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    let map = harness.state().root.join("mission.yrm");
    let before = bytes(&harness);
    std::fs::write(&map, &before).unwrap();
    harness
        .state_mut()
        .editor
        .set_target_for_test(Some(map.clone()));
    harness.run();
    let part = harness.state().form.ui_layout.as_ref().unwrap().parts[0].clone();
    assert!(art_import::queue(
        &harness.ctx,
        &part,
        map.with_extension("png")
    ));
    let request = art_import::take_request(&harness.ctx).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    harness.state_mut().form.layout_art_import = Some(art_import::Pending::waiting(request, rx));
    // A Save As queued before the worker starts must not escape the busy guard.
    harness.state_mut().form.layout_command = Some(LayoutCommand::Save(true));
    harness.step();
    for label in ["保存地图", "试玩", "返回地图", "撤销"] {
        assert!(
            harness.get_by_label(label).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    assert!(harness.state().editor.save_request().is_none());
    assert!(harness.state().form.layout_workspace_active());
    assert!(!harness.state_mut().form.allow_leave());
    let ctx = harness.ctx.clone();
    let state = harness.state_mut();
    state.form.ui_layout.as_mut().unwrap().parts[0]
        .fields
        .iter_mut()
        .find(|(key, _)| key == "X")
        .unwrap()
        .1 = "120".into();
    state
        .form
        .finish_for_save(&ctx, &mut state.editor, &state.scene);
    assert_eq!(
        bytes(&harness),
        before,
        "a pending import cannot flush unrelated fields for Save As"
    );
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::S,
    );
    harness.step();
    assert!(harness.state().editor.save_request().is_none());
    assert_eq!(bytes(&harness), before);
    drop(tx);
    harness.step();
    assert!(harness.state().form.layout_art_import.is_none());
    harness.run();
    harness.get_by_label("关闭").click();
    harness.run();
    assert!(
        !harness
            .get_by_label("保存地图")
            .accesskit_node()
            .is_disabled()
    );
    finish(harness);
}
