use super::*;
use ra2_map_ui::map_ui_layout::view;

fn selected(h: &WorkspaceHarness) -> Vec<String> {
    view::selected_components(&h.ctx, h.state().form.ui_layout.as_ref().unwrap())
}
fn save_capture(h: &mut WorkspaceHarness, name: &str) {
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        h.render()
            .unwrap()
            .save(output.join(format!("{name}.png")))
            .unwrap();
    }
    #[cfg(not(feature = "ui-test-video"))]
    let _ = (h, name);
}

#[test]
fn new_image_uses_real_default_art_in_design_preview_and_history() {
    use ra2_map_assets::ui_art::DEFAULT_ART;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(false);
    art_choices(&mut h, vec![("custom.pcx".into(), "custom.mix".into())]);
    let before = bytes(&h);
    toolbar(&mut h, "插入图片");
    assert_eq!(selected(&h), ["Part1"]);
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Art"), DEFAULT_ART);
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "X"), "272");
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Y"), "204");
    let inserted = bytes(&h);
    let check = |h: &WorkspaceHarness| {
        let rect = response_rect(h, egui::Id::unique(("map-interface-preview-part", 0usize)));
        let scale = h
            .ctx
            .data(|d| d.get_temp::<f32>(egui::Id::unique("map-interface-canvas-scale")))
            .unwrap();
        assert!((rect.size() / scale - egui::vec2(256., 192.)).length() < 0.1);
        assert!(h.output().shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default()
            && (mesh.calc_bounds().min - rect.min).length() < 0.1
            && (mesh.calc_bounds().size() - rect.size()).length() < 0.1)));
    };
    check(&h);
    assert!(h.query_by_label("图像预览 ra2ui_default.pcx").is_some());
    save_capture(&mut h, "image-design");
    h.get_by_label("预览").click();
    h.run();
    check(&h);
    save_capture(&mut h, "image-preview");
    h.get_by_label("设计").click();
    h.run();
    assert_eq!(bytes(&h), inserted);
    open_art_picker(&mut h);
    assert!(h.query_by_label("清除图像").is_none());
    h.get_by_label("选择图像 custom.pcx").click();
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Art"), "custom.pcx");
    assert!(h.query_by_label("恢复缺省图").is_none());
    assert!(h.query_by_label("导入图片…").is_none());
    open_art_picker(&mut h);
    assert!(h.query_by_label("导入图片…").is_some());
    h.get_by_label("选择图像 ra2ui_default.pcx").click();
    h.run();
    assert_eq!(bytes(&h), inserted);
    toolbar(&mut h, "撤销");
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Art"), "custom.pcx");
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), inserted);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    toolbar(&mut h, "重做");
    assert_eq!(bytes(&h), inserted);
    finish(h);
}

