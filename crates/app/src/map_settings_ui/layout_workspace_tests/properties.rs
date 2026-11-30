use super::*;

#[test]
fn creation_auto_commits_without_apply_and_native_history_restores_selection() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(false);
    harness.run();
    let before = bytes(&harness);
    assert_eq!(doc(&harness).undo_name(), None);
    for label in ["应用", "应用更改", "应用并返回"] {
        assert!(
            harness.query_by_label(label).is_none(),
            "unexpected Apply control: {label}"
        );
    }
    harness.get_by_label("添加组件").click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "文本")
        .click();
    harness.run();
    assert_eq!(doc(&harness).ini_text("VeraUI", "Parts"), "Part1");
    assert_eq!(doc(&harness).ini_text("VeraUI.Part1", "Type"), "Text");
    assert_eq!(doc(&harness).undo_name(), Some("地图界面布局"));
    assert!(doc(&harness).dirty());
    assert_eq!(
        harness.state().form.ui_layout,
        harness.state().form.original_ui_layout
    );
    let after = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(!doc(&harness).dirty());
    // Undo removed the selected last item: another frame must not index it.
    harness.run();
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), after);
    select(&mut harness, "Part1");
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称");
    finish(harness);
}

#[test]
fn inspector_focus_and_invalid_names_stay_in_draft_then_renames_use_native_history() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    replace_input(&mut harness, "组件名称", "bad name");
    assert_eq!(bytes(&harness), before);
    blur(&mut harness);
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    assert!(!harness.state().form.message.is_empty());

    replace_input(&mut harness, "组件名称", "Renamed");
    assert_eq!(bytes(&harness), before);
    blur(&mut harness);
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Renamed,Summary,Metrics"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Type"), "");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Renamed", "FutureField"),
        "keep"
    );
    let first = bytes(&harness);
    replace_input(&mut harness, "组件名称", "Final");
    assert_eq!(bytes(&harness), first);
    blur(&mut harness);
    assert_eq!(
        doc(&harness).ini_text("VeraUI", "Parts"),
        "Final,Summary,Metrics"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Renamed", "Type"), "");
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Final", "FutureField"),
        "keep"
    );
    assert_eq!(
        harness.state().form.ui_layout.as_ref().unwrap().parts[0]
            .source_name
            .as_deref(),
        Some("Final")
    );
    let final_bytes = bytes(&harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), first);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    toolbar(&mut harness, "重做");
    toolbar(&mut harness, "重做");
    assert_eq!(bytes(&harness), final_bytes);
    finish(harness);
}

#[test]
fn invalid_properties_do_not_add_an_error_row_to_the_workspace_toolbar() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let hierarchy_top = harness.get_by_label("组件层级").rect().top();
    let draft = harness.state_mut().form.ui_layout.as_mut().unwrap();
    let part = &mut draft.parts[0];
    part.fields
        .iter_mut()
        .find(|(key, _)| key == "Type")
        .unwrap()
        .1 = "Image".into();
    harness.run();
    assert!(
        (harness.get_by_label("组件层级").rect().top() - hierarchy_top).abs() < 0.1,
        "invalid properties must not increase toolbar height"
    );
    let error = harness.get_by_label("图片 Card 需要 Art");
    assert!(
        error.rect().left() >= 900.,
        "details belong only in the property inspector"
    );
    assert!(
        harness
            .get_by_label("保存地图")
            .accesskit_node()
            .is_disabled()
    );
    assert!(harness.get_by_label("试玩").accesskit_node().is_disabled());
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}
