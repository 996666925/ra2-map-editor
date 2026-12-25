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

#[test]
fn palette_drag_inserts_at_canvas_coordinates_only_on_release_and_undoes_once() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut h = workspace(true);
    h.run();
    let before = bytes(&h);
    let painted = view::PaintedCanvas::read(&h.ctx).unwrap();
    let scale = painted.screen.width() / painted.configuration.screen[0] as f32;
    let target = painted.screen.min + egui::vec2(280., 420.) * scale;
    let source = h.get_by_label("插入文本").rect().center();
    h.event(egui::Event::PointerMoved(source));
    h.step();
    pointer(&mut h, source, true);
    for pos in [source + egui::vec2(12., 0.), target, target] {
        h.event(egui::Event::PointerMoved(pos));
        h.step();
        assert_eq!(bytes(&h), before);
    }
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
