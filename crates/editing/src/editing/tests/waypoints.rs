use super::*;
use egui_kittest::kittest::Queryable as _;

#[test]
fn waypoint_number_property_edits_canvas_selection_and_preserves_history() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .waypoint(42, [20, 20])
        .unwrap();
    editor.commit(&scene, "fixture");
    let id = editor
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    editor.waypoint = 99;
    editor.pointer(&scene, Some([20, 20]), true, false, true, Some(id));
    assert_eq!(editor.selected, Some(id));
    assert_eq!(editor.property_draft.waypoint, 42);
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([650., 500.])
            .build_ui(|ui| editor.selection_properties(ui, &scene));
        let delete_rect = harness.get_by_label("删除选中对象 / 航点").rect();
        assert!(harness.query_by_label("取消本次输入").is_none());
        harness.get_by_label("航点编号").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_label("航点编号").type_text("73");
        harness.run();
        assert!(harness.query_by_label("取消本次输入").is_none());
        assert_eq!(
            harness.get_by_label("删除选中对象 / 航点").rect(),
            delete_rect
        );
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(harness.query_by_label("取消本次输入").is_none());
        assert_eq!(
            harness.get_by_label("删除选中对象 / 航点").rect(),
            delete_rect
        );
    }
    assert_eq!(editor.selected, Some(id));
    assert_eq!(editor.records[&id].key, "73");
    assert_eq!(editor.tool, Tool::Select);
    assert_eq!(editor.records[&id].cell(), Some([20, 20]));
    assert_eq!(
        editor
            .marker_geometry()
            .iter()
            .find(|marker| marker.id == id)
            .unwrap()
            .label,
        "WP 73"
    );
    assert_eq!(
        editor.waypoint, 99,
        "the placement-tool number must not change"
    );
    assert!(!editor.object_properties_dirty());
    let after = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.history(false, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    assert_eq!(editor.property_draft.waypoint, 42);
    editor.history(true, &scene);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        after
    );
    assert_eq!(editor.property_draft.waypoint, 73);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn waypoint_number_property_rejects_collisions_and_undo_cancels_input() {
    let (mut editor, _, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.waypoint(42, [20, 20]).unwrap();
    doc.waypoint(73, [21, 20]).unwrap();
    editor.commit(&scene, "fixture");
    let id = editor
        .records
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    editor.select(Some(id));
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([650., 500.])
            .build_ui(|ui| editor.selection_properties(ui, &scene));
        harness.get_by_label("航点编号").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.get_by_label("航点编号").type_text("73");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        harness.get_by_label("尚未生效：航点编号 73 已存在");
        assert!(harness.query_by_label("取消本次输入").is_none());
    }
    assert!(editor.object_properties_dirty());
    assert_eq!(editor.property_draft.waypoint, 73);
    assert_eq!(editor.records[&id].key, "42");
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    editor.history(false, &scene);
    assert_eq!(editor.records[&id].key, "42");
    assert_eq!(editor.property_draft.waypoint, 42);
    assert!(editor.property_error.is_empty());
    assert!(!editor.object_properties_dirty());
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    assert_eq!(
        editor.session.document.as_ref().unwrap().undo_name(),
        Some("fixture")
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
