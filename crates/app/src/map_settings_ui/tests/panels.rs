use super::*;

#[test]
fn room_option_tabs_do_not_expand_map_settings_window() {
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let form = MapSettingsUi {
        open: true,
        tab: 5,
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

    for tab in [5, 6] {
        harness.state_mut().0.tab = tab;
        for _ in 0..3 {
            harness.run();
        }
        let window = harness
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("map-properties")))
            .unwrap();
        assert!(
            window.height() <= 695.0,
            "room settings tab {tab} expanded the settings window: {window:?}"
        );
    }
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_interface_is_edited_in_the_main_workspace_not_the_settings_window() {
    use egui_kittest::kittest::Queryable as _;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let form = MapSettingsUi {
        open: true,
        tab: 7,
        ..Default::default()
    };
    let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_size([1200., 850.])
        .build_ui_state(
            |ui, (form, editor)| {
                let ctx = ui.ctx().clone();
                form.show_layout_toolbar(ui, editor);
                ui.columns(3, |columns| {
                    form.show_layout_components(&mut columns[0]);
                    form.show_layout_properties(&mut columns[2], Some(&scene.mission_resources));
                    form.show_layout_workspace(&mut columns[1], &ctx, editor, &scene);
                });
            },
            (form, editor),
        );
    harness.run();
    for label in ["地图界面编辑", "组件层级", "添加组件", "画布尺寸"] {
        assert!(harness.query_by_label(label).is_some(), "missing {label}");
    }
    assert!(harness.query_by_label("应用更改").is_none());
    assert!(harness.query_by_label("应用修改").is_none());
    assert!(
        harness
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("map-properties")))
            .is_none()
    );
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
    harness.get_by_label("添加组件").click();
    harness.run();
    harness.get_by_label("文本").click();
    harness.run();
    assert!(!harness.state().0.dirty());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("VeraUI", "Parts"),
        "Part1"
    );
    harness.get_by_label("撤销").click();
    harness.run();
    assert!(
        harness
            .state()
            .0
            .ui_layout
            .as_ref()
            .unwrap()
            .parts
            .is_empty()
    );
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
    harness.get_by_label("重做").click();
    harness.run();
    assert_eq!(harness.state().0.ui_layout.as_ref().unwrap().parts.len(), 1);
    harness.get_by_label("选择组件 Part1").click();
    harness.run();
    harness.get_by_label("复制组件").click();
    harness.run();
    assert_eq!(harness.state().0.ui_layout.as_ref().unwrap().parts.len(), 2);
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    harness.run();
    assert_eq!(harness.state().0.ui_layout.as_ref().unwrap().parts.len(), 1);
    harness.get_by_label("右下锚点").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("VeraUI.Part1", "Hold"),
        "BottomRight"
    );
    harness.get_by_label("组件屏幕居中").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("VeraUI.Part1", "Hold"),
        "Middle"
    );
    harness.get_by_label("返回地图").click();
    harness.run();
    assert!(!harness.state().0.layout_workspace_active());
    assert_eq!(
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .ini_text("VeraUI.Part1", "Hold"),
        "Middle"
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn production_settings_apply_and_undo_through_map_settings() {
    use egui_kittest::kittest::Queryable as _;
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (mut editor, _, root) = crate::test_support::editor();
    let mut scene = crate::test_support::terrain_scene();
    std::sync::Arc::make_mut(&mut scene.catalog).production_inventory = Some(std::sync::Arc::new(
        [
            ("ORCA".into(), [Restriction::Air].into_iter().collect()),
            ("DEST".into(), [Restriction::Naval].into_iter().collect()),
        ]
        .into_iter()
        .collect(),
    ));
    editor.attach(&scene);
    let form = MapSettingsUi {
        open: true,
        tab: 4,
        ..Default::default()
    };
    let scene = std::cell::RefCell::new(scene);
    let loading = std::cell::Cell::new(false);
    let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(std::sync::Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([1000., 850.])
        .build_ui_state(
            |ui, (form, editor)| form.show(ui.ctx(), editor, &scene.borrow(), loading.get()),
            (form, editor),
        );
    harness.get_by_label("禁止生产空军").click();
    harness.run();
    harness.get_by_label("禁止生产海军").click();
    harness.run();
    assert!(harness.state().0.dirty());
    let doc = harness.state().1.doc.as_ref().unwrap();
    assert!(production_settings::read(doc).is_empty());
    harness.get_by_label("应用生产限制").click();
    harness.run();
    assert!(!harness.state().0.dirty());
    let doc = harness.state().1.doc.as_ref().unwrap();
    assert_eq!(doc.ini_text("ORCA", "TechLevel"), "-1");
    assert_eq!(doc.ini_text("DEST", "BuildLimit"), "0");
    let applied_state = doc.state_id;
    harness.get_by_label("禁止生产空军").click();
    harness.run();
    assert!(harness.state().0.dirty());
    assert!(harness.query_by_label("取消本次输入").is_none());
    harness.get_by_label("Close window").click();
    harness.run();
    let (form, editor) = harness.state();
    assert!(!form.open);
    assert!(!form.dirty());
    let doc = editor.doc.as_ref().unwrap();
    assert_eq!(doc.state_id, applied_state);
    assert_eq!(doc.ini_text("ORCA", "TechLevel"), "-1");
    assert!(form.production.contains(&Restriction::Air));
    harness.state_mut().0.open = true;
    harness.run();

    let mut updated = scene.borrow_mut();
    let catalog = std::sync::Arc::make_mut(&mut updated.catalog);
    let types = std::sync::Arc::make_mut(catalog.production_inventory.as_mut().unwrap());
    types.remove("ORCA");
    types.insert("MODEJET".into(), [Restriction::Air].into_iter().collect());
    drop(updated);
    loading.set(true);
    harness.run();
    assert!(
        harness
            .query_by_label("生产规则与当前类型清单不一致，请重新应用。")
            .is_none()
    );
    loading.set(false);
    harness.run();
    assert!(
        harness
            .query_by_label("生产规则与当前类型清单不一致，请重新应用。")
            .is_some()
    );
    assert!(!harness.state().0.dirty());
    harness.get_by_label("应用生产限制").click();
    harness.run();
    let doc = harness.state().1.doc.as_ref().unwrap();
    assert!(doc.ini_value("ORCA", "TechLevel").is_none());
    assert_eq!(doc.ini_text("MODEJET", "BuildLimit"), "0");
    harness.get_by_label("撤销").click();
    harness.run();
    let doc = harness.state().1.doc.as_ref().unwrap();
    assert_eq!(doc.ini_text("ORCA", "TechLevel"), "-1");
    assert!(doc.ini_value("MODEJET", "BuildLimit").is_none());
    harness.get_by_label("撤销").click();
    harness.run();
    let doc = harness.state().1.doc.as_ref().unwrap();
    assert!(production_settings::read(doc).is_empty());
    assert!(doc.ini_value("ORCA", "TechLevel").is_none());
    assert!(doc.ini_value("DEST", "BuildLimit").is_none());
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