#[cfg(feature = "ui-test-video")]
#[test]
fn image_palette_is_shared_by_design_tools_and_game_preview_uses_runtime_colors() {
    use ra2_map_assets::ui_art::ArtPreview;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let fixture = ui_art_fixture();
    let mut h = workspace(false);
    let resources = fixture.install().mission_resources();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !matches!(
        resources.ui_art.request_asset("adoguico.shp", &h.ctx),
        ArtPreview::Ready(_)
    ) || !matches!(
        resources.ui_art.request("adoguico.shp", &h.ctx),
        ArtPreview::Ready(_)
    ) {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    h.state_mut().scene.mission_resources = resources;
    h.run();
    toolbar(&mut h, "插入图片");
    open_art_picker(&mut h);
    h.get_by_label("选择图像 adoguico.shp").click();
    h.run();
    let selected = bytes(&h);
    let check = |h: &mut WorkspaceHarness, rgb: [u8; 3], preview: bool| {
        let canvas = response_rect(h, egui::Id::unique(("map-interface-preview-part", 0usize)));
        let mut points = vec![canvas.center() + egui::vec2(3., 3.)];
        if !preview {
            points.push(h.get_by_label("图像预览 adoguico.shp").rect().center());
            points.push(tree_rect(h, "Part1").left_center() + egui::vec2(15., 0.));
        }
        let rendered = h.render().unwrap();
        for point in points {
            let color = rendered.get_pixel(point.x.round() as u32, point.y.round() as u32);
            assert_eq!(color.0[..3], rgb, "point {point:?}");
        }
        assert_eq!(bytes(h), selected);
    };
    let asset = [192, 128, 48];
    let runtime = [56, 120, 192];
    save_capture(&mut h, "image-asset-colors");
    check(&mut h, asset, false);
    for (label, color, preview) in [
        ("游戏界面效果", runtime, false),
        ("素材原色", asset, false),
        ("预览", runtime, true),
        ("设计", asset, false),
    ] {
        h.get_by_label(label).click();
        h.run();
        check(&mut h, color, preview);
    }
    finish(h);
}

#[test]
fn command_search_text_is_vertically_centered_for_hint_latin_and_chinese() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    h.get_by_label("选择游戏命令").click();
    h.run();
    let assert_centered = |h: &WorkspaceHarness, text: &str| {
        let input = h
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索命令名称或说明")
            .rect();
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
            "search text must be vertically centered, text={text:?}, input={input:?}"
        );
    };
    assert_centered(&h, "搜索命令名称或说明");
    h.get_by_label("搜索命令名称或说明").click();
    h.run();
    h.get_by_label("搜索命令名称或说明").type_text("stop");
    h.run();
    assert_centered(&h, "stop");
    save_capture(&mut h, "workspace-command-search-centered-1280x800");
    replace_input(&mut h, "搜索命令名称或说明", "停止");
    assert_centered(&h, "停止");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn command_search_remains_open_for_mouse_editing_and_closes_on_selection_or_dismissal() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    h.get_by_label("选择游戏命令").click();
    h.run();
    // Exercise the actual pointer click. Focusing through accessibility alone
    // skips the menu's automatic close-on-click behavior.
    h.get_by_label("搜索命令名称或说明").click();
    h.run();
    assert!(h.query_by_label("搜索命令名称或说明").is_some());
    assert!(h.ctx.text_edit_focused());
    h.get_by_label("搜索命令名称或说明").type_text("stop");
    h.run();
    assert!(h.query_by_label("Stop · 停止").is_some());
    h.get_by_label("搜索命令名称或说明").click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("搜索命令名称或说明").type_text("deploy");
    h.run();
    assert!(h.query_by_label("Deploy · 部署").is_some());
    assert!(h.query_by_label("Stop · 停止").is_none());
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    h.get_by_label("Deploy · 部署").click();
    h.run();
    assert!(h.query_by_label("搜索命令名称或说明").is_none());
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Command"), "Deploy");
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);

    h.get_by_label("选择游戏命令").click();
    h.run();
    h.get_by_label("搜索命令名称或说明").click();
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.query_by_label("搜索命令名称或说明").is_none());
    h.get_by_label("选择游戏命令").click();
    h.run();
    h.get_by_label("搜索命令名称或说明").click();
    h.run();
    h.get_by_label("地图界面编辑").click();
    h.run();
    assert!(h.query_by_label("搜索命令名称或说明").is_none());
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn numbered_command_labels_format_width_in_picker_search_and_completion() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    let mut resources = ra2_map_assets::mission_resources::MissionResources::default();
    resources.choices.insert(
        "Csf".into(),
        vec![
            (
                "TXT_SELECT_TEAM".into(),
                "TXT_SELECT_TEAM · 选择 %2d 队".into(),
            ),
            (
                "TXT_ADD_SELECT_TEAM".into(),
                "TXT_ADD_SELECT_TEAM · 新增选择%2d 队".into(),
            ),
            (
                "TXT_ADD_SELECT_TEAM_DESC".into(),
                "TXT_ADD_SELECT_TEAM_DESC · 将第%2d 队加入选择".into(),
            ),
        ],
    );
    h.state_mut().scene.mission_resources = std::sync::Arc::new(resources);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    h.get_by_label("选择游戏命令").click();
    h.run();
    replace_input(&mut h, "搜索命令名称或说明", "TeamAddSelect_");
    for number in 1..=10 {
        assert!(
            h.query_by_label(&format!("TeamAddSelect_{number} · 新增选择{number:2} 队"))
                .is_some()
        );
    }
    save_capture(&mut h, "workspace-command-team-labels-1280x800");
    replace_input(&mut h, "搜索命令名称或说明", "将第10 队");
    h.get_by_label("TeamAddSelect_10 · 新增选择10 队").click();
    h.run();
    assert_eq!(
        doc(&h).ini_text("VeraUI.Card", "Command"),
        "TeamAddSelect_10"
    );
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    replace_input(&mut h, "命令", "新增选择 1 队");
    h.key_press(egui::Key::Enter);
    h.run();
    blur(&mut h);
    assert_eq!(
        doc(&h).ini_text("VeraUI.Card", "Command"),
        "TeamAddSelect_1"
    );
    h.get_by_label("选择游戏命令").click();
    h.run();
    replace_input(&mut h, "搜索命令名称或说明", "TeamSelect_10");
    assert!(h.query_by_label("TeamSelect_10 · 选择 10 队").is_some());
    finish(h);
}

