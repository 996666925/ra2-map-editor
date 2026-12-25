use super::*;

#[test]
fn art_picker_searches_full_resource_list_and_commits_one_undoable_edit() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    art_choices(
        &mut harness,
        (0..400)
            .map(|n| {
                (
                    format!("mod_button_{n:03}.shp"),
                    "H:/mod/RedOpenSource/expandmd99.mix".to_owned(),
                )
            })
            .collect(),
    );
    select(&mut harness, "Card");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    // Clicking the search field must keep the popup open.
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索图像资源")
        .click();
    harness.run();
    replace_input(&mut harness, "搜索图像资源", "mod_button_399");
    assert_eq!(bytes(&harness), before, "browsing must not edit the map");
    assert!(
        harness
            .query_by_label("选择图像 mod_button_000.shp")
            .is_none()
    );
    harness.get_by_label("选择图像 mod_button_399.shp").click();
    harness.run();
    assert!(!harness.ctx.text_edit_focused());
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "mod_button_399.shp"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Height"), "64");
    assert_unknown_fields(doc(&harness));
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn art_picker_preserves_unknown_names_until_selected_and_supports_pcx() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    art_choices(
        &mut harness,
        vec![
            ("badge.pcx".into(), "custom-ui.mix".into()),
            ("ui_badge.shp".into(), "base.mix".into()),
        ],
    );
    select(&mut harness, "Badge");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    harness.key_press(egui::Key::Escape);
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Badge", "Art"),
        "UI_BADGE.SHP"
    );
    open_art_picker(&mut harness);
    harness.get_by_label("选择图像 ui_badge.shp").click();
    harness.run();
    assert_eq!(
        bytes(&harness),
        before,
        "case-only selection must not create history"
    );
    assert_eq!(doc(&harness).undo_name(), None);
    open_art_picker(&mut harness);
    replace_input(&mut harness, "搜索图像资源", "custom-ui");
    harness.get_by_label("选择图像 badge.pcx").click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI.Badge", "Art"), "badge.pcx");
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn art_picker_allows_custom_names_and_clearing_button_art_without_resources() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    art_choices(&mut harness, vec![]);
    select(&mut harness, "Card");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    assert!(
        harness
            .query_by_label("选择图像 ra2ui_default.pcx")
            .is_some()
    );
    harness.get_by_label("手动输入…").click();
    harness.run();
    assert!(harness.ctx.text_edit_focused());
    replace_input(&mut harness, "图像文件名", "MY_CUSTOM.SHP");
    blur(&mut harness);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "MY_CUSTOM.SHP"
    );
    open_art_picker(&mut harness);
    harness.get_by_label("清除图像").click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Art"), "");
    assert_eq!(bytes(&harness), before);
    toolbar(&mut harness, "撤销");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "MY_CUSTOM.SHP"
    );
    finish(harness);
}

#[test]
fn art_picker_popup_fits_narrow_workspace_and_shows_resource_names() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.set_size(egui::vec2(900., 600.));
    art_choices(
        &mut harness,
        vec![
            (
                "mod_reinforcements_button.shp".into(),
                "H:/mod/RedOpenSource/very-long-source-name-for-the-interface-resources.mix".into(),
            ),
            ("badge.pcx".into(), "custom-ui.mix".into()),
        ],
    );
    select(&mut harness, "Card");
    open_art_picker(&mut harness);
    let search = harness.get_by_label("搜索图像资源").rect();
    let row = harness
        .get_by_label("选择图像 mod_reinforcements_button.shp")
        .rect();
    assert!(search.left() >= 0. && search.right() <= 900., "{search:?}");
    assert!(row.left() >= 0. && row.right() <= 900., "{row:?}");
    assert!(row.bottom() <= 600., "{row:?}");
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("art-picker-narrow.png"))
            .unwrap();
    }
    finish(harness);
}

