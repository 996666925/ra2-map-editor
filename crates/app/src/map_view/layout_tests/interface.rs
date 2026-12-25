use super::*;

#[test]
fn map_interface_entry_sits_right_of_flat_mode_and_opens_the_main_workspace() {
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    view.scene = Some(scene);
    let layout_sizes = std::sync::Arc::new(std::sync::Mutex::new([0.0; 3]));
    let measured_sizes = layout_sizes.clone();
    let mut workspace = crate::workspace::Workspace::default();
    let mut harness = crate::test_support::harness()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui(|ui| {
            if !view.layout_workspace_active() {
                egui::Panel::top("map-interface-entry-tools")
                    .show(ui, |ui| view.action_bar(ui, "D:/YR"));
            }
            if view.layout_workspace_active() {
                egui::Panel::top("map-interface-actions")
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 6)))
                    .show(ui, |ui| view.layout_toolbar(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| {
                        let width = ui.available_width();
                        workspace.show(ui, &mut view, None);
                        let rects = workspace.panel_rects(&view, width);
                        *measured_sizes.lock().unwrap() =
                            [rects[0].width(), rects[1].width(), rects[3].width()];
                    });
            } else {
                egui::CentralPanel::default().show(ui, |ui| view.canvas_inner(ui, None));
            }
        });
    harness.run();
    let flat = harness.get_by_label("2D 地形").rect();
    let interface = harness.get_by_label("地图界面").rect();
    assert!(
        interface.left() >= flat.right(),
        "interface entry must sit after flat mode: {flat:?}, {interface:?}"
    );
    harness.get_by_label("地图界面").click();
    harness.run();
    assert!(
        harness
            .query_by_role_and_label(egui::accesskit::Role::Label, "组件层级")
            .is_some()
    );
    assert!(harness.query_by_label("属性").is_some());
    assert!(harness.query_by_label("画布尺寸").is_some());
    assert!(harness.query_by_label("2D 地形").is_none());
    assert!(harness.query_by_label("框架").is_none());
    assert!(
        harness
            .ctx
            .memory(|memory| memory.area_rect(egui::Id::unique("map-properties")))
            .is_none()
    );
    for size in [[1280.0, 800.0], [900.0, 600.0]] {
        harness.set_size(size.into());
        harness.run();
        let [left, right, canvas] = *layout_sizes.lock().unwrap();
        assert!(
            canvas >= 200.0,
            "canvas is squeezed at {size:?}: tree={left}, inspector={right}, canvas={canvas}"
        );
    }
    harness.set_size([1280.0, 800.0].into());
    harness.run();
    assert!(harness.query_by_label("＋ 添加文本组件").is_some());
    assert!(harness.query_by_label("＋ 添加按钮组件").is_some());
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("empty-state.png"))
            .unwrap();
    }
    harness.get_by_label("＋ 添加文本组件").click();
    harness.run();
    harness.get_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字");
    harness.get_by_label("右下锚点").click();
    harness.run();
    harness.get_by_label("组件屏幕居中").click();
    harness.run();
    assert!(harness.query_by_label("应用更改").is_none());
    assert!(harness.query_by_label("应用修改").is_none());
    #[cfg(feature = "ui-test-video")]
    {
        let output =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-interface-editor");
        std::fs::create_dir_all(&output).unwrap();
        harness
            .render()
            .unwrap()
            .save(output.join("workspace.png"))
            .unwrap();
    }
    drop(harness);
    assert!(view.layout_workspace_active());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_interface_playtest_flushes_focused_input_and_opens_the_shared_setup() {
    use egui_kittest::kittest::NodeT as _;

    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    let doc = view.editor.document_mut_for_test().unwrap();
    for (section, key, value) in [
        ("VeraUI", "Parts", "Caption"),
        ("VeraUI.Caption", "Type", "Text"),
        ("VeraUI.Caption", "Label", "original"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    view.editor.commit(&scene, "fixture");
    view.workbench
        .map_settings
        .enter_layout_workspace(view.editor.document().unwrap());
    view.scene = Some(scene);
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_max_steps(16)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, view| {
                egui::Panel::top("playtest-layout-actions").show(ui, |ui| view.layout_toolbar(ui));
                egui::Panel::left("playtest-layout-tree")
                    .default_size(260.)
                    .show(ui, |ui| view.layout_components(ui));
                egui::Panel::right("playtest-layout-inspector")
                    .default_size(300.)
                    .show(ui, |ui| view.layout_properties(ui));
                egui::CentralPanel::default().show(ui, |ui| view.layout_workspace(ui));
                view.settings_dialogs(ui.ctx(), &mut String::new());
            },
            view,
        );
    harness.run();
    for size in [[1280., 800.], [900., 600.]] {
        harness.set_size(size.into());
        harness.run();
        let play = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "试玩")
            .rect();
        let save = harness.get_by_label("保存地图").rect();
        assert!(
            play.left() > save.right() && play.right() <= size[0],
            "{play:?}"
        );
    }
    harness.set_size([1280., 800.].into());
    harness.run();
    harness.get_by_label("选择组件 Caption").click();
    harness.run();
    let before = harness
        .state()
        .editor
        .document()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "显示文字")
        .type_text("current UI");
    harness.run();
    assert!(harness.ctx.text_edit_focused());
    assert_eq!(
        harness
            .state()
            .editor
            .document()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::Button, "试玩")
        .click();
    harness.run();
    let view = harness.state();
    assert!(view.workbench.playtest);
    assert!(view.layout_workspace_active());
    assert_eq!(
        view.editor
            .document()
            .unwrap()
            .ini_text("VeraUI.Caption", "Label"),
        "current UI"
    );
    assert!(!view.workbench.map_settings.dirty());
    assert!(
        !view.editor.launching,
        "opening setup must not start a process"
    );
    assert!(harness.query_by_label("启动试玩").is_some());
    assert!(
        harness
            .query_by_label(
                "请完成或取消任务输入。地图设置中的修改须先应用，或关闭地图设置放弃未生效的修改。"
            )
            .is_none()
    );
    harness.state_mut().workbench.playtest = false;
    harness.run();
    harness.get_by_label("撤销").click();
    harness.run();
    assert_eq!(
        harness
            .state()
            .editor
            .document()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称")
        .focus();
    harness.run();
    harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    harness
        .get_by_role_and_label(egui::accesskit::Role::TextInput, "组件名称")
        .type_text("invalid name");
    harness.run();
    assert!(
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, "试玩")
            .accesskit_node()
            .is_disabled()
    );
    assert!(!harness.state().workbench.playtest);
    assert_eq!(
        harness
            .state()
            .editor
            .document()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    let view = harness.into_state();
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn map_interface_webp_import_requests_the_shared_resource_refresh() {
    use crate::map_ui_layout::{Draft, art_import};
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (mut view, root) = view();
    let scene = terrain_scene();
    view.editor.attach(&scene);
    let doc = view.editor.document_mut_for_test().unwrap();
    for (section, key, value) in [
        ("VeraUI", "Parts", "Logo"),
        ("VeraUI.Logo", "Type", "Image"),
        ("VeraUI.Logo", "Art", "old.pcx"),
    ] {
        doc.set_ini(section, key, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    view.editor.commit(&scene, "fixture");
    let map = root.join("mission.yrm");
    let doc = view.editor.document().unwrap();
    let before = doc.snapshot().bytes().unwrap();
    std::fs::write(&map, &before).unwrap();
    view.workbench.map_settings.enter_layout_workspace(doc);
    view.editor.set_target_for_test(Some(map.clone()));
    view.editor.refresh = false;
    view.editor.finish_structural_refresh();
    view.scene = Some(scene);
    let source = root.join("logo.webp");
    image::save_buffer_with_format(
        &source,
        &[1, 2, 3, 255],
        1,
        1,
        image::ColorType::Rgba8,
        image::ImageFormat::WebP,
    )
    .unwrap();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_max_steps(16)
        .with_size([1280., 800.])
        .build_ui_state(
            |ui, view| {
                egui::Panel::top("import-layout-actions").show(ui, |ui| view.layout_toolbar(ui));
                egui::CentralPanel::default().show(ui, |ui| view.layout_workspace(ui));
            },
            view,
        );
    harness.run();
    let draft = Draft::read(harness.state().editor.document().unwrap());
    assert!(art_import::queue(&harness.ctx, &draft.parts[0], source));
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        harness.step();
        if harness.state().map_resources_refresh {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "resource refresh never requested"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run();
    let view = harness.state_mut();
    assert!(view.editor.refresh && view.editor.structural_refresh_pending());
    assert!(
        view.workbench
            .map_settings
            .take_layout_art_resources()
            .is_none(),
        "MapView must consume the result, not leave it in an editor-only queue"
    );
    let doc = view.editor.document().unwrap();
    let name = doc.ini_text("VeraUI.Logo", "Art");
    assert!(name.starts_with("mui_") && name.ends_with(".webp"));
    let config = ra2_map_assets::map_resources::MapResources::read(&map)
        .unwrap()
        .unwrap();
    let webp = std::fs::read(config.high_priority[0].path.join(&name)).unwrap();
    assert_eq!(webp, std::fs::read(root.join("logo.webp")).unwrap());
    assert_eq!(std::fs::read(&map).unwrap(), before);
    assert_eq!(doc.undo_name(), Some("地图界面布局"));
    let view = harness.into_state();
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
