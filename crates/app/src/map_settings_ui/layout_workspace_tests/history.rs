use super::*;

#[test]
fn real_canvas_drag_auto_commits_once_on_release_and_keyboard_history_round_trips() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let state = doc(&harness).state_id;
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    let scale = harness
        .ctx
        .data(|data| data.get_temp::<f32>(egui::Id::unique("map-interface-canvas-scale")))
        .unwrap();
    assert!(scale > 0.0);
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    let delta = egui::vec2(56., 28.);
    for movement in [egui::vec2(24., 12.), delta, delta] {
        harness.event(egui::Event::PointerMoved(start + movement));
        harness.step();
        assert_eq!(
            draft_number(&harness, "X"),
            (80. + movement.x / scale).round() as i32
        );
        assert_eq!(
            draft_number(&harness, "Y"),
            (64. + movement.y / scale).round() as i32
        );
        assert_eq!(
            bytes(&harness),
            before,
            "pointer-down edits must remain a draft"
        );
        assert_eq!(doc(&harness).state_id, state);
        assert_eq!(doc(&harness).undo_name(), None);
    }
    pointer(&mut harness, start + delta, false);
    harness.run();
    let after = bytes(&harness);
    assert_ne!(after, before);
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "X"),
        draft_number(&harness, "X").to_string()
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Y"),
        draft_number(&harness, "Y").to_string()
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "Width"), "160");
    assert_unknown_fields(doc(&harness));
    let committed_state = doc(&harness).state_id;
    harness.run();
    harness.run();
    assert_eq!(doc(&harness).state_id, committed_state);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(bytes(&harness), before);
    assert_eq!(
        doc(&harness).undo_name(),
        None,
        "one drag must be one native transaction"
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
    harness.run();
    assert_eq!(bytes(&harness), after);
    finish(harness);
}

#[test]
fn field_completion_and_subsequent_drag_are_separate_and_shift_z_redoes() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    replace_input(&mut harness, "按钮文字", "新的按钮文字");
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    let text_only = bytes(&harness);
    assert!(
        text_only != before,
        "the finished text edit must commit before moving"
    );
    assert_eq!(
        doc(&harness).ini_text("VeraUI.Card", "Label"),
        "新的按钮文字"
    );
    assert_eq!(doc(&harness).ini_text("VeraUI.Card", "X"), "80");
    for delta in [egui::vec2(16., 8.), egui::vec2(32., 16.)] {
        harness.event(egui::Event::PointerMoved(start + delta));
        harness.step();
        assert_eq!(bytes(&harness), text_only);
    }
    pointer(&mut harness, start + egui::vec2(32., 16.), false);
    harness.run();
    let moved = bytes(&harness);
    assert_ne!(moved, text_only);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), text_only);
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Z,
    );
    harness.run();
    assert_eq!(bytes(&harness), moved, "Ctrl+Shift+Z must redo, not undo");
    toolbar(&mut harness, "撤销");
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn keyboard_history_does_not_interrupt_a_pointer_gesture() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    let start = response_rect(
        &harness,
        egui::Id::unique(("map-interface-preview-part", 0usize)),
    )
    .center();
    harness.event(egui::Event::PointerMoved(start));
    harness.step();
    pointer(&mut harness, start, true);
    harness.event(egui::Event::PointerMoved(start + egui::vec2(20., 10.)));
    harness.step();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.step();
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    harness.key_press(egui::Key::Escape);
    harness.step();
    assert!(harness.state().form.layout_workspace_active());
    harness.event(egui::Event::PointerMoved(start + egui::vec2(40., 20.)));
    pointer(&mut harness, start + egui::vec2(40., 20.), false);
    harness.run();
    assert_ne!(bytes(&harness), before);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert_eq!(doc(&harness).undo_name(), None);
    finish(harness);
}

#[test]
fn pending_edits_disable_redo_without_committing_over_the_redo_stack() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = workspace(true);
    harness.run();
    select(&mut harness, "Card");
    let before = bytes(&harness);
    replace_input(&mut harness, "按钮文字", "第一次修改");
    blur(&mut harness);
    toolbar(&mut harness, "撤销");
    assert_eq!(bytes(&harness), before);
    assert!(doc(&harness).redo_name().is_some());
    replace_input(&mut harness, "按钮文字", "尚在输入");
    assert!(harness.get_by_label("重做").accesskit_node().is_disabled());
    harness.state_mut().form.layout_command = Some(LayoutCommand::Redo);
    harness.step();
    assert_eq!(bytes(&harness), before);
    assert!(doc(&harness).redo_name().is_some());
    finish(harness);
}
