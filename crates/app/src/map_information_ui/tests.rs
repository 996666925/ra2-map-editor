use super::*;
use egui_kittest::kittest::Queryable as _;

#[test]
fn numeric_controls_keep_defaults_and_legacy_values_and_encode_percentages() {
    let mut values = [String::new(), "0.5".into(), "-1".into(), "22".into()];
    let original = values.clone();
    let mut harness = egui_kittest::Harness::<[String; 4]>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, values| {
                ui.push_id("money", |ui| {
                    integer(ui, "Money", &mut values[0], "开局资金默认值", 0, i32::MAX)
                });
                ui.push_id("fraction", |ui| {
                    fraction(ui, &mut values[1], "继承资金比例")
                });
                ui.push_id("cap", |ui| {
                    integer(
                        ui,
                        "CarryOverCap",
                        &mut values[2],
                        "继承资金上限",
                        -1,
                        i32::MAX,
                    )
                });
                ui.push_id("tech", |ui| {
                    integer(ui, "TechLevel", &mut values[3], "科技等级默认值", 0, 10)
                });
            },
            values,
        );
    harness.run();
    assert_eq!(
        harness.state(),
        &original,
        "opening must not clamp legacy values or write defaults"
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "继承资金比例")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "继承资金比例")
        .type_text("25");
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(harness.state()[1], "25%");
    harness.get_by_label("使用默认值：继承资金比例").click();
    harness.run();
    assert_eq!(harness.state()[1], "");
    harness.get_by_label("使用默认值：开局资金默认值").click();
    harness.run();
    assert_eq!(
        harness.state()[0],
        vera20k_core::sim::game_options::GameOptions::default()
            .starting_credits
            .to_string()
    );
    harness.get_by_label("不限").click();
    harness.run();
    assert_eq!(harness.state()[2], "0");
    values = harness.state().clone();
    assert_eq!(values[3], "22");
}

#[test]
fn mode_and_speed_pickers_preserve_custom_modes_and_store_engine_values() {
    let mut scene = crate::test_support::terrain_scene();
    let mut resources = ra2_map_assets::mission_resources::MissionResources::default();
    resources.choices.insert(
        "GameMode".into(),
        vec![
            ("standard".into(), "作战".into()),
            ("teamgame".into(), "团队".into()),
        ],
    );
    scene.mission_resources = std::sync::Arc::new(resources);
    let mut harness = egui_kittest::Harness::<[String; 2]>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, values| {
                modes(ui, &mut values[0], &scene, "适用游戏模式");
                speed(ui, &mut values[1], "游戏速度默认值");
            },
            ["custom-mode".into(), String::new()],
        );
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "适用游戏模式")
        .click();
    harness.run();
    harness.get_by_label("作战 · standard").click();
    harness.run();
    harness.get_by_label("团队 · teamgame").click();
    harness.run();
    assert_eq!(harness.state()[0], "custom-mode,standard,teamgame");
    harness.key_press(egui::Key::Escape);
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "游戏速度默认值")
        .click();
    harness.run();
    harness.get_by_label("90 TPS").scroll_to_me();
    harness.run();
    harness.get_by_label("90 TPS").click();
    harness.run();
    assert_eq!(harness.state()[1], "8");
}

#[test]
fn map_information_boolean_controls_preserve_defaults_until_selected() {
    let (editor, _, root) = crate::test_support::editor();
    let draft = Draft::read(editor.doc.as_ref().unwrap());
    let original = draft.clone();
    let scene = crate::test_support::terrain_scene();
    let doc = editor.doc.as_ref().unwrap();
    let mut name = doc.ini_text("Basic", "Name");
    let mut author = doc.ini_text("Basic", "Author");
    let mut players = 2;
    let mut harness = egui_kittest::Harness::<(Draft, Draft)>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([1000., 1000.])
        .build_ui_state(
            |ui, (draft, original)| {
                show(
                    ui,
                    draft,
                    original,
                    doc,
                    &scene,
                    IdentityFields {
                        name: &mut name,
                        author: &mut author,
                        players: &mut players,
                    },
                )
            },
            (draft, original.clone()),
        );
    #[cfg(feature = "ui-test-video")]
    {
        harness.get_by_label("基本信息").click();
        harness.run();
        harness.get_by_label("单人任务与战役流程").click();
        harness.run();
        let output =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/choose-map-button");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("campaign.png"))
            .unwrap();
        harness.get_by_label("单人任务与战役流程").click();
        harness.run();
    }
    harness.get_by_label("资源与场景规则").click();
    harness.run();
    assert_eq!(harness.state().0, original);
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "免费雷达")
        .click();
    harness.run();
    harness.get_by_label("开启").click();
    harness.run();
    assert_eq!(harness.state().0.values[&("Basic", "FreeRadar")], "yes");
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "免费雷达")
        .click();
    harness.run();
    harness.get_by_label("使用默认值").click();
    harness.run();
    assert_eq!(harness.state().0, original);
    harness.get_by_label("资源与场景规则").click();
    harness.run();
    harness.get_by_label("多人开局默认值").click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "开局有基地车")
        .click();
    harness.run();
    harness.get_by_label("关闭").click();
    harness.run();
    assert_eq!(
        harness.state().0.values[&("MultiplayerDialogSettings", "Bases")],
        "no"
    );
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/choose-map-button");
        harness
            .render()
            .unwrap()
            .save(output.join("multiplayer.png"))
            .unwrap();
    }
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "开局有基地车")
        .click();
    harness.run();
    harness.get_by_label("使用默认值").click();
    harness.run();
    assert_eq!(
        harness.state().0.values[&("MultiplayerDialogSettings", "Bases")],
        ""
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