#[test]
fn command_picker_search_select_clear_and_history_preserve_other_fields() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    h.get_by_label("选择游戏命令").click();
    h.run();
    replace_input(&mut h, "搜索命令名称或说明", "stop");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    assert!(h.query_by_label("Stop · 停止").is_some());
    assert!(h.query_by_label("Deploy · 部署").is_none());
    save_capture(&mut h, "workspace-command-picker-1280x800");
    h.get_by_label("Stop · 停止").click();
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Command"), "Stop");
    assert_unknown_fields(doc(&h));
    let with_command = bytes(&h);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    toolbar(&mut h, "重做");
    assert_eq!(bytes(&h), with_command);
    h.get_by_label("选择游戏命令").click();
    h.run();
    h.get_by_label("仅发送点击事件（清空命令）").click();
    h.run();
    assert_eq!(bytes(&h), before);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), with_command);
    finish(h);
}

#[test]
fn command_picker_searches_localized_descriptions_and_blocks_canvas_shortcuts() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    let mut resources = ra2_map_assets::mission_resources::MissionResources::default();
    resources.choices.insert(
        "Csf".into(),
        vec![
            (
                "TXT_STOP_OBJECT".into(),
                "TXT_STOP_OBJECT · 停止单位".into(),
            ),
            (
                "TXT_STOP_OBJECT_DESC".into(),
                "TXT_STOP_OBJECT_DESC · 让选中的部队停止当前行动".into(),
            ),
        ],
    );
    h.state_mut().scene.mission_resources = std::sync::Arc::new(resources);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    h.get_by_label("选择游戏命令").click();
    h.run();
    replace_input(&mut h, "搜索命令名称或说明", "当前行动");
    assert!(h.query_by_label("StopObject · 停止单位").is_some());
    assert!(h.query_by_label("Stop · 停止").is_none());
    replace_input(&mut h, "搜索命令名称或说明", "unlisted command");
    assert!(
        h.query_by_label("没有匹配的命令，可直接在输入框中填写。")
            .is_some()
    );
    h.key_press(egui::Key::Delete);
    h.run();
    assert_eq!(selected(&h), ["Card"]);
    assert_eq!(bytes(&h), before);
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn command_autocomplete_writes_native_id_and_unknown_commands_remain_editable() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    replace_input(&mut h, "命令", "停止");
    assert!(ra2_map_ui::completion::is_open(&h.ctx));
    assert_eq!(bytes(&h), before);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::TextInput, "命令")
            .value()
            .as_deref(),
        Some("Stop")
    );
    blur(&mut h);
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Command"), "Stop");
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    replace_input(&mut h, "命令", "CustomFutureCommand");
    blur(&mut h);
    let custom = bytes(&h);
    assert_eq!(
        doc(&h).ini_text("VeraUI.Card", "Command"),
        "CustomFutureCommand"
    );
    assert!(
        h.query_by_label(crate::i18n::tr!(layout.command_unknown))
            .is_some()
    );
    select(&mut h, "Summary");
    select(&mut h, "Card");
    assert_eq!(bytes(&h), custom);
    replace_input(&mut h, "命令", "sToP");
    h.key_press(egui::Key::Escape);
    h.run();
    blur(&mut h);
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Command"), "sToP");
    assert!(
        h.query_by_label(crate::i18n::tr!(layout.command_unknown))
            .is_none()
    );
    assert_unknown_fields(doc(&h));
    finish(h);
}

