use super::*;
use egui_kittest::kittest::Queryable as _;

#[test]
fn picker_search_selects_from_an_empty_value_and_preserves_unknown_ids() {
    let mut value = "MOD_CUSTOM".to_owned();
    let choices = choices();
    let mut harness = crate::test_support::harness()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([420., 360.])
        .build_ui(|ui| {
            picker(
                ui,
                ui.make_persistent_id("picker"),
                &mut value,
                &choices,
                "Type",
            );
        });
    harness.run();
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/custom-button");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("closed.png"))
            .unwrap();
    }
    harness.get_by_label("自定义…").click();
    harness.run();
    assert_eq!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "Type")
            .value()
            .as_deref(),
        Some("MOD_CUSTOM")
    );
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/custom-button");
        harness
            .render()
            .unwrap()
            .save(output.join("open.png"))
            .unwrap();
    }
    harness.get_by_label("自定义…").click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Type")
        .click();
    harness.run();
    harness.get_by_label("使用默认值").click();
    harness.run();
    assert_eq!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Type")
            .value()
            .as_deref(),
        Some("使用默认值")
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "Type")
        .click();
    harness.run();
    harness.get_by_label("搜索Type").type_text("grizzly");
    harness.run();
    harness.get_by_label("TANK · Grizzly Tank").click();
    harness.run();
    drop(harness);
    assert_eq!(value, "TANK");
}

fn choices() -> Vec<(String, String)> {
    vec![
        ("E1".into(), "GI".into()),
        ("E2".into(), "Conscript".into()),
        ("TANK".into(), "Grizzly Tank".into()),
    ]
}

#[test]
fn reference_completion_accepts_a_display_name_search_as_an_id() {
    let mut text = String::new();
    let mut harness = crate::test_support::harness().build_ui(|ui| {
        reference(
            ui,
            ui.make_persistent_id("type"),
            &mut text,
            &choices(),
            "Type ID",
            200.,
        );
    });
    harness.get_by_label("Type ID").focus();
    harness.get_by_label("Type ID").type_text("grizzly");
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(
        harness.ctx.text_edit_focused(),
        "accepting a suggestion keeps keyboard focus"
    );
    drop(harness);
    assert_eq!(text, "TANK");
}

#[test]
fn reference_completion_navigation_escape_and_unknown_ids_preserve_free_text() {
    let mut text = String::new();
    let mut harness = crate::test_support::harness().build_ui(|ui| {
        reference(
            ui,
            ui.make_persistent_id("type"),
            &mut text,
            &choices(),
            "Type ID",
            200.,
        );
    });
    harness.get_by_label("Type ID").focus();
    harness.get_by_label("Type ID").type_text("E");
    harness.run();
    harness.key_press(egui::Key::ArrowDown);
    harness.run();
    harness.key_press(egui::Key::Tab);
    harness.run();
    assert_eq!(
        harness.get_by_label("Type ID").value().as_deref(),
        Some("E2")
    );
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.get_by_label("Type ID").type_text("MOD_UNLISTED");
    harness.run();
    harness.key_press(egui::Key::Escape);
    harness.run();
    drop(harness);
    assert_eq!(text, "MOD_UNLISTED");
}

#[test]
fn reference_completion_replaces_a_whole_operand_when_the_cursor_is_in_the_middle() {
    let mut text = "grizzly".to_owned();
    let mut harness = crate::test_support::harness().build_ui(|ui| {
        reference(
            ui,
            ui.make_persistent_id("type"),
            &mut text,
            &choices(),
            "Type ID",
            200.,
        );
    });
    harness.get_by_label("Type ID").focus();
    harness.run();
    harness.key_press(egui::Key::Home);
    harness.run();
    harness.key_press(egui::Key::ArrowRight);
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    drop(harness);
    assert_eq!(text, "TANK");
}

#[test]
fn reference_suggestions_match_ids_and_chinese_labels_and_bound_large_catalogs() {
    let choices = vec![
        ("E1".into(), "美国大兵".into()),
        ("e2".into(), "动员兵".into()),
    ];
    assert_eq!(suggestions("大兵", &choices)[0].insert, "E1");
    assert_eq!(suggestions("E", &choices).len(), 2);
    assert!(suggestions("E1", &choices).is_empty());
    assert!(suggestions("", &choices).is_empty());
    assert!(suggestions("MOD_ID", &choices).is_empty());
    let large = (0..1000)
        .map(|i| (format!("UNIT{i}"), "Unit".into()))
        .collect::<Vec<_>>();
    assert_eq!(suggestions("unit", &large).len(), 50);
}

#[test]
fn reference_popup_blocks_save_and_completes_before_a_field_can_commit() {
    let mut text = String::new();
    let saves = std::cell::Cell::new(0);
    let mut completion = crate::form_edit::EditCompletion::default();
    let mut harness = crate::test_support::harness().build_ui(|ui| {
        // The app's logic phase checks completion before drawing widgets.
        if is_open(ui.ctx()) {
            assert!(!completion.ready(ui.ctx()));
        }
        reference(
            ui,
            ui.make_persistent_id("type"),
            &mut text,
            &choices(),
            "Type ID",
            200.,
        );
        completion.observe(ui.ctx());
        if crate::form_edit::take_save_shortcut(ui.ctx()).is_some() {
            saves.set(saves.get() + 1);
        }
    });
    harness.get_by_label("Type ID").focus();
    harness.get_by_label("Type ID").type_text("grizzly");
    harness.run();
    assert!(is_open(&harness.ctx));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(saves.get(), 0);
    harness.get_by_label("TANK · Grizzly Tank").click();
    harness.run();
    assert_eq!(
        harness.get_by_label("Type ID").value().as_deref(),
        Some("TANK")
    );
    assert!(!is_open(&harness.ctx));
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(saves.get(), 1);
}
