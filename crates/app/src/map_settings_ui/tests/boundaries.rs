use super::*;

#[test]
fn playable_area_margins_round_trip_to_native_local_size() {
    let local = [2, 4, 76, 70];
    assert_eq!(local_margins([80, 80], local), [2, 4, 2, 6]);
    assert_eq!(local_from_margins([80, 80], [2, 4, 2, 6]), local);
    assert_eq!(local_margins([91, 83], local), [2, 4, 13, 9]);
    assert_eq!(local_margins([76, 73], local), [2, 4, -2, -1]);
    let malformed = [i32::MAX, i32::MIN, i32::MAX, i32::MIN];
    assert_eq!(
        local_from_margins([80, 80], local_margins([80, 80], malformed)),
        malformed
    );
}

#[test]
fn map_size_applies_in_one_click_and_reports_blocked_migrations() {
    use egui_kittest::kittest::Queryable as _;
    let (mut editor, _, root) = crate::test_support::editor();
    let scene = crate::test_support::terrain_scene();
    editor.attach(&scene);
    let original_bytes = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
    let form = MapSettingsUi {
        open: true,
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
    let role = egui::accesskit::Role::SpinButton;
    for (name, displayed) in [
        ("可玩区域左侧", "2"),
        ("可玩区域顶部", "4"),
        ("可玩区域右侧", "2"),
        ("可玩区域底部", "6"),
    ] {
        let field = harness.get_by_role_and_label(role, name);
        assert_eq!(field.value().as_deref(), Some(displayed));
    }
    harness.get_by_role_and_label(role, "可玩区域底部").focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(role, "可玩区域底部")
        .type_text("8");
    harness.run();
    assert!(!harness.state().0.dirty());
    let apply = |harness: &mut egui_kittest::Harness<'_, (MapSettingsUi, Editor)>| {
        harness.get_by_label("应用地图设置").click();
        harness.step();
        let deadline = Instant::now() + Duration::from_secs(5);
        while harness.state().0.worker.is_some() {
            harness.step();
            assert!(Instant::now() < deadline, "map settings worker timeout");
            std::thread::yield_now();
        }
        harness.run();
    };

    apply(&mut harness);
    let (form, editor) = harness.state();
    assert!(!form.dirty(), "{}", form.message);
    let header = &editor.doc.as_ref().unwrap().base.header;
    assert_eq!(header.local_left, 2);
    assert_eq!(header.local_top, 4);
    assert_eq!(header.local_width, 16);
    assert_eq!(header.local_height, 8);

    for (name, size, expected_local) in [
        ("新宽度", "27", [2, 4, 23, 8]),
        ("新高度", "25", [2, 4, 23, 13]),
        ("新宽度", "24", [2, 4, 20, 13]),
    ] {
        harness.get_by_role_and_label(role, name).focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_role_and_label(role, name).type_text(size);
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        for (margin, expected) in [
            ("可玩区域左侧", "2"),
            ("可玩区域顶部", "4"),
            ("可玩区域右侧", "2"),
            ("可玩区域底部", "8"),
        ] {
            let field = harness.get_by_role_and_label(role, margin);
            assert_eq!(field.value().as_deref(), Some(expected), "{name}={size}");
        }
        assert_eq!(
            harness.state().0.options.as_ref().unwrap().local,
            expected_local
        );
    }
    apply(&mut harness);
    let (form, editor) = harness.state();
    assert!(!form.dirty(), "{}", form.message);
    let header = &editor.doc.as_ref().unwrap().base.header;
    assert_eq!((header.width, header.height), (24, 25));
    assert_eq!((header.local_width, header.local_height), (20, 13));

    for _ in 0..2 {
        harness.get_by_label("撤销").click();
        harness.run();
    }
    let bytes = |harness: &egui_kittest::Harness<'_, (MapSettingsUi, Editor)>| {
        harness
            .state()
            .1
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap()
    };
    assert_eq!(bytes(&harness), original_bytes);

    harness.get_by_label("单位为格，负数向左或向上。如 (5, -3) 表示右移 5 格、上移 3 格。");
    for name in ["原图向右移动", "原图向下移动"] {
        harness.get_by_role_and_label(role, name).focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_role_and_label(role, name).type_text("20");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
    }
    let options = harness.state_mut().0.options.as_mut().unwrap();
    assert_eq!(options.offset, [20, 20]);
    options.delete_outside = true;
    harness.run();
    apply(&mut harness);
    let form = &harness.state().0;
    assert!(form.dirty());
    assert!(form.blocked.iter().any(|item| item.blocking));
    assert_eq!(bytes(&harness), original_bytes);

    assert!(harness.query_by_label("放弃尺寸修改").is_none());
    harness.get_by_label("Close window").click();
    harness.run();
    let form = &harness.state().0;
    assert!(!form.open);
    assert!(!form.dirty());
    assert!(form.blocked.is_empty());
    assert_eq!(bytes(&harness), original_bytes);

    harness.state_mut().0.open = true;
    harness.run();
    let (form, editor) = harness.state();
    let expected = Options::from_document(editor.doc.as_ref().unwrap());
    assert_eq!(form.options.as_ref(), Some(&expected));
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