#[test]
fn held_commands_are_disabled_in_picker_and_warn_without_rewriting_manual_values() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    h.get_by_label("选择游戏命令").click();
    h.run();
    replace_input(&mut h, "搜索命令名称或说明", "CameraUp");
    assert!(h.get_by_label("CameraUp").accesskit_node().is_disabled());
    assert_eq!(bytes(&h), before);
    h.key_press(egui::Key::Escape);
    h.run();
    replace_input(&mut h, "命令", "CameraUp");
    blur(&mut h);
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Command"), "CameraUp");
    assert!(
        h.query_by_label(crate::i18n::tr!(layout.command_held))
            .is_some()
    );
    let imported = bytes(&h);
    h.run();
    assert_eq!(bytes(&h), imported);
    finish(h);
}

#[test]
fn overview_and_layer_focus_navigate_without_document_edits() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    let overview = h.get_by_label("点击缩略图中的组件进行选择").rect();
    let card = overview.center()
        + egui::vec2(160. - 400., 96. - 300.) * ((overview.height() - 24.) / 600.);
    h.hover_at(card);
    h.run();
    pointer(&mut h, card, true);
    pointer(&mut h, card, false);
    h.run();
    assert_eq!(selected(&h), ["Card"]);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Num2);
    h.run();
    let focused = view::PaintedCanvas::read(&h.ctx).unwrap();
    assert!(focused.configuration.zoom > 1.);
    assert!(focused.visible.contains_rect(response_rect(
        &h,
        egui::Id::unique(("map-interface-preview-part", 0usize))
    )));
    h.key_press(egui::Key::Home);
    h.run();
    assert_eq!(view::Configuration::read(&h.ctx).zoom, 1.);
    let row = tree_rect(&h, "Summary").center();
    h.hover_at(row);
    h.run();
    // The harness defaults to 250 ms per frame. Send two clicks 100 ms apart.
    let start = h.ctx.input(|input| input.time);
    for (frame, pressed) in [true, false, true, false].into_iter().enumerate() {
        h.input_mut().time = Some(start + (frame + 1) as f64 * 0.05);
        pointer(&mut h, row, pressed);
    }
    h.run();
    assert_eq!(selected(&h), ["Summary"]);
    assert!(view::Configuration::read(&h.ctx).zoom > 1.);
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn narrow_toolbar_keeps_edit_grid_and_custom_size_controls_reachable() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.set_size([900., 600.].into());
    h.run();
    let before = bytes(&h);
    h.get_by_label("辅助").click();
    h.run();
    for label in ["编辑", "对齐与分布", "网格", "吸附"] {
        assert!(h.query_by_label(label).is_some(), "missing {label}");
    }
    h.key_press(egui::Key::Escape);
    h.run();
    h.get_by_label("画布尺寸").click();
    h.run();
    h.get_by_label("画布宽度").set_value_accesskit(976.);
    h.run();
    h.get_by_label("画布高度").set_value_accesskit(680.);
    h.run();
    assert_eq!(view::Configuration::read(&h.ctx).screen, [976, 680]);
    h.get_by_label("1280 × 720").click();
    h.run();
    assert_eq!(view::Configuration::read(&h.ctx).screen, [1280, 720]);
    assert_eq!(bytes(&h), before);
    finish(h);
}

