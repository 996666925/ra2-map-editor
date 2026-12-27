use super::*;
use egui_kittest::kittest::NodeT;

#[test]
fn sketch_switches_from_header_and_replaces_the_workspace() {
    let (view, _, root) = flat_authoring_view();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    let mut workspace = crate::workspace::Workspace::default();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui_state(
            move |ui, view| {
                egui::Panel::top("sketch-actions").show(ui, |ui| view.action_bar(ui, ""));
                egui::Panel::bottom("sketch-status").show(ui, |ui| view.status_bar(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| workspace.show(ui, view, None));
            },
            view,
        );
    harness.run();
    let flat = harness.get_by_label("2D 地形").rect();
    let sketch = harness.get_by_label("草图");
    assert!(
        sketch.rect().left() >= flat.right()
            && (sketch.rect().center().y - flat.center().y).abs() < 1.
    );
    sketch.click();
    harness.run();
    // Verify layer order where a road crosses the water draft.
    for (label, from, to) in [
        ("画笔", [23, 38], [42, 44]),
        ("画笔", [42, 44], [58, 36]),
        ("高台", [31, 27], [37, 28]),
        ("铺装路", [42, 21], [42, 55]),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        let editor = &mut harness.state_mut().editor;
        editor.sketch_pointer(Some(from), true, true, false);
        editor.sketch_pointer(Some(to), false, false, true);
    }
    assert_eq!(
        harness.state().editor.sketch.at([42, 44]),
        Some(crate::editing::SketchKind::Paved)
    );
    harness.get_by_label("撤销").click();
    harness.run();
    assert_eq!(
        harness.state().editor.sketch.at([42, 44]),
        Some(crate::editing::SketchKind::Water)
    );
    harness.get_by_label("重做").click();
    harness.run();
    assert!(harness.query_by_label("笔刷半径").is_none());
    assert!(harness.query_by_label("画笔").is_none());
    harness.get_by_label("水域").click();
    harness.run();
    harness.get_by_label("笔刷半径");
    for size in [[1280., 800.], [900., 600.]] {
        harness.state_mut().fit = true;
        harness.set_size(size.into());
        harness.run();
        for label in [
            "画笔",
            "矩形",
            "取样",
            "草图文件",
            "参考底图",
            "复制 Agent 指令",
            "草图未保存",
            "围合",
        ] {
            let rect = harness.get_by_label(label).rect();
            assert!(
                rect.right() <= size[0] + 1. && rect.bottom() <= size[1] + 1.,
                "{label} {rect:?}"
            );
        }
        assert!(
            (harness.get_by_label("复制 Agent 指令").rect().center().y
                - harness.get_by_label("画笔").rect().center().y)
                .abs()
                < 2.
        );
        assert!(harness.get_by_label("方形").rect().bottom() < size[1] - 24.);
        if size[0] > 1050. {
            harness.get_by_label("网格");
            harness.get_by_label("勾选供 Agent 读取");
        }
        #[cfg(feature = "ui-test-video")]
        harness
            .render()
            .unwrap()
            .save(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join(format!("../../target/sketch-{}.png", size[0])),
            )
            .unwrap();
    }
    harness.get_by_label("自定义…").click();
    harness.run();
    harness.get_by_label("新增区域").click();
    harness.run();
    for (field, value) in [
        ("#1 显示名称", "盐湖"),
        ("#1 区域说明", "浅青色水面，边缘有白色盐晶"),
        ("水域 区域说明", "深蓝色湖心，岸边过渡到浅滩"),
        ("水域 显示名称", "深水湖"),
        ("水域 HEX", "#2160C8"),
        ("高台 HEX", "AA62E4"),
    ] {
        let input = harness.get_by_role_and_label(egui::accesskit::Role::TextInput, field);
        assert!(
            input.rect().width() >= 80.,
            "clipped {field}: {:?}",
            input.rect()
        );
        input.click();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, field)
            .type_text(value);
        harness.run();
    }
    assert!(harness.state().editor.sketch.customizing());
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, "#1 类型")
        .click();
    harness.run();
    harness
        .get_all_by_role_and_label(egui::accesskit::Role::Button, "水域")
        .find(|node| !node.accesskit_node().is_disabled())
        .unwrap()
        .click();
    harness.run();
    for (label, mode) in [("高台", "高台 +4"), ("陆地", "固定")] {
        harness
            .get_by_role_and_label(
                egui::accesskit::Role::ComboBox,
                &format!("{label} {}", tr!(common.height)),
            )
            .click();
        harness.run();
        harness.get_by_label(mode).click();
        harness.run();
    }
    harness
        .get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "地形生成要求")
        .click();
    harness.run();
    harness
        .get_by_role_and_label(egui::accesskit::Role::MultilineTextInput, "地形生成要求")
        .type_text("荒漠黄昏，光线来自左上方");
    harness.run();
    #[cfg(feature = "ui-test-video")]
    harness
        .render()
        .unwrap()
        .save(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sketch-colors.png"))
        .unwrap();
    harness.get_by_label("应用设置").click();
    harness.run();
    harness.get_by_label("深水湖");
    assert!(!harness.state().editor.sketch.customizing());
    harness.get_by_label("盐湖");
    harness.get_by_label("高台 +4");
    let editor = &mut harness.state_mut().editor;
    editor.sketch_pointer(Some([36, 48]), true, true, false);
    editor.sketch_pointer(Some([48, 51]), false, false, true);
    harness.run();
    let state = harness.state();
    let snapshot = state
        .editor
        .sketch_snapshot(state.scene.as_ref().unwrap(), None, None)
        .unwrap();
    assert_eq!(snapshot["brief"], "荒漠黄昏，光线来自左上方");
    assert!(
        snapshot["legend"]
            .as_array()
            .unwrap()
            .iter()
            .any(|entry| entry["name"] == "盐湖"
                && entry["surface"] == "water"
                && entry["description"] == "浅青色水面，边缘有白色盐晶")
    );
    #[cfg(feature = "ui-test-video")]
    {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(snapshot["image"]["data"].as_str().unwrap())
            .unwrap();
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
        std::fs::write(target.join("sketch-mask.png"), bytes).unwrap();
        std::fs::write(
            target.join("sketch-legend.json"),
            serde_json::to_vec_pretty(&snapshot["legend"]).unwrap(),
        )
        .unwrap();
    }
    #[cfg(feature = "ui-test-video")]
    harness
        .render()
        .unwrap()
        .save(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sketch-colored.png"))
        .unwrap();
    harness.get_by_label("撤销").click();
    harness.run();
    harness.get_by_label("撤销").click();
    harness.run();
    harness.get_by_label("水域");
    harness.get_by_label("重做").click();
    harness.run();
    harness.get_by_label("深水湖");
    harness.get_by_label("自定义…").click();
    harness.run();
    harness.get_by_label("恢复默认值").click();
    harness.run();
    harness.get_by_label("取消").click();
    harness.run();
    harness.get_by_label("深水湖");
    harness.get_by_label("参考底图").click();
    harness.run();
    harness.get_by_label("导入底图");
    assert!(harness.query_by_label("笔刷半径").is_none());
    harness.get_by_label("区域画笔").click();
    harness.run();
    harness.get_by_label("草图文件").click();
    harness.run();
    harness.get_by_label("保存草图 Ctrl+S");
    harness.get_by_label("草图另存为… Ctrl+Shift+S");
    harness.get_by_label("清空草图").click();
    harness.run();
    assert!(harness.state().editor.sketch.is_empty());
    harness.get_by_label("深水湖");
    harness.get_by_label("撤销").click();
    harness.run();
    assert!(!harness.state().editor.sketch.is_empty());
    harness.get_by_label("框架").click();
    harness.run();
    assert!(harness.query_by_label("草图文件").is_none());
    let view = harness.state();
    assert!(!view.editor.sketch.active && view.editor.framework && !view.editor.flat_view);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_pointer_retains_drafts_across_views_and_never_edits_underlying_terrain() {
    let ctx = egui::Context::default();
    setup(&ctx);
    let (mut view, _, root) = flat_authoring_view();
    view.editor.sketch.active = true;
    assert!(!view.terrain_materials_available());
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    flat_frame(&mut view, &ctx, None, None, None);
    let at = [35, 35];
    flat_frame(&mut view, &ctx, Some(at), Some(true), None);
    assert!(view.editor.gesture_active());
    flat_frame(&mut view, &ctx, Some(at), None, Some(egui::Key::Escape));
    flat_frame(&mut view, &ctx, Some(at), Some(false), None);
    assert!(view.editor.sketch.is_empty());
    flat_frame(&mut view, &ctx, Some(at), Some(true), None);
    flat_frame(&mut view, &ctx, Some([40, 35]), Some(false), None);
    assert!(view.editor.sketch.at(at).is_some() && view.editor.sketch.at([40, 35]).is_some());
    flat_frame(&mut view, &ctx, None, None, Some(egui::Key::F2));
    assert!(
        view.editor.flat_view && !view.editor.sketch.active && view.editor.sketch.at(at).is_some()
    );
    assert_eq!(
        before,
        view.editor.document().unwrap().snapshot().bytes().unwrap()
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_agent_request_and_unsaved_changes_have_dedicated_actions() {
    let (mut view, _, root) =
        flat_authoring_view_with(ra2_map_assets::test_support::Fixture::with_joining());
    view.editor.sketch.active = true;
    let mut workspace = crate::workspace::Workspace::default();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1280., 800.])
        .build_ui_state(
            move |ui, view| {
                view.dialogs(ui.ctx());
                egui::Panel::top("sketch-actions").show(ui, |ui| view.action_bar(ui, ""));
                egui::Panel::bottom("sketch-status").show(ui, |ui| view.status_bar(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| workspace.show(ui, view, None));
            },
            view,
        );
    harness.run();
    harness.get_by_label("水域").click();
    harness.run();
    harness.get_by_label("矩形").click();
    harness.run();
    let editor = &mut harness.state_mut().editor;
    editor.sketch_pointer(Some([30, 30]), true, true, false);
    editor.sketch_pointer(Some([42, 42]), false, false, true);
    harness.run();
    harness.get_by_label("桥梁").click();
    harness.run();
    harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, "架设桥梁");
    let editor = &mut harness.state_mut().editor;
    editor.sketch_pointer(Some([27, 35]), true, true, false);
    editor.sketch_pointer(Some([46, 37]), false, false, true);
    harness.run();
    #[cfg(feature = "ui-test-video")]
    harness
        .render()
        .unwrap()
        .save(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sketch-bridges.png"))
        .unwrap();
    harness.get_by_label("高台").click();
    harness.run();
    harness.get_by_label("复制 Agent 指令").click();
    harness.run();
    harness.get_by_label("画笔");
    harness.get_by_label("网格");
    assert!(harness.query_by_label("应用草图地形").is_none());
    let state = harness.state();
    let mask = state
        .editor
        .sketch_snapshot(state.scene.as_ref().unwrap(), None, None)
        .unwrap();
    assert_eq!(mask["legend"][0]["cells"], 169);
    assert_eq!(mask["bridges"][0]["end"], serde_json::json!([46, 35]));
    assert!(mask["image"]["data"].as_str().unwrap().len() > 50);
    harness.get_by_label("框架").click();
    harness.run();
    assert!(!harness.state().editor.dirty());
    harness.state_mut().open(root.clone(), "other.map".into());
    harness.run();
    assert!(matches!(harness.state().pending, Some(Leave::Open(..))));
    harness.get_by_label("草图未保存");
    harness.get_by_label("取消").click();
    harness.run();
    assert!(harness.state().pending.is_none());
    assert!(harness.state().editor.sketch.dirty());
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sketch_slope_preview_shows_boundary_without_writing_terrain() {
    let (mut view, scene, root) = flat_authoring_view();
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    view.editor.sketch.active = true;
    view.editor.sketch.heights = true;
    view.zoom = 1.25;
    let mut cells = Vec::new();
    for x in 29..42 {
        for y in 30..40 {
            if (x - 35_i32).pow(2) + (y - 35_i32).pow(2) > 34 {
                continue;
            }
            cells.push(serde_json::json!([
                [x, y],
                if x < 35 { "Land" } else { "Plateau" }
            ]));
        }
    }
    let draft = serde_json::json!({"version":2,"size":[40,40],"cells":cells,"roads":[],"palette":{
        "land":{"name":"草甸","elevation":{"mode":"fixed","value":5}},
        "plateau":{"name":"山地","elevation":{"mode":"relative","value":2}}}});
    view.editor
        .load_sketch_bytes(&serde_json::to_vec(&draft).unwrap())
        .unwrap();
    let ground = view
        .editor
        .sketch_ground(&scene, &view.editor.sketch_revision(&scene).unwrap())
        .unwrap();
    let plan = ground
        .solve(view.editor.document().unwrap(), &scene)
        .unwrap();
    let summary = tr!(
        terrain.sketch_slope_summary,
        cliffs = plan.values().filter(|v| v.cliff).count(),
        slopes = plan.values().filter(|v| v.slope != 0).count(),
        outside = plan.len() - ground.regions.len()
    );
    let mut workspace = crate::workspace::Workspace::default();
    let mut harness = egui_kittest::Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_size([1360., 920.])
        .build_ui_state(
            move |ui, view| {
                egui::Panel::top("sketch-actions").show(ui, |ui| view.action_bar(ui, ""));
                egui::Panel::bottom("sketch-status").show(ui, |ui| view.status_bar(ui));
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ui, |ui| workspace.show(ui, view, None));
            },
            view,
        );
    harness.run();
    harness.get_by_label("预览悬崖与接坡").click();
    for _ in 0..80 {
        harness.step();
        if harness.query_by_label(&summary).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.get_by_label(&summary);
    harness.run();
    #[cfg(feature = "ui-test-video")]
    harness
        .render()
        .unwrap()
        .save(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sketch-slopes.png"))
        .unwrap();
    harness.state_mut().zoom = 1.;
    let cells: Vec<_> = ra2_map_scene::cliff_tools::rectangle([30, 31], [39, 38])
        .into_iter()
        .map(|at| serde_json::json!([at, "Plateau"]))
        .collect();
    let draft = serde_json::json!({"version":2,"size":[40,40],"roads":[],"cells":cells,
            "palette":{"plateau":{"name":"山地","elevation":{"mode":"relative","value":4}}}});
    let editor = &mut harness.state_mut().editor;
    editor
        .load_sketch_bytes(&serde_json::to_vec(&draft).unwrap())
        .unwrap();
    let ground = editor
        .sketch_ground(&scene, &editor.sketch_revision(&scene).unwrap())
        .unwrap();
    let plan = ground.solve(editor.document().unwrap(), &scene).unwrap();
    let cliffs = plan.values().filter(|g| g.cliff).count();
    assert!(cliffs > 0);
    let summary = tr!(
        terrain.sketch_slope_summary,
        cliffs = cliffs,
        slopes = 0,
        outside = plan.len() - ground.regions.len()
    );
    harness.run();
    harness.get_by_label("预览悬崖与接坡").click();
    for _ in 0..100 {
        harness.step();
        if harness.query_by_label(&summary).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    harness.get_by_label(&summary);
    harness.run();
    #[cfg(feature = "ui-test-video")]
    harness
        .render()
        .unwrap()
        .save(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sketch-cliffs.png"))
        .unwrap();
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
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}
