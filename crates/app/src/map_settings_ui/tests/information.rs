use super::*;

#[test]
fn movement_hint_fits_beside_offset_inputs() {
    use crate::i18n::{Language, enter, text};
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    for language in [Language::Chinese, Language::English] {
        let _language = enter(language);
        let form = MapSettingsUi {
            open: true,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, form| form.show(ui.ctx(), &mut editor, &scene, false),
                form,
            );
        for size in [[1000., 850.], [750., 600.], [600., 480.], [1000., 850.]] {
            harness.set_size(size.into());
            harness.run();
            let window = harness
                .ctx
                .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                .unwrap();
            let right = harness.get_by_label(text("原图向右移动")).rect();
            let down = harness.get_by_label(text("原图向下移动")).rect();
            let hint = harness
                .get_by_label(text(
                    "单位为格，负数向左或向上。如 (5, -3) 表示右移 5 格、上移 3 格。",
                ))
                .rect();
            assert!(
                [right, down, hint]
                    .into_iter()
                    .all(|widget| window.contains_rect(widget)),
                "offset row outside the dialog at {size:?} in {language:?}: window={window:?}, right={right:?}, down={down:?}, hint={hint:?}"
            );
            assert!(right.right() <= down.left() && down.right() <= hint.left());
            assert!((right.center().y - down.center().y).abs() <= 1.);
            assert!(hint.y_range().contains(down.center().y));
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_information_mode_input_applies_on_enter_through_the_form() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let form = MapSettingsUi {
        open: true,
        tab: 3,
        ..Default::default()
    };
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([1000., 1000.])
        .build_ui_state(
            |ui, (form, editor)| form.show(ui.ctx(), editor, &scene, false),
            (form, editor),
        );
    harness.get_by_label("自定义模式…").scroll_to_me();
    harness.run();
    harness.get_by_label("自定义模式…").click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "适用游戏模式")
        .focus();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "适用游戏模式")
        .type_text("standard,teamgame");
    harness.run();
    assert!(harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(!harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("Basic", "GameMode"),
        "standard,teamgame"
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_information_save_is_atomic_and_reloads_normalized_values_after_history() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MapSettingsUi {
        open: true,
        tab: 3,
        ..Default::default()
    };
    form.load(editor.doc.as_ref().unwrap());
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    form.name = Some("新的地图".into());
    let info = form.info.as_mut().unwrap();
    info.values
        .insert(("Basic", "CarryOverMoney"), "NaN".into());
    info.values.insert(("Basic", "FreeRadar"), "yes".into());
    info.values
        .insert(("MultiplayerDialogSettings", "Bases"), "no".into());
    form.info_editing = true;
    form.finish_for_save(&ctx, &mut editor, &scene);
    assert!(form.dirty());
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    form.info
        .as_mut()
        .unwrap()
        .values
        .insert(("Basic", "CarryOverMoney"), " 50% ".into());
    form.finish_for_save(&ctx, &mut editor, &scene);
    assert!(!form.dirty());
    assert_eq!(
        form.info.as_ref().unwrap().values[&("Basic", "CarryOverMoney")],
        "50%"
    );
    assert_eq!(
        editor
            .doc
            .as_ref()
            .unwrap()
            .ini_text("MultiplayerDialogSettings", "Bases"),
        "no"
    );
    assert_eq!(
        editor.doc.as_ref().unwrap().ini_text("Basic", "FreeRadar"),
        "yes"
    );
    let after = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    editor.history(false, &scene);
    crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.show(ui.ctx(), &mut editor, &scene, false)
    });
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    assert_eq!(
        form.info.as_ref().unwrap().values[&("Basic", "FreeRadar")],
        ""
    );
    editor.history(true, &scene);
    crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        form.show(ui.ctx(), &mut editor, &scene, false)
    });
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        after
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn start_count_input_commits_before_save_and_navigation_and_supports_history() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let form = MapSettingsUi {
        open: true,
        tab: 3,
        ..Default::default()
    };
    let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([1000., 850.])
        .build_ui_state(
            |ui, (form, editor): &mut (MapSettingsUi, Editor)| {
                form.show(ui.ctx(), editor, &scene, false);
                if crate::form_edit::take_save_shortcut(ui.ctx()).is_some() {
                    form.finish_for_save(ui.ctx(), editor, &scene);
                }
            },
            (form, editor),
        );
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
        .type_text("4");
    harness.run();
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert_eq!(
        ra2_map_document::player_starts::from_document(harness.state().1.doc.as_ref().unwrap()),
        vec![0, 1, 2, 3]
    );
    assert!(!harness.state().0.dirty());
    harness.get_by_label("撤销").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness.get_by_label("取消撤销").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("Basic", "MaxPlayers"),
        "4"
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
        .type_text("2");
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert_eq!(
        ra2_map_document::player_starts::from_document(harness.state().1.doc.as_ref().unwrap()),
        vec![0, 1]
    );
    assert!(!harness.state().0.dirty());

    for (via_accesskit, text, expected) in [(false, "5", 5), (true, "6", 6)] {
        let (role, label) = (egui::accesskit::Role::SpinButton, "出生点数量");
        harness.get_by_role_and_label(role, label).focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_role_and_label(role, label).type_text(text);
        harness.run();
        let tab = harness.get_by_label("箱子设置");
        if via_accesskit {
            tab.click_accesskit();
        } else {
            tab.click();
        }
        harness.run();
        let (form, editor) = harness.state();
        assert_eq!(form.tab, 2);
        assert!(!form.dirty());
        assert_eq!(
            ra2_map_document::player_starts::from_document(editor.doc.as_ref().unwrap()),
            (0..expected).collect::<Vec<_>>(),
            "switching tabs via AccessKit: {via_accesskit}"
        );
        harness.get_by_label("地图信息").click();
        harness.run();
    }

    for via_accesskit in [false, true] {
        harness.state_mut().0.open = true;
        harness.run();
        let input = || (egui::accesskit::Role::SpinButton, "出生点数量");
        harness.get_by_role_and_label(input().0, input().1).focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        let (text, expected) = if via_accesskit { ("3", 3) } else { ("4", 4) };
        harness
            .get_by_role_and_label(input().0, input().1)
            .type_text(text);
        harness.run();
        let close = harness.get_by_label("Close window");
        if via_accesskit {
            close.click_accesskit();
        } else {
            close.click();
        }
        harness.run();
        let (form, editor) = harness.state();
        assert!(!form.open);
        assert!(!form.dirty());
        assert_eq!(
            ra2_map_document::player_starts::from_document(editor.doc.as_ref().unwrap()),
            (0..expected).collect::<Vec<_>>()
        );
    }
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_name_input_commits_on_enter_and_save_and_discards_invalid_input_on_close() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let form = MapSettingsUi {
        open: true,
        tab: 3,
        ..Default::default()
    };
    let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([1000., 850.])
        .build_ui_state(
            |ui, (form, editor)| {
                form.show(ui.ctx(), editor, &scene, false);
                if crate::form_edit::take_save_shortcut(ui.ctx()).is_some() {
                    form.finish_for_save(ui.ctx(), editor, &scene);
                }
            },
            (form, editor),
        );
    let input = || (egui::accesskit::Role::TextInput, "地图名称");
    harness.get_by_role_and_label(input().0, input().1).focus();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(input().0, input().1)
        .type_text("中文地图");
    harness.run();
    assert!(harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(!harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("Basic", "Name"),
        "中文地图"
    );
    harness.get_by_label("撤销").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness.get_by_label("取消撤销").click();
    harness.run();
    assert_eq!(harness.state().0.name.as_deref(), Some("中文地图"));
    harness.get_by_role_and_label(input().0, input().1).focus();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(input().0, input().1)
        .type_text("  保存前修改  ");
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert!(!harness.state().0.dirty());
    let doc = harness.state().1.doc.as_ref().unwrap();
    assert_eq!(doc.ini_text("Basic", "Name"), "保存前修改");
    let (source, _) = ra2_map_document::source::SourceMap::parse(
        "map.map".into(),
        "test".into(),
        doc.snapshot().bytes().unwrap(),
    )
    .unwrap();
    assert_eq!(source.title, "保存前修改");
    harness.get_by_role_and_label(input().0, input().1).focus();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness.key_press(egui::Key::Backspace);
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
    harness.run();
    assert!(harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("Basic", "Name"),
        "保存前修改"
    );
    assert!(harness.query_by_label("取消本次输入").is_none());
    harness.get_by_label("Close window").click();
    harness.run();
    assert!(!harness.state().0.open);
    assert!(!harness.state().0.dirty());
    assert_eq!(harness.state().0.name.as_deref(), Some("保存前修改"));
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