#[test]
fn shift_drag_with_alt_bypasses_snap_and_keeps_a_single_history_entry() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    let mut view = view::Configuration::read(&h.ctx);
    view.snap = true;
    view.publish(&h.ctx).unwrap();
    h.run();
    let screen = view::PaintedCanvas::read(&h.ctx).unwrap().screen;
    let start =
        response_rect(&h, egui::Id::unique(("map-interface-preview-part", 0usize))).center();
    let end = start + egui::vec2(10., 21.) * (screen.width() / 800.);
    h.hover_at(start);
    h.run();
    pointer(&mut h, start, true);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.event(egui::Event::PointerMoved(end));
    h.step();
    assert_eq!((draft_number(&h, "X"), draft_number(&h, "Y")), (80, 88));
    h.event(egui::Event::ModifiersChanged(
        egui::Modifiers::SHIFT | egui::Modifiers::ALT,
    ));
    h.step();
    assert_eq!((draft_number(&h, "X"), draft_number(&h, "Y")), (80, 85));
    assert_eq!(bytes(&h), before);
    h.step();
    save_capture(&mut h, "workspace-drag-1280x800");
    pointer(&mut h, end, false);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "X"), "80");
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Y"), "85");
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn property_panels_keep_content_reachable_and_do_not_mutate_on_inspection() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.set_size([900., 600.].into());
    h.run();
    let canvas_width = view::PaintedCanvas::read(&h.ctx).unwrap().screen.width();
    let before = bytes(&h);
    assert!(h.query_by_label("画布概览").is_some());
    save_capture(&mut h, "workspace-overview-900x600");
    select(&mut h, "Card");
    assert!(
        (view::PaintedCanvas::read(&h.ctx).unwrap().screen.width() - canvas_width).abs() < 1.,
        "selecting a component must not widen the inspector and resize the canvas"
    );
    let text = h
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "按钮文字")
        .rect();
    let x = h
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "X 偏移")
        .rect();
    assert!(text.bottom() < x.top() && text.bottom() < 400.);
    assert!(h.get_by_label("右下锚点").rect().bottom() <= 600.);
    assert_eq!(bytes(&h), before);
    select(&mut h, "Metrics");
    assert!(h.query_by_label("排列方向").is_some());
    assert!(h.query_by_label("容器内容").is_some());
    let geometry = view::selected_geometry(
        &h.ctx,
        h.state().form.ui_layout.as_ref().unwrap(),
        Some(&h.state().scene.mission_resources),
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "高度")
            .accesskit_node()
            .numeric_value(),
        Some(geometry.size[1] as f64),
        "automatic dimensions must include wrapping caused by the other fixed axis"
    );
    h.set_size([1280., 800.].into());
    h.run();
    save_capture(&mut h, "workspace-container-1280x800");
    select(&mut h, "Counter");
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::ComboBox, "动态值")
            .is_some()
    );
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn inspector_size_modes_support_direct_edits_auto_reset_and_native_history() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Metrics");
    let before = bytes(&h);
    assert_eq!(doc(&h).ini_text("VeraUI.Metrics", "Height"), "");
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "高度")
        .set_value_accesskit(132.);
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Metrics", "Height"), "132");
    assert_eq!(doc(&h).ini_text("VeraUI.Metrics", "Width"), "520");
    assert_unknown_fields(doc(&h));
    let fixed = bytes(&h);
    h.get_by_label("高度尺寸模式").click();
    h.run();
    assert_eq!(bytes(&h), fixed, "opening the size menu must be passive");
    h.get_by_label("自动（内容）").click();
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Metrics", "Height"), "");
    assert_eq!(bytes(&h), before);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), fixed);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn inspector_sections_remember_expansion_and_child_navigation_keeps_document_unchanged() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    select(&mut h, "Card");
    h.get_by_label("内容").click();
    h.run();
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::TextInput, "按钮文字")
            .is_none()
    );
    select(&mut h, "Summary");
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字")
            .is_none()
    );
    h.get_by_label("内容").click();
    h.run();
    assert!(
        h.query_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字")
            .is_some()
    );
    select(&mut h, "Metrics");
    h.get_by_label("查看子组件 Counter").click();
    h.run();
    assert_eq!(selected(&h), ["Counter"]);
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::ComboBox, "父容器")
            .value()
            .as_deref(),
        Some("Metrics")
    );
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn outline_searches_content_and_assets_and_shift_selects_only_visible_rows() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    let search_width = h
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索组件")
        .rect()
        .width();
    replace_input(&mut h, "搜索组件", "UI_BADGE");
    assert!(h.query_by_label("选择组件 Metrics").is_some());
    assert!(h.query_by_label("选择组件 Badge").is_some());
    assert!(h.query_by_label("选择组件 Card").is_none());
    h.get_by_label("清除组件搜索").click();
    h.run();
    select(&mut h, "Card");
    h.get_by_label("选择组件 Metrics")
        .click_modifiers(egui::Modifiers::SHIFT);
    h.run();
    assert_eq!(selected(&h), ["Card", "Summary", "Metrics"]);
    let next_width = h
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "搜索组件")
        .rect()
        .width();
    assert!(
        (next_width - search_width).abs() < 1.,
        "outline width changed after selection {search_width} -> {next_width}"
    );
    save_capture(&mut h, "workspace-multi-1280x800");
    assert_eq!(bytes(&h), before);
    h.key_press(egui::Key::Delete);
    h.run();
    assert!(h.query_by_label("确认删除组件子树").is_some());
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(bytes(&h), before);
    assert!(h.query_by_label("确认删除组件子树").is_none());
    replace_input(&mut h, "搜索组件", "增援");
    select(&mut h, "Card");
    h.get_by_label("选择组件 Metrics"); // Its button child matches and keeps its ancestor visible.
    h.get_by_label("选择组件 Metrics")
        .click_modifiers(egui::Modifiers::SHIFT);
    h.run();
    assert_eq!(selected(&h), ["Card", "Metrics"]);
    assert_eq!(bytes(&h), before);
    finish(h);
}

