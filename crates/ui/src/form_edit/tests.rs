use super::*;

#[test]
fn save_shortcut_commits_numeric_text_once_and_distinguishes_save_as() {
    use egui_kittest::kittest::Queryable as _;
    let mut value = 1;
    let saved = std::cell::Cell::new(None);
    let changes = std::cell::Cell::new(0);
    let mut harness = crate::test_support::harness().build_ui(|ui| {
        if number(
            ui,
            egui::DragValue::new(&mut value).range(0..=1000),
            "Count",
        )
        .changed()
        {
            changes.set(changes.get() + 1);
        }
        if let Some(as_new) = take_save_shortcut(ui.ctx()) {
            saved.set(Some((value, as_new)));
        }
    });
    harness.get_by_label("Count").focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.get_by_label("Count").type_text("123");
    harness.run();
    assert_eq!(changes.get(), 0, "typing must not commit partial numbers");
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(saved.get(), Some((123, false)));
    assert_eq!(changes.get(), 1);
    saved.set(None);
    harness.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::S,
    );
    harness.run();
    assert_eq!(saved.get(), Some((123, true)));
    assert_eq!(changes.get(), 1);
}

#[test]
fn save_keeps_text_focus_and_leaves_text_undo_to_the_field() {
    use egui_kittest::kittest::Queryable as _;
    let mut value = String::from("original");
    let saves = std::cell::Cell::new(0);
    let mut harness = crate::test_support::harness().build_ui(|ui| {
        ui.text_edit_singleline(&mut value).accessible_name("Name");
        if take_save_shortcut(ui.ctx()).is_some() {
            saves.set(saves.get() + 1);
        }
    });
    harness.get_by_label("Name").focus();
    harness.run();
    harness.get_by_label("Name").type_text(" edited");
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(saves.get(), 1);
    assert!(harness.get_by_label("Name").is_focused());
    assert!(
        harness
            .get_by_label("Name")
            .value()
            .unwrap()
            .contains("edited")
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(saves.get(), 1);
    assert_eq!(
        harness.get_by_label("Name").value().as_deref(),
        Some("original")
    );
}

#[test]
fn text_typing_waits_for_enter_and_drags_wait_for_release() {
    let ctx = egui::Context::default();
    let mut completion = EditCompletion::default();
    let mut value = String::from("name");
    let mut ready = false;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(&mut value).request_focus();
        completion.observe(ui.ctx());
    });
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Text(" edited".into())],
            ..Default::default()
        },
        |ui| {
            ui.text_edit_singleline(&mut value);
            ready = completion.ready(ui.ctx());
            completion.observe(ui.ctx());
        },
    );
    assert!(!ready, "typing must not commit partial text");
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            ui.text_edit_singleline(&mut value);
            ready = completion.ready(ui.ctx());
        },
    );
    assert!(ready, "Enter completes a single-line text edit");

    for pressed in [true, false] {
        let _ = crate::test_support::run_ui(
            &ctx,
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos: egui::pos2(50., 50.),
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
            |ui| {
                ready = EditCompletion::default().ready(ui.ctx());
            },
        );
        assert!(!ready, "drag and release frame must stay in one edit");
    }
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ready = EditCompletion::default().ready(ui.ctx());
    });
    assert!(ready);
}

#[test]
fn navigation_flushes_before_its_click_but_cancel_does_not_commit() {
    let ctx = egui::Context::default();
    let mut completion = EditCompletion::default();
    let mut value = "name".to_owned();
    let mut navigation = egui::Pos2::ZERO;
    let mut cancel = egui::Pos2::ZERO;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(&mut value).request_focus();
        navigation = ui.button("navigate").rect.center();
        let response = ui.button("cancel");
        cancel = response.rect.center();
        completion.cancel_button(&response);
        completion.observe(ui.ctx());
    });
    let mut ready = false;
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: navigation,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| ready = completion.ready(ui.ctx()),
    );
    assert!(
        ready,
        "navigation must see the completed edit before handling the click"
    );
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: navigation,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| {
            ui.text_edit_singleline(&mut value).request_focus();
            let _ = ui.button("navigate");
            let response = ui.button("cancel");
            completion.cancel_button(&response);
            completion.observe(ui.ctx());
        },
    );
    let _ = crate::test_support::run_ui(
        &ctx,
        egui::RawInput {
            events: vec![egui::Event::PointerButton {
                pos: cancel,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| ready = completion.ready(ui.ctx()),
    );
    assert!(
        !ready,
        "cancel must discard the draft without committing on mouse-down"
    );
}
