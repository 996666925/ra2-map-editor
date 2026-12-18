use super::*;
use crate::document::{Target, Value};
use crate::test_support::{editor, terrain_scene};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::RawInput {
    egui::RawInput {
        events: vec![
            egui::Event::ModifiersChanged(modifiers),
            egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
        ],
        ..Default::default()
    }
}

#[test]
fn undo_during_a_stroke_cancels_only_that_stroke_and_keeps_previous_history() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let original = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.session
        .document
        .as_mut()
        .unwrap()
        .set(Target::Overlay([20, 20]), Some(Value::Overlay(1, 2)))
        .unwrap();
    e.commit(&scene, "previous operation");
    let previous = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.tool = Tool::Erase;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert_eq!(
        e.session.document.as_ref().unwrap().overlay([20, 20]).0,
        NO_OVERLAY_ID
    );
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        previous
    );
    assert_eq!(
        e.session.document.as_ref().unwrap().undo_name(),
        Some("previous operation")
    );
    e.pointer(&scene, None, false, false, true, None);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        previous
    );
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        original
    );
    e.history(true, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        previous
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn shortcuts_switch_tools_but_text_entry_and_open_menus_do_not_edit_the_map() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::R, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(e.tool, Tool::Region);
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::B, egui::Modifiers::ALT), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(e.tool, Tool::Region);
    let mut text = String::new();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(&mut text).request_focus();
    });
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::B, egui::Modifiers::NONE), |ui| {
        ui.text_edit_singleline(&mut text);
        e.shortcuts(ui.ctx(), &scene);
    });
    assert_eq!(e.tool, Tool::Region);
    ctx.memory_mut(|m| m.stop_text_input());
    egui::Popup::open_id(&ctx, egui::Id::unique("test-menu"));
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::E, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(e.tool, Tool::Region);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn tunnel_shortcut_enters_route_tool_and_escape_discards_the_draft() {
    let (mut editor, ctx, root) = editor();
    let scene = terrain_scene();
    editor.attach(&scene);
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::T, egui::Modifiers::NONE), |ui| {
        editor.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(editor.tool, Tool::Tunnel);
    assert_eq!(editor.ui_state.tab, 2);
    assert!(editor.gesture.tunnel_edit.has_draft());
    editor.cancel_operation(&scene);
    assert_eq!(editor.tool, Tool::Select);
    assert!(!editor.gesture.tunnel_edit.has_draft());
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn escape_exits_repeat_placement_and_bracket_keys_clamp_the_brush() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.tool = Tool::Clone;
    let _ =
        crate::test_support::run_ui(&ctx, key(egui::Key::Escape, egui::Modifiers::NONE), |ui| {
            e.shortcuts(ui.ctx(), &scene)
        });
    assert_eq!(e.tool, Tool::Select);
    e.tool = Tool::Ore;
    assert_eq!(e.radius, 1, "keep the default terrain brush size");
    e.radius = 49;
    let _ = crate::test_support::run_ui(
        &ctx,
        key(egui::Key::CloseBracket, egui::Modifiers::NONE),
        |ui| e.shortcuts(ui.ctx(), &scene),
    );
    assert_eq!(e.radius, 50);
    let _ = crate::test_support::run_ui(
        &ctx,
        key(egui::Key::CloseBracket, egui::Modifiers::NONE),
        |ui| e.shortcuts(ui.ctx(), &scene),
    );
    assert_eq!(e.radius, 50);
    e.radius = 5;
    let _ = crate::test_support::run_ui(
        &ctx,
        key(egui::Key::OpenBracket, egui::Modifiers::NONE),
        |ui| e.shortcuts(ui.ctx(), &scene),
    );
    assert_eq!(e.radius, 4);
    e.radius = 1;
    let _ = crate::test_support::run_ui(
        &ctx,
        key(egui::Key::OpenBracket, egui::Modifiers::NONE),
        |ui| e.shortcuts(ui.ctx(), &scene),
    );
    assert_eq!(e.radius, 1);
    e.activate_tool(Tool::Erase);
    assert_eq!(*e.brush_size_mut(), 5);
    let _ = crate::test_support::run_ui(
        &ctx,
        key(egui::Key::OpenBracket, egui::Modifiers::NONE),
        |ui| e.shortcuts(ui.ctx(), &scene),
    );
    assert_eq!(*e.brush_size_mut(), 4);
    e.activate_tool(Tool::Ore);
    assert_eq!(*e.brush_size_mut(), 1);
    e.activate_tool(Tool::Erase);
    assert_eq!(*e.brush_size_mut(), 4);
    e.erase_brush_size = 49;
    for _ in 0..2 {
        let _ = crate::test_support::run_ui(
            &ctx,
            key(egui::Key::CloseBracket, egui::Modifiers::NONE),
            |ui| e.shortcuts(ui.ctx(), &scene),
        );
        assert_eq!(e.erase_brush_size, 50);
    }
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn unavailable_tools_explain_the_prerequisite_and_keep_the_current_tool() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.tool = Tool::Select;
    for tool in [Tool::Move, Tool::Clone, Tool::Paste, Tool::RegionMove] {
        e.activate_tool(tool);
        assert_eq!(e.tool, Tool::Select);
        assert!(e.status.starts_with("请先"));
    }
    e.activate_tool(Tool::Region);
    assert_eq!(e.tool, Tool::Region);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn vertex_shortcut_is_available_for_smooth_height_tools_and_pauses_during_a_stroke() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Flatten);
    crate::test_support::run_ui(&ctx, key(egui::Key::A, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert!(e.height_vertices);
    e.smooth_heights = false;
    crate::test_support::run_ui(&ctx, key(egui::Key::A, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert!(e.height_vertices);
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    crate::test_support::run_ui(&ctx, key(egui::Key::A, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert!(e.height_vertices);
    e.cancel_active(&scene);
    e.smooth_heights = true;
    crate::test_support::run_ui(&ctx, key(egui::Key::A, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert!(!e.height_vertices);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn page_keys_adjust_template_and_subtile_base_without_writing_the_map() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Template);
    e.gesture.terrain_hover = Some([20, 20]);
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for (code, expected) in [
        (egui::Key::PageUp, 1),
        (egui::Key::PageUp, 2),
        (egui::Key::PageDown, 1),
    ] {
        crate::test_support::run_ui(&ctx, key(code, egui::Modifiers::NONE), |ui| {
            e.shortcuts(ui.ctx(), &scene)
        });
        assert_eq!(e.template_level, Some(expected));
    }
    e.activate_terrain_mode(TerrainMode::Subtile);
    crate::test_support::run_ui(&ctx, key(egui::Key::PageUp, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(e.template_level, Some(2));
    e.auto_lat = false;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    e.template_level = Some(9);
    e.pointer(&scene, None, false, false, true, None);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .terrain([20, 20])
            .unwrap()
            .level,
        2
    );
    e.history(false, &scene);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn fa2_function_keys_select_height_tools_without_consuming_playtest_f5_outside_terrain() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    e.activate_tool(Tool::Select);
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::F5, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(e.tool, Tool::Select);
    for (key_code, mode) in [
        (egui::Key::F7, TerrainMode::Flatten),
        (egui::Key::F6, TerrainMode::Lower),
        (egui::Key::F5, TerrainMode::Raise),
    ] {
        let _ = crate::test_support::run_ui(&ctx, key(key_code, egui::Modifiers::NONE), |ui| {
            e.shortcuts(ui.ctx(), &scene)
        });
        assert_eq!(e.tool, Tool::Terrain);
        assert_eq!(e.terrain_mode, mode);
    }
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn terrain_shortcuts_reveal_the_workspace_and_preserve_text_entry_and_copy() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    let before = e
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for &(key_code, mode, _) in &TERRAIN_KEYS {
        e.show_library(1, "Structures", "");
        let _ = crate::test_support::run_ui(&ctx, key(key_code, egui::Modifiers::NONE), |ui| {
            e.shortcuts(ui.ctx(), &scene);
        });
        assert_eq!(e.tool, Tool::Terrain);
        assert_eq!(e.terrain_mode, mode);
        assert_eq!(e.ui_state.tab, 0);
    }
    let mut text = String::new();
    let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
        ui.text_edit_singleline(&mut text).request_focus();
    });
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::G, egui::Modifiers::NONE), |ui| {
        ui.text_edit_singleline(&mut text);
        e.shortcuts(ui.ctx(), &scene);
    });
    assert_eq!(e.terrain_mode, TerrainMode::Plateau);
    ctx.memory_mut(|m| m.stop_text_input());
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::C, egui::Modifiers::COMMAND), |ui| {
        e.shortcuts(ui.ctx(), &scene);
    });
    assert_eq!(e.terrain_mode, TerrainMode::Plateau);
    assert_eq!(
        e.session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn object_library_defaults_to_all_and_selects_vehicle_placement_from_the_mixed_list() {
    use egui_kittest::kittest::Queryable as _;

    let (mut editor, _, root) = editor();
    let mut scene = terrain_scene();
    let catalog = std::sync::Arc::make_mut(&mut scene.catalog);
    catalog.object_types.extend([
        ("Structures".into(), vec!["TEST-BUILDING".into()]),
        ("Units".into(), vec!["TEST-TRUCK".into()]),
        ("Animations".into(), vec!["TEST-ANIMATION".into()]),
    ]);

    {
        let mut harness = crate::test_support::harness()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([360., 650.])
            .build_ui(|ui| {
                editor.toolbox(ui, Some(&scene));
            });
        harness.get_by_label("对象").click();
        harness.run();
        harness.get_by_value("全部");
        harness.get_by_label("2 / 2 个对象");
        harness.get_by_label("TEST-BUILDING");
        harness.get_by_label("TEST-TRUCK").click();
        harness.run();
        harness.get_by_value("全部").click();
        harness.run();
        harness.get_by_label("建筑").click();
        harness.run();
        harness.get_by_value("建筑").click();
        harness.get_by_label("1 / 1 个对象");
        harness.run();
        harness.get_by_label("全部").click();
        harness.run();
        harness.get_by_value("全部");
        harness.get_by_label("2 / 2 个对象");
    }

    assert_eq!(editor.section, "Units");
    assert_eq!(editor.type_id, "TEST-TRUCK");
    assert_eq!(editor.tool, Tool::Place);
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn choosing_fill_material_keeps_fill_active_and_cannot_change_an_active_stroke() {
    let (mut e, _, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.show_library(0, "", "悬崖");
    e.ui_state.terrain_category = Some(ra2_map_assets::terrain_library::TerrainCategory::Cliff);
    e.activate_terrain_mode(TerrainMode::Fill);
    assert!(e.ui_state.terrain_category.is_none());
    e.select_terrain_material(0, false);
    assert_eq!(e.tool, Tool::Terrain);
    assert_eq!(e.terrain_mode, TerrainMode::Fill);

    e.activate_tool(Tool::Select);
    e.select_terrain_material(0, false);
    assert_eq!(e.terrain_mode, TerrainMode::Template);

    e.activate_terrain_mode(TerrainMode::Raise);
    e.smooth_heights = false;
    e.pointer(&scene, Some([20, 20]), true, true, false, None);
    assert!(e.gesture_active());
    e.activate_terrain_mode(TerrainMode::CliffOutline);
    e.select_terrain_material(1, false);
    assert_eq!(e.tool, Tool::Terrain);
    assert_eq!(e.terrain_mode, TerrainMode::Raise);
    assert_eq!(e.brush, 0);
    e.pointer(&scene, None, false, false, true, None);
    assert!(e.session.document.as_ref().unwrap().undo_name().is_some());
    e.activate_terrain_mode(TerrainMode::CliffOutline);
    assert_eq!(e.tool, Tool::Terrain);
    assert_eq!(e.terrain_mode, TerrainMode::CliffOutline);
    e.activate_tool(Tool::Pick);
    e.pointer(&scene, Some([20, 20]), true, false, true, None);
    assert_eq!(e.tool, Tool::Terrain);
    assert_eq!(e.terrain_mode, TerrainMode::Subtile);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn b_shortcut_exits_fill_and_enters_the_subtile_brush() {
    let (mut e, ctx, root) = editor();
    let scene = terrain_scene();
    e.attach(&scene);
    e.activate_terrain_mode(TerrainMode::Fill);
    let _ = crate::test_support::run_ui(&ctx, key(egui::Key::B, egui::Modifiers::NONE), |ui| {
        e.shortcuts(ui.ctx(), &scene)
    });
    assert_eq!(e.tool, Tool::Terrain);
    assert_eq!(e.terrain_mode, TerrainMode::Subtile);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}