#[test]
fn inspector_alignment_and_clipboard_share_native_history_and_preserve_unknown_fields() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    h.get_by_label("选择组件 Summary")
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run();
    assert_eq!(selected(&h), ["Card", "Summary"]);
    let before = bytes(&h);
    h.get_by_label("顶对齐").click();
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Summary", "Y"), "64");
    assert_unknown_fields(doc(&h));
    let aligned = bytes(&h);
    assert_ne!(aligned, before);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    toolbar(&mut h, "重做");
    assert_eq!(bytes(&h), aligned);
    // Toolbar history keeps both selected identities for subsequent commands.
    assert_eq!(selected(&h), ["Card", "Summary"]);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::C);
    h.run();
    assert_eq!(bytes(&h), aligned);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::V);
    h.run();
    assert_eq!(h.state().form.ui_layout.as_ref().unwrap().parts.len(), 10);
    assert_eq!(selected(&h).len(), 2);
    assert_unknown_fields(doc(&h));
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), aligned);
    finish(h);
}

fn painted_text(h: &WorkspaceHarness, text: &str) -> bool {
    h.output().shapes.iter().any(|shape| {
        matches!(
            &shape.shape, egui::Shape::Text(t) if t.galley.text() == text
        )
    })
}

#[test]
fn preview_fits_and_restores_the_design_resolution_zoom_pan_and_selection() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    let mut design = view::Configuration::read(&h.ctx);
    design.zoom = 2.5;
    design.pan_points = [42., -77.];
    design.publish(&h.ctx).unwrap();
    h.run();
    h.get_by_label("预览").click();
    h.run();
    let preview = view::PaintedCanvas::read(&h.ctx).unwrap();
    assert!(preview.configuration.preview_only);
    assert_eq!(preview.configuration.zoom, 1.);
    assert_eq!(preview.configuration.pan_points, [0., 0.]);
    assert!(preview.visible.contains_rect(preview.screen));
    h.get_by_label("画布尺寸").click();
    h.run();
    h.get_by_label("1280 × 720").click();
    h.run();
    assert_eq!(view::Configuration::read(&h.ctx).screen, [1280, 720]);
    h.get_by_label("设计").click();
    h.run();
    assert_eq!(view::Configuration::read(&h.ctx), design);
    assert_eq!(selected(&h), ["Card"]);
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn alt_hover_measures_component_gap_and_artboard_margins_without_edits() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    select(&mut h, "Card");
    let before = bytes(&h);
    let screen = view::PaintedCanvas::read(&h.ctx).unwrap().screen;
    let summary = screen.min + egui::vec2(140., 170.) * (screen.width() / 800.);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::ALT));
    h.hover_at(summary);
    h.run();
    assert!(painted_text(&h, "32 px"));
    save_capture(&mut h, "workspace-gap-1280x800");
    h.hover_at(screen.max - egui::vec2(48., 48.));
    h.run();
    for margin in ["80 px", "64 px", "560 px", "472 px"] {
        assert!(painted_text(&h, margin), "missing {margin}");
    }
    save_capture(&mut h, "workspace-margins-1280x800");
    let mut zoomed = view::Configuration::read(&h.ctx);
    zoomed.zoom = 1.3;
    zoomed.publish(&h.ctx).unwrap();
    h.run();
    let screen = view::PaintedCanvas::read(&h.ctx).unwrap().screen;
    h.hover_at(screen.min + egui::vec2(140., 170.) * (screen.width() / 800.));
    h.run();
    assert!(painted_text(&h, "32 px"));
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert!(!painted_text(&h, "32 px"));
    assert_eq!(selected(&h), ["Card"]);
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