#[test]
fn art_picker_draws_real_shp_and_pcx_thumbnails_and_keeps_selection_undoable() {
    use ra2_map_assets::ui_art::ArtPreview;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let fixture = ui_art_fixture();
    let install = fixture.install();
    let resources = install.mission_resources();
    let mut harness = workspace(true);
    // Wait for the actual decoder worker, then exercise the production browser
    // and texture upload using SHP/PCX bytes rather than injected UI textures.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    for (name, _) in &resources.choices["UiArt"] {
        loop {
            match resources.ui_art.request(name, &harness.ctx) {
                ArtPreview::Ready(_) => break,
                ArtPreview::Unavailable => panic!("preview failed: {name}"),
                ArtPreview::Pending => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
    }
    harness.state_mut().scene.mission_resources = resources;
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    open_art_picker(&mut harness);
    for (size, filename) in [
        ([1280., 800.], "art-browser-1280.png"),
        ([900., 600.], "art-browser-900.png"),
    ] {
        harness.set_size(size.into());
        harness.run();
        let search = harness.get_by_label("搜索图像资源").rect();
        let close = harness.get_by_label("关闭素材选择").rect();
        let tile = harness.get_by_label("选择图像 command_button.shp").rect();
        assert!(
            search.width() >= 500. && search.left() > 0. && search.right() < size[0],
            "{size:?}: {search:?}"
        );
        assert!(close.top() >= 0. && close.bottom() < search.top());
        assert!(tile.width() >= 120. && tile.height() >= 130.);
        assert!(
            harness
                .query_by_label("图像预览 command_button.shp")
                .is_some()
        );
        assert!(
            harness
                .query_by_label("图像预览 faction_blue.pcx")
                .is_some()
        );
        assert_eq!(bytes(&harness), before);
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
    }
    harness.get_by_label("选择图像 command_button.shp").click();
    harness.run();
    assert!(harness.query_by_label("搜索图像资源").is_none());
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Art"),
        "command_button.shp"
    );
    assert!(
        harness
            .query_by_label("图像预览 command_button.shp")
            .is_some()
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_unknown_fields(doc(&harness));
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn art_picker_blocks_background_tree_shortcuts_after_search_loses_focus() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    // Thumbnails finish on a background worker and may request repaint at any
    // frame. This test needs the modal/input state, not global repaint idleness.
    // step() delivers every queued input event, including press and release.
    harness.get_by_label("选择组件 Card").click();
    harness.step();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .scroll_to_me();
    harness.step();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "图像资源")
        .click();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        harness.step();
        if harness.query_by_label("搜索图像资源").is_some() {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "art picker search field never appeared"
        );
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索图像资源")
        .focus();
    harness.step();
    assert!(harness.ctx.text_edit_focused());
    let before = bytes(&harness);
    let focused = harness.ctx.memory(|memory| memory.focused()).unwrap();
    harness
        .ctx
        .memory_mut(|memory| memory.surrender_focus(focused));
    harness.hover_at(egui::pos2(25., 250.));
    harness.step();
    assert!(!harness.ctx.text_edit_focused());
    assert!(harness.query_by_label("搜索图像资源").is_some());
    harness.key_press(egui::Key::Delete);
    harness.step();
    // Observe any deferred edit on the next frame as well, without waiting for
    // unrelated thumbnail repaint notifications to stop.
    harness.step();
    assert_eq!(
        harness.state().form.ui_layout.as_ref().unwrap().parts.len(),
        8,
        "a modal must block background Delete"
    );
    assert!(harness.query_by_label("搜索图像资源").is_some());
    assert_eq!(bytes(&harness), before);
    finish(harness);
}

#[test]
fn art_picker_switches_palette_without_edits_and_keeps_search_text_centered() {
    use ra2_map_assets::ui_art::ArtPreview;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let fixture = ui_art_fixture();
    let resources = fixture.install().mission_resources();
    let mut h = workspace(true);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    for asset in [false, true] {
        loop {
            let preview = if asset {
                resources.ui_art.request_asset("adoguico.shp", &h.ctx)
            } else {
                resources.ui_art.request("adoguico.shp", &h.ctx)
            };
            match preview {
                ArtPreview::Ready(_) => break,
                ArtPreview::Unavailable => panic!("missing cameo preview"),
                ArtPreview::Pending => {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
            }
        }
    }
    h.state_mut().scene.mission_resources = resources;
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    open_art_picker(&mut h);
    for query in ["", "adoguico", "图标"] {
        if !query.is_empty() {
            replace_input(&mut h, "搜索图像资源", query);
        }
        let input = h
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索图像资源")
            .rect();
        let text = if query.is_empty() {
            "搜索文件名或来源"
        } else {
            query
        };
        let text = h
            .output()
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(shape) if shape.galley.text() == text => {
                    Some(shape.galley.rect.translate(shape.pos.to_vec2()))
                }
                _ => None,
            })
            .expect("search text must be painted");
        assert!(
            (text.center().y - input.center().y).abs() <= 1.,
            "{text:?} {input:?}"
        );
    }
    replace_input(&mut h, "搜索图像资源", "adoguico");
    for (mode, rgb, filename) in [
        ("素材原色", [192, 128, 48], "art-browser-asset-colors.png"),
        (
            "游戏界面效果",
            [56, 120, 192],
            "art-browser-game-colors.png",
        ),
        (
            "素材原色",
            [192, 128, 48],
            "art-browser-asset-colors-restored.png",
        ),
    ] {
        h.get_by_label(mode).click();
        h.run();
        assert_eq!(bytes(&h), before);
        assert_eq!(doc(&h).undo_name(), None);
        #[cfg(feature = "ui-test-video")]
        {
            let tile = h.get_by_label("选择图像 adoguico.shp").rect();
            let image = h.render().unwrap();
            let pixel = image.get_pixel(
                tile.center().x.round() as u32,
                (tile.top() + 55.).round() as u32,
            );
            assert_eq!(&pixel.0[..3], &rgb, "{mode}");
            let output =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
            std::fs::create_dir_all(&output).unwrap();
            image.save(output.join(filename)).unwrap();
        }
        #[cfg(not(feature = "ui-test-video"))]
        let _ = (rgb, filename);
    }
    h.get_by_label("选择图像 adoguico.shp").click();
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Art"), "adoguico.shp");
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    finish(h);
}
