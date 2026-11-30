use super::*;

#[test]
fn crate_settings_finish_for_save_and_protect_invalid_or_stale_drafts() {
    let (mut editor, ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let mut form = MapSettingsUi {
        open: true,
        tab: 2,
        ..Default::default()
    };
    form.load(editor.doc.as_ref().unwrap());
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    form.crates
        .as_mut()
        .unwrap()
        .values
        .insert("CrateRegen".into(), "0.5".into());
    form.crates_editing = true;
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(
            form.crates
                .as_mut()
                .unwrap()
                .values
                .get_mut("CrateRegen")
                .unwrap(),
        )
        .request_focus();
        form.completion.observe(ui.ctx());
        form.finish_edits(ui.ctx(), &mut editor, &scene);
        assert!(form.dirty(), "typing stays a draft");
        form.finish_for_save(ui.ctx(), &mut editor, &scene);
    });
    assert!(!form.dirty());
    assert_eq!(
        editor
            .doc
            .as_ref()
            .unwrap()
            .ini_text("CrateRules", "CrateRegen"),
        "0.5"
    );
    let after = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    editor.history(false, &scene);
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        before
    );
    editor.history(true, &scene);
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        after
    );

    form.load(editor.doc.as_ref().unwrap());
    form.crates
        .as_mut()
        .unwrap()
        .values
        .insert("CrateRegen".into(), "NaN".into());
    form.crates_editing = true;
    form.finish_for_save(&ctx, &mut editor, &scene);
    assert!(!form.allow_leave());
    assert_eq!(
        editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
        after
    );
    assert_eq!(form.crates.as_ref().unwrap().values["CrateRegen"], "NaN");
    form.crates
        .as_mut()
        .unwrap()
        .values
        .insert("CrateRegen".into(), "1".into());
    editor
        .doc
        .as_mut()
        .unwrap()
        .set_ini("CrateRules", "CrateRegen", Some(b"2".to_vec()))
        .unwrap();
    editor.commit(&scene, "external edit");
    form.finish_for_save(&ctx, &mut editor, &scene);
    assert!(form.message.contains("文档已变化"));
    assert_eq!(
        editor
            .doc
            .as_ref()
            .unwrap()
            .ini_text("CrateRules", "CrateRegen"),
        "2"
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn crate_panel_typing_close_reset_and_undo_use_real_widgets() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _ctx, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let form = MapSettingsUi {
        open: true,
        tab: 2,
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
            |ui, (form, editor)| form.show(ui.ctx(), editor, &scene, false),
            (form, editor),
        );
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "刷新间隔（游戏分钟）")
        .focus();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "刷新间隔（游戏分钟）")
        .type_text("0.5");
    harness.run();
    assert!(harness.state().0.dirty());
    assert!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("CrateRules", "CrateRegen")
            .is_empty()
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
            .ini_text("CrateRules", "CrateRegen"),
        "0.5"
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
        .focus();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
        .type_text("-1");
    harness.run();
    harness.key_press(egui::Key::Enter);
    harness.run();
    assert!(harness.state().0.dirty());
    assert!(harness.query_by_label("取消本次输入").is_none());
    harness.get_by_label("Close window").click();
    harness.run();
    assert!(!harness.state().0.open);
    assert!(!harness.state().0.dirty());
    assert!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("CrateRules", "CrateMinimum")
            .is_empty()
    );
    harness.state_mut().0.open = true;
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
        .focus();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
        .type_text("4");
    harness.run();
    assert!(harness.state().0.dirty());
    harness.get_by_label("Close window").click();
    harness.run();
    assert!(!harness.state().0.open);
    assert!(!harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("CrateRules", "CrateMinimum"),
        "4"
    );
    harness.state_mut().0.open = true;
    harness.run();
    harness.get_by_label("全部继承游戏 / Mod 规则").click();
    harness.run();
    assert!(!harness.state().0.dirty());
    assert!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("CrateRules", "CrateRegen")
            .is_empty()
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
            .ini_text("CrateRules", "CrateRegen"),
        "0.5"
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