fn drag_palette(h: &mut WorkspaceHarness, label: &str, target: egui::Pos2) {
    let before = bytes(h);
    let source = h.get_by_label(label).rect().center();
    h.event(egui::Event::PointerMoved(source));
    h.step();
    pointer(h, source, true);
    for pos in [source + egui::vec2(12., 0.), target, target] {
        h.event(egui::Event::PointerMoved(pos));
        h.step();
        assert_eq!(bytes(h), before);
    }
}

#[test]
fn palette_drop_into_group_appends_one_child_and_rejects_leaf_targets() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    let leaf = tree_rect(&h, "Card").center();
    drag_palette(&mut h, "插入文本", leaf);
    pointer(&mut h, leaf, false);
    h.run();
    assert_eq!(bytes(&h), before);
    let group = tree_rect(&h, "Metrics").center();
    drag_palette(&mut h, "插入行容器", group);
    pointer(&mut h, group, false);
    h.run();
    assert_eq!(bytes(&h), before);
    drag_palette(&mut h, "插入文本", group);
    pointer(&mut h, group, false);
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI", "Parts"), "Card,Summary,Metrics");
    assert_eq!(
        doc(&h).ini_text("VeraUI.Metrics", "Parts"),
        "Badge,Progress,Entries,QuickAction,Counter,Part1"
    );
    assert_eq!(selected(&h), ["Part1"]);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}

#[test]
fn palette_edge_preview_matches_the_final_clamped_position() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let target = view::PaintedCanvas::read(&h.ctx).unwrap().screen.max - egui::vec2(2., 2.);
    drag_palette(&mut h, "插入文本", target);
    assert!(painted_text(&h, "文本   764, 588"));
    assert!(painted_text(&h, "764, 588 px"));
    save_capture(&mut h, "workspace-drop-1280x800");
    pointer(&mut h, target, false);
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "X"), "764");
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Y"), "588");
    finish(h);
}

#[test]
fn palette_drag_inserts_at_canvas_coordinates_only_on_release_and_undoes_once() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    let painted = view::PaintedCanvas::read(&h.ctx).unwrap();
    let scale = painted.screen.width() / painted.configuration.screen[0] as f32;
    let target = painted.screen.min + egui::vec2(280., 420.) * scale;
    drag_palette(&mut h, "插入文本", target);
    pointer(&mut h, target, false);
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Type"), "Text");
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "X"), "280");
    assert_eq!(doc(&h).ini_text("VeraUI.Part1", "Y"), "420");
    assert_eq!(selected(&h), ["Part1"]);
    let after = bytes(&h);
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    toolbar(&mut h, "重做");
    assert_eq!(bytes(&h), after);
    finish(h);
}

#[test]
fn marquee_selection_moves_multiple_roots_and_undo_restores_the_whole_gesture() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    let painted = view::PaintedCanvas::read(&h.ctx).unwrap();
    let scale = painted.screen.width() / painted.configuration.screen[0] as f32;
    let start = painted.screen.min + egui::vec2(60., 40.) * scale;
    let end = painted.screen.min + egui::vec2(350., 200.) * scale;
    h.event(egui::Event::PointerMoved(start));
    h.step();
    pointer(&mut h, start, true);
    for pos in [start + egui::vec2(10., 0.), end, end] {
        h.event(egui::Event::PointerMoved(pos));
        h.step();
    }
    pointer(&mut h, end, false);
    h.run();
    assert_eq!(selected(&h), ["Card", "Summary"]);
    assert_eq!(bytes(&h), before);
    let part = response_rect(&h, egui::Id::unique(("map-interface-preview-part", 0usize))).center();
    h.event(egui::Event::PointerMoved(part));
    h.step();
    pointer(&mut h, part, true);
    let target = part + egui::vec2(32., 24.) * scale;
    for pos in [part + egui::vec2(10., 0.), target, target] {
        h.event(egui::Event::PointerMoved(pos));
        h.step();
        assert_eq!(bytes(&h), before);
    }
    pointer(&mut h, target, false);
    h.run();
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "X"), "112");
    assert_eq!(doc(&h).ini_text("VeraUI.Card", "Y"), "88");
    assert_eq!(doc(&h).ini_text("VeraUI.Summary", "X"), "112");
    assert_eq!(doc(&h).ini_text("VeraUI.Summary", "Y"), "184");
    assert_unknown_fields(doc(&h));
    toolbar(&mut h, "撤销");
    assert_eq!(bytes(&h), before);
    assert_eq!(doc(&h).undo_name(), None);
    finish(h);
}
