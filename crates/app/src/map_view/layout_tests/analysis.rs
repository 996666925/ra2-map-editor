use super::super::analysis::Layer;
use super::*;
use egui::{Key, PointerButton};
use egui_kittest::Harness;
use ra2_map_scene::navigation::{Endpoint, Outcome};

const A: [u16; 2] = [35, 35];
const B: [u16; 2] = [39, 35];

fn ground(cell: [u16; 2]) -> Endpoint {
    Endpoint { cell, deck: false }
}

fn key(view: &mut MapView, ctx: &egui::Context, key: Key) {
    flat_frame(view, ctx, None, None, Some(key));
}

fn pick(view: &mut MapView, ctx: &egui::Context, cell: [u16; 2]) {
    let level = if view.editor.flat_view { 0 } else { 4 };
    for pressed in [true, false] {
        canvas_frame_button(
            view,
            ctx,
            Some((cell, level)),
            Some((PointerButton::Primary, pressed)),
            None,
        );
        assert!(!view.editor.gesture_active());
    }
}

#[test]
fn passability_layer_allows_normal_editing_and_undo() {
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    setup(&ctx);
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
    key(&mut view, &ctx, Key::F8);
    flat_frame(&mut view, &ctx, Some([30, 30]), Some(true), None);
    assert!(view.editor.gesture_active());
    flat_frame(&mut view, &ctx, Some([40, 40]), Some(false), None);
    assert!(!view.editor.gesture_active());
    assert!(view.editor.dirty());
    assert_eq!(view.workbench.analysis.layer, Layer::Blocked);
    assert!(view.workbench.analysis.start.is_none());
    view.editor.history(false, &scene);
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

fn toolbox(width: f32) -> (Harness<'static, MapView>, PathBuf) {
    toolbox_at_scale(width, 1.)
}

fn toolbox_at_scale(width: f32, scale: f32) -> (Harness<'static, MapView>, PathBuf) {
    let (view, _, root) = flat_authoring_view();
    let mut harness = Harness::<MapView>::builder()
        .with_context_setup(setup)
        .with_accessibility_check(false)
        .with_max_steps(24)
        .with_size([980., 600.])
        .with_pixels_per_point(scale)
        .build_ui_state(
            move |ui, view| {
                let panel = egui::Panel::left("analysis-tools")
                    .exact_size(width)
                    .show(ui, |ui| view.toolbox(ui));
                ui.data_mut(|d| {
                    d.insert_temp(egui::Id::unique("analysis-bounds"), panel.response.rect)
                });
                egui::CentralPanel::default().show(ui, |ui| view.canvas_inner(ui, None));
            },
            view,
        );
    harness.run();
    (harness, root)
}

fn toolbox_rect(harness: &Harness<'_, MapView>) -> egui::Rect {
    harness
        .ctx
        .data(|d| d.get_temp(egui::Id::unique("analysis-bounds")))
        .unwrap()
}

fn click(harness: &mut Harness<'_, MapView>, label: &str) {
    harness.get_by_label(label).click();
    harness.run();
}

fn check_toolbox(harness: &Harness<'_, MapView>, width: f32, labels: &[&str]) {
    let panel = toolbox_rect(harness);
    assert!((panel.width() - width).abs() <= 1., "{panel:?}");
    for &label in labels {
        let rect = harness.get_by_label(label).rect();
        assert!(
            rect.is_positive() && panel.expand(1.).contains_rect(rect),
            "{label} outside {width}-point toolbox: {rect:?}"
        );
    }
}

fn open_passability(harness: &mut Harness<'_, MapView>) {
    harness.key_press(Key::F8);
    harness.run();
    // This canvas has no on-disk resource directory. Build the grid synchronously
    // so the unit picker and path readout can be exercised without timing races.
    let fixture = tank_fixture();
    let grid = ra2_map_scene::navigation::build(
        &mut fixture.install(),
        "measure.map",
        "fixture".into(),
        harness
            .state()
            .editor
            .document()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        &Default::default(),
        &|| false,
    )
    .unwrap();
    assert_eq!(grid.unit_id.as_deref(), Some("TANK"));
    harness.state_mut().workbench.analysis.grid = Some(Arc::new(grid));
    harness.run();
    let analysis = &harness.state().workbench.analysis;
    assert!(analysis.open && !analysis.picking);
    assert_eq!(analysis.layer, Layer::Blocked);
}

#[cfg(feature = "ui-test-video")]
fn audit(harness: &mut Harness<'_, MapView>, state: &str) {
    if harness
        .ctx
        .pointer_latest_pos()
        .is_some_and(|p| toolbox_rect(harness).contains(p))
    {
        harness.event(egui::Event::PointerGone);
        harness.run();
    }
    let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/analysis-ui-audit");
    std::fs::create_dir_all(&output).unwrap();
    let frame = harness.render().unwrap();
    frame.save(output.join(format!("{state}.png"))).unwrap();
    let mut rect = toolbox_rect(harness);
    // Stop at the last analysis control, above the editing tools in the same dock.
    let bottom = [
        tr!(analysis.details),
        tr!(analysis.begin),
        tr!(analysis.resume),
        tr!(analysis.keep),
        tr!(analysis.adjust),
        tr!(analysis.full_map),
        tr!(analysis.static_hint),
    ]
    .into_iter()
    .filter_map(|label| harness.query_by_label(label))
    .map(|node| node.rect().bottom())
    .fold(rect.top(), f32::max);
    rect.set_bottom((bottom + 7.).min(rect.bottom()));
    let pixels = |v: f32| (v * harness.ctx.pixels_per_point()).round() as u32;
    image::imageops::crop_imm(
        &frame,
        pixels(rect.left()),
        pixels(rect.top()),
        pixels(rect.width()),
        pixels(rect.height()),
    )
    .to_image()
    .save(output.join(format!("{state}-panel.png")))
    .unwrap();
}

fn at_cell(harness: &Harness<'_, MapView>, cell: [u16; 2]) -> egui::Pos2 {
    let view = harness.state();
    let rect = view.workbench.canvas_rect.unwrap();
    rect.center() + (crate::flat_view::position(cell) - view.center) * view.zoom
}

fn click_cell(harness: &mut Harness<'_, MapView>, cell: [u16; 2]) {
    let pos = at_cell(harness, cell);
    harness.hover_at(pos);
    harness.drag_at(pos);
    harness.drop_at(pos);
    harness.run();
}

#[test]
fn toolbar_opens_analysis_in_a_compact_toolbox_and_close_restores_editing() {
    let (mut harness, root) = toolbox(240.);
    click(&mut harness, "测路径");
    check_toolbox(
        &harness,
        240.,
        &["关闭分析", "从地图取样", "从 A 可达", "继续编辑地图"],
    );
    for label in ["交换 A/B", "清除测量"] {
        assert!(harness.query_by_label(label).is_none(), "{label}");
    }
    click(&mut harness, "关闭分析");
    let view = harness.state();
    assert!(!view.workbench.analysis.open);
    assert!(!view.workbench.analysis.picking);
    assert!(!view.editor.dirty());
    drop(harness);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn ending_flat_measurement_from_the_toolbar_restores_the_isometric_tool() {
    use crate::editing::Tool;
    let (mut h, root) = toolbox(240.);
    h.state_mut().editor.activate_tool(Tool::Place);
    h.run();
    assert!(!h.state().editor.flat_view);
    click(&mut h, "测路径");
    h.key_press(Key::F2);
    h.run();
    assert!(h.state().editor.flat_view && h.state().workbench.analysis.picking);
    click(&mut h, "测路径");
    assert_eq!(h.state().editor.tool, Tool::Place);
    assert!(!h.state().editor.flat_view && !h.state().workbench.analysis.picking);
    assert!(!h.state().editor.dirty());
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn passability_offers_one_measure_action_and_layers_switch_during_measurement() {
    let (mut h, root) = toolbox(224.);
    open_passability(&mut h);
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "01-f8");
    check_toolbox(
        &h,
        224.,
        &["移动方式", "单位类型", "从地图取样", "开始测路径"],
    );
    for label in [
        "从 A 可达",
        "局部阻挡",
        "仅路径",
        "起点 A",
        "终点 B",
        "交换 A/B",
        "清除测量",
        "继续编辑地图",
    ] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    click(&mut h, "开始测路径");
    assert_eq!(h.state().workbench.analysis.layer, Layer::Reachable);
    click(&mut h, "局部阻挡");
    assert_eq!(h.state().workbench.analysis.layer, Layer::Blocked);
    click(&mut h, "从 A 可达");
    let a = &h.state().workbench.analysis;
    assert!(a.picking);
    assert_eq!(a.layer, Layer::Reachable);
    assert!(a.start.is_none() && a.goal.is_none());
    click_cell(&mut h, A);
    assert_eq!(h.state().workbench.analysis.start, Some(ground(A)));
    h.get_by_label("清除测量");
    assert!(h.query_by_label("交换 A/B").is_none());
    click(&mut h, "继续编辑地图");
    let a = &h.state().workbench.analysis;
    assert!(a.open && !a.picking);
    assert_eq!(a.layer, Layer::Blocked);
    assert!(a.start.is_none() && a.goal.is_none());
    assert!(!h.state().editor.dirty());
    h.key_press(Key::F9);
    h.run();
    assert!(h.state().workbench.analysis.picking);
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "02-f9");
    click(&mut h, "显示与范围");
    check_toolbox(&h, 224., &["拾取层", "图层不透明度", "包含可玩区外的地形"]);
    click(&mut h, "包含可玩区外的地形");
    assert!(h.state().workbench.analysis.grid.is_none());
    h.get_by_label(tr!(analysis.full_hint));
    assert!(!h.state().editor.dirty());
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn analysis_sidebar_at_175_percent_keeps_display_settings_collapsed_until_requested() {
    use ra2_map_scene::navigation::{Grid, Profile, Unit};
    use vera20k_core::rules::ini_parser::IniFile;

    let (mut h, root) = toolbox_at_scale(320., 1.75);
    let scene = h.state_mut().scene.as_mut().unwrap();
    Arc::make_mut(&mut scene.catalog).rules = IniFile::from_str("[MTNK]\nName=灰熊坦克\n");
    assert_eq!(scene.catalog.object_label("MTNK"), "灰熊坦克 · MTNK");
    h.key_press(Key::F8);
    h.run();
    let mut grid = Grid::new(81, 81);
    grid.units.push(Unit {
        id: "MTNK".into(),
        profile: Profile::Track,
    });
    grid.unit_id = Some("MTNK".into());
    h.state_mut().workbench.analysis.grid = Some(Arc::new(grid));
    h.run();
    assert_eq!(h.ctx.pixels_per_point(), 1.75);
    check_toolbox(
        &h,
        320.,
        &[
            "移动方式",
            "单位类型",
            "从地图取样",
            "开始测路径",
            "显示与范围",
        ],
    );
    let field_left = h.get_by_label("移动方式").rect().left();
    assert!((h.get_by_label("单位类型").rect().left() - field_left).abs() < 1.);
    assert!(h.get_by_label("单位类型").rect().right() < h.get_by_label("从地图取样").rect().left());
    for label in ["拾取层", "图层不透明度", "包含可玩区外的地形"] {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "175-f8");

    click(&mut h, "显示与范围");
    h.event(egui::Event::PointerGone);
    h.run();
    check_toolbox(&h, 320., &["拾取层", "包含可玩区外的地形"]);
    let slider = h
        .get_by_role_and_label(egui::accesskit::Role::Slider, "图层不透明度")
        .rect();
    assert!((slider.left() - field_left).abs() < 1.);
    assert!((h.get_by_label("自动").rect().left() - field_left).abs() < 3.);
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "175-expanded");

    click(&mut h, "桥面");
    click(&mut h, "显示与范围");
    h.event(egui::Event::PointerGone);
    h.run();
    assert!(h.query_by_label("拾取层").is_none());
    h.get_by_role_and_label(egui::accesskit::Role::Label, "桥面");
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "175-deck");
    h.key_press(Key::F9);
    h.run();
    assert!(h.state().workbench.analysis.picking);
    check_toolbox(
        &h,
        320.,
        &["从 A 可达", "拾取层", "继续编辑地图", "显示与范围"],
    );
    click(&mut h, "自动");
    for label in ["图层不透明度", "包含可玩区外的地形", "交换 A/B", "清除测量"]
    {
        assert!(h.query_by_label(label).is_none(), "{label}");
    }
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "175-f9");
    assert!(!h.state().editor.dirty());
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn measure_from_toolbox_then_paint_and_adjust_the_pinned_path() {
    let (mut h, root) = toolbox(224.);
    open_passability(&mut h);
    click(&mut h, "开始测路径");
    assert!(h.state().workbench.analysis.picking);
    click_cell(&mut h, A);
    assert_eq!(h.state().workbench.analysis.start, Some(ground(A)));
    assert_eq!(h.state().workbench.analysis.goal, None);
    let a = &mut h.state_mut().workbench.analysis;
    let grid = a.grid.as_ref().unwrap();
    a.search = Some(Arc::new(
        ra2_map_scene::navigation::Search::compute(grid, ground(A), &|| false).unwrap(),
    ));
    h.hover_at(at_cell(&h, B));
    h.run();
    h.get_by_label("点选终点 B");
    assert!(h.state().workbench.analysis.goal.is_none());
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "02-preview");
    click_cell(&mut h, B);
    assert!(!h.state().editor.dirty());
    let route = h.state().workbench.analysis.route.clone().unwrap();
    assert_eq!(route.length, Some(4000));
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "03-endpoints");
    check_toolbox(&h, 224., &["交换 A/B", "保留测量并返回编辑"]);
    click(&mut h, "保留测量并返回编辑");
    #[cfg(feature = "ui-test-video")]
    audit(&mut h, "04-pinned");
    let a = &h.state().workbench.analysis;
    assert!(!a.picking);
    assert_eq!(a.route.as_ref(), Some(&route));
    assert_eq!((a.start, a.goal), (Some(ground(A)), Some(ground(B))));

    let from = at_cell(&h, [30, 30]);
    let to = at_cell(&h, [40, 40]);
    h.hover_at(from);
    h.drag_at(from);
    h.step();
    assert!(h.state().editor.gesture_active());
    h.hover_at(to);
    h.drop_at(to);
    h.run();
    assert!(h.state().editor.dirty());
    click(&mut h, "调整路径");
    let a = &h.state().workbench.analysis;
    assert!(a.picking);
    assert_eq!((a.start, a.goal), (Some(ground(A)), Some(ground(B))));
    click(&mut h, "交换 A/B");
    let a = &h.state().workbench.analysis;
    assert_eq!((a.start, a.goal), (Some(ground(B)), Some(ground(A))));
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn cancelling_unit_sampling_from_the_layer_returns_to_editing_without_picking_a_point() {
    let (mut h, root) = toolbox(224.);
    open_passability(&mut h);
    for escape in [false, true] {
        click(&mut h, "从地图取样");
        assert!(h.state().workbench.analysis.picking);
        click_cell(&mut h, A);
        assert!(h.state().workbench.analysis.picking);
        h.get_by_label("请选择支持的步兵、车辆或舰船。");
        if escape {
            h.key_press(Key::Escape);
            h.run();
        } else {
            click(&mut h, "取消取样");
        }
        let a = &h.state().workbench.analysis;
        assert!(a.open && !a.picking);
        assert_eq!(a.layer, Layer::Blocked);
        assert!(a.start.is_none() && a.goal.is_none());
        assert!(!h.state().editor.dirty());
    }
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn filtering_units_crosses_profiles_and_accepts_the_first_result_with_enter() {
    use ra2_map_scene::navigation::{Grid, Profile, Unit};
    let (mut h, root) = toolbox(224.);
    h.key_press(Key::F8);
    h.run();
    let mut grid = Grid::new(1, 1);
    grid.units.push(Unit {
        id: "DEST".into(),
        profile: Profile::Naval,
    });
    h.state_mut().workbench.analysis.grid = Some(Arc::new(grid));
    h.run();
    click(&mut h, "单位类型");
    h.event(egui::Event::Text("dest".into()));
    h.run();
    h.get_by_label("DEST · 水面舰船");
    h.key_press(Key::Enter);
    h.run();
    let a = &h.state().workbench.analysis;
    assert!(a.summary().starts_with("水面舰船"));
    assert!(a.grid.is_none());
    assert!(!a.picking && !h.state().editor.dirty());
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn typed_coordinates_continue_to_b_and_adjusting_keeps_the_display_mode() {
    let (mut h, root) = toolbox(224.);
    open_passability(&mut h);
    click(&mut h, "开始测路径");
    click(&mut h, "起点 A");
    h.event(egui::Event::Text("35，35".into()));
    h.run();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(h.state().workbench.analysis.start, Some(ground(A)));
    assert!(h.state().workbench.analysis.picking);
    click_cell(&mut h, B);
    assert_eq!(h.state().workbench.analysis.goal, Some(ground(B)));
    for layer in [Layer::Off, Layer::Reachable] {
        h.key_press(Key::F8);
        h.run();
        assert_eq!(h.state().workbench.analysis.layer, layer);
    }
    click(&mut h, "仅路径");
    click(&mut h, "保留测量并返回编辑");
    click(&mut h, "调整路径");
    let a = &h.state().workbench.analysis;
    assert_eq!(a.layer, Layer::Off);
    assert_eq!((a.start, a.goal), (Some(ground(A)), Some(ground(B))));
    assert!(!h.state().editor.dirty());
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn screen_handle_click_is_inert_and_dragging_it_moves_only_the_selected_point() {
    let (mut h, root) = toolbox(224.);
    open_passability(&mut h);
    click(&mut h, "开始测路径");
    click_cell(&mut h, A);
    click_cell(&mut h, B);
    h.state_mut().zoom = 0.5;
    h.run();
    let label = at_cell(&h, A) - egui::vec2(0., 22.);
    h.hover_at(label);
    h.run();
    assert_eq!(h.state().workbench.analysis.hover, Some(ground(A)));
    h.drag_at(label);
    h.drop_at(label);
    h.run();
    click_cell(&mut h, A);
    assert_eq!(h.state().workbench.analysis.goal, Some(ground(B)));
    let target = [35, 39];
    let dest = at_cell(&h, target);
    h.hover_at(label);
    h.drag_at(label);
    h.step();
    h.hover_at(dest);
    h.step();
    assert_eq!(h.state().workbench.analysis.start, Some(ground(A)));
    h.drop_at(dest);
    h.run();
    let a = &h.state().workbench.analysis;
    assert_eq!((a.start, a.goal), (Some(ground(target)), Some(ground(B))));
    assert!(!h.state().editor.dirty());
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn measuring_across_projections_preserves_selection_tool_and_document() {
    let (mut view, _, root) = flat_authoring_view_with(authoring_fixture_with_pickable_ground());
    let ctx = egui::Context::default();
    setup(&ctx);
    view.selected = Some(7);
    let tool = view.editor.tool;
    let before = view.editor.document().unwrap();
    let bytes = before.snapshot().bytes().unwrap();
    let revision = before.edit_revision();
    let undo = before.undo_name().map(str::to_owned);
    let dirty = view.editor.dirty();
    flat_frame(&mut view, &ctx, None, None, None);
    key(&mut view, &ctx, Key::F8);
    assert!(matches!(view.workbench.analysis.layer, Layer::Blocked));
    assert!(!view.workbench.analysis.picking);
    key(&mut view, &ctx, Key::F8);
    assert!(matches!(view.workbench.analysis.layer, Layer::Off));

    key(&mut view, &ctx, Key::F9);
    assert!(view.workbench.analysis.picking);
    pick(&mut view, &ctx, A);
    assert_eq!(view.workbench.analysis.start, Some(ground(A)));
    assert!(matches!(view.workbench.analysis.layer, Layer::Reachable));
    flat_frame(&mut view, &ctx, Some(B), None, None);
    assert_eq!(view.workbench.analysis.goal, None);
    key(&mut view, &ctx, Key::F2);
    assert!(!view.editor.flat_view);
    pick(&mut view, &ctx, B);
    key(&mut view, &ctx, Key::F9);
    assert!(!view.workbench.analysis.picking);
    assert_eq!(view.workbench.analysis.start, Some(ground(A)));
    assert_eq!(view.workbench.analysis.goal, Some(ground(B)));

    let after = view.editor.document().unwrap();
    assert_eq!(after.edit_revision(), revision);
    assert_eq!(after.snapshot().bytes().unwrap(), bytes);
    assert_eq!(after.undo_name(), undo.as_deref());
    assert_eq!(view.editor.dirty(), dirty);
    assert_eq!(view.selected, Some(7));
    assert_eq!(view.editor.tool, tool);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn right_drag_pans_but_right_click_and_escape_back_out_one_endpoint_at_a_time() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    setup(&ctx);
    key(&mut view, &ctx, Key::F9);
    pick(&mut view, &ctx, A);
    pick(&mut view, &ctx, B);
    let center = view.center;
    let pos = view.workbench.canvas_rect.unwrap().center();
    let mut capture = PanCapture::new(None);
    let mut frame = |view: &mut MapView, events| {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200., 800.),
            )),
            events,
            ..Default::default()
        };
        view.pan_input(&mut capture, &ctx, &mut raw);
        crate::test_support::run_ui(&ctx, raw, |ui| view.canvas_inner(ui, None));
        if !view.pan_active() {
            capture.release();
        }
    };
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    frame(
        &mut view,
        vec![egui::Event::PointerMoved(pos), button(true)],
    );
    frame(
        &mut view,
        vec![egui::Event::MouseMoved(egui::vec2(42., -24.))],
    );
    frame(&mut view, vec![button(false)]);
    assert_ne!(view.center, center);
    assert_eq!(view.workbench.analysis.start, Some(ground(A)));
    assert_eq!(view.workbench.analysis.goal, Some(ground(B)));

    frame(
        &mut view,
        vec![egui::Event::PointerMoved(pos), button(true)],
    );
    frame(&mut view, vec![button(false)]);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(view.workbench.analysis.picking);
    assert_eq!(view.workbench.analysis.start, Some(ground(A)));
    assert_eq!(view.workbench.analysis.goal, None);
    // Clear the per-frame capture motion before resuming ordinary canvas input.
    frame(&mut view, vec![]);
    key(&mut view, &ctx, Key::Escape);
    assert!(view.workbench.analysis.picking);
    assert_eq!(view.workbench.analysis.start, None);
    key(&mut view, &ctx, Key::Escape);
    assert!(!view.workbench.analysis.picking);

    key(&mut view, &ctx, Key::F9);
    pick(&mut view, &ctx, A);
    assert_eq!(view.workbench.analysis.start, Some(ground(A)));
    key(&mut view, &ctx, Key::F9);
    assert!(!view.workbench.analysis.picking);
    assert_eq!(view.workbench.analysis.start, None);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn dragging_an_endpoint_commits_only_on_release_and_escape_cancels_the_drag() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    setup(&ctx);
    key(&mut view, &ctx, Key::F9);
    pick(&mut view, &ctx, A);
    pick(&mut view, &ctx, B);
    let endpoints = |view: &MapView| {
        let a = &view.workbench.analysis;
        (a.start.unwrap().cell, a.goal.unwrap().cell)
    };
    let a2 = [35, 38];
    let b2 = [39, 38];
    for (from, to, expected) in [(A, a2, (a2, B)), (B, b2, (a2, b2))] {
        let previous = endpoints(&view);
        flat_frame(&mut view, &ctx, Some(from), Some(true), None);
        flat_frame(&mut view, &ctx, Some(to), None, None);
        assert_eq!(endpoints(&view), previous);
        flat_frame(&mut view, &ctx, Some(to), Some(false), None);
        assert_eq!(endpoints(&view), expected);
        assert!(!view.editor.gesture_active());
    }
    flat_frame(&mut view, &ctx, Some(a2), Some(true), None);
    flat_frame(&mut view, &ctx, Some(A), None, None);
    key(&mut view, &ctx, Key::Escape);
    flat_frame(&mut view, &ctx, Some(A), Some(false), None);
    assert_eq!(endpoints(&view), (a2, b2));
    flat_frame(&mut view, &ctx, Some(a2), Some(true), None);
    flat_frame(&mut view, &ctx, Some(A), None, Some(Key::F2));
    assert!(!view.editor.flat_view);
    flat_frame(&mut view, &ctx, Some(A), Some(false), None);
    assert_eq!(endpoints(&view), (a2, b2));
    assert!(view.workbench.analysis.picking);
    assert!(!view.editor.dirty());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn measurement_protects_selected_waypoint_until_tool_shortcut_returns_to_editing() {
    let (mut view, scene, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    setup(&ctx);
    view.editor
        .document_mut_for_test()
        .unwrap()
        .waypoint(42, A)
        .unwrap();
    view.editor.commit(&scene, "fixture waypoint");
    let id = view
        .editor
        .records()
        .iter()
        .find(|(_, r)| r.section == "Waypoints" && r.key == "42")
        .map(|(&id, _)| id)
        .unwrap();
    view.editor.select(Some(id));
    let before = view.editor.document().unwrap().snapshot().bytes().unwrap();

    key(&mut view, &ctx, Key::F9);
    pick(&mut view, &ctx, A);
    pick(&mut view, &ctx, B);
    key(&mut view, &ctx, Key::Delete);
    assert!(view.workbench.analysis.picking);
    assert_eq!(view.editor.selected, Some(id));
    assert_eq!(
        view.editor.document().unwrap().snapshot().bytes().unwrap(),
        before
    );

    key(&mut view, &ctx, Key::V);
    assert!(!view.workbench.analysis.picking);
    assert_eq!(view.editor.tool, crate::editing::Tool::Select);
    assert_eq!(view.workbench.analysis.start, Some(ground(A)));
    assert_eq!(view.workbench.analysis.goal, Some(ground(B)));
    key(&mut view, &ctx, Key::Delete);
    assert!(!view.editor.records().contains_key(&id));
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_focused_text_field_keeps_function_keys_out_of_the_canvas() {
    let (mut view, _, root) = flat_authoring_view();
    let ctx = egui::Context::default();
    setup(&ctx);
    let mut input = String::new();
    for key in [None, Some(Key::F8), Some(Key::F9)] {
        let mut raw = egui::RawInput::default();
        if let Some(key) = key {
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        crate::test_support::run_ui(&ctx, raw, |ui| {
            ui.text_edit_singleline(&mut input).request_focus();
            if key.is_some() {
                assert!(ui.ctx().text_edit_focused());
            }
            view.canvas_inner(ui, None);
        });
        assert!(!view.workbench.analysis.open);
        assert!(!view.workbench.analysis.picking);
        assert_eq!(view.workbench.analysis.layer, Layer::Off);
    }
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

fn tank_fixture() -> ra2_map_assets::test_support::Fixture {
    let fixture = crate::test_support::map_loader_fixture();
    std::fs::write(fixture.0.join("artmd.ini"), b"[TANK]\nFacings=8\n").unwrap();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[VehicleTypes]
0=TANK
[TANK]
Strength=200
Speed=6
SpeedType=Track
MovementZone=Normal
Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}
[Clear]
Foot=100%
Track=100%
Wheel=100%
Hover=100%
Float=0%
",
    )
    .unwrap();
    fixture
}

#[test]
fn pinned_route_recomputes_from_unsaved_terrain_and_undo() {
    use ra2_map_document::document::{Target, Value};

    let fixture = tank_fixture();
    let path = fixture.0.join("measure.map");
    let bytes = crate::new_map::NewMapOptions {
        width: 40,
        height: 40,
        level: 4,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    std::fs::write(&path, &bytes).unwrap();
    let (mut view, root) = view();
    let ctx = egui::Context::default();
    setup(&ctx);
    let wait = |view: &mut MapView, ready: fn(&MapView) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            view.poll(&ctx);
            flat_frame(view, &ctx, None, None, None);
            assert!(view.error.is_none(), "{:?}", view.error);
            let analysis = &view.workbench.analysis;
            assert!(analysis.error.is_none(), "{:?}", analysis.error);
            if !view.loading && !view.editor.refresh && ready(view) {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for analysis");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    view.open_now(fixture.0.clone(), path.to_string_lossy().into_owned());
    wait(&mut view, |view| view.scene.is_some());
    view.editor
        .activate_terrain_mode(ra2_map_scene::terrain_tools::TerrainMode::Plateau);
    view.editor.flat_view = true;
    view.center = crate::flat_view::position(A);
    view.zoom = 1.;
    view.fit = false;
    key(&mut view, &ctx, Key::F9);
    wait(&mut view, |view| view.workbench.analysis.grid.is_some());
    pick(&mut view, &ctx, A);
    wait(&mut view, |view| view.workbench.analysis.search.is_some());
    let search = view.workbench.analysis.search.clone().unwrap();
    for x in 36..=39 {
        flat_frame(&mut view, &ctx, Some([x, 35]), None, None);
        let a = &view.workbench.analysis;
        assert!(Arc::ptr_eq(&search, a.search.as_ref().unwrap()));
        assert_eq!(a.goal, None);
        assert_eq!(
            a.route.as_ref().unwrap().length,
            Some(u64::from(x - 35) * 1000)
        );
    }
    pick(&mut view, &ctx, B);
    key(&mut view, &ctx, Key::F9);
    let routed = |view: &MapView| view.workbench.analysis.route.is_some();
    wait(&mut view, routed);
    let analysis = &view.workbench.analysis;
    assert_eq!(
        analysis.grid.as_ref().unwrap().unit_id.as_deref(),
        Some("TANK")
    );
    let original = analysis.route.clone().unwrap();
    assert_eq!(original.outcome, Outcome::Reached);
    assert_eq!(original.length, Some(4000));

    let doc = view.editor.document_mut_for_test().unwrap();
    let mut isolated = doc.terrain(B).unwrap();
    isolated.level += 4;
    doc.set(Target::Terrain(B), Some(Value::Terrain(isolated)))
        .unwrap();
    view.editor
        .commit(view.scene.as_ref().unwrap(), "raise goal");
    flat_frame(&mut view, &ctx, None, None, None);
    assert!(view.workbench.analysis.route.is_none());
    wait(&mut view, routed);
    let analysis = &view.workbench.analysis;
    assert_eq!(analysis.goal, Some(ground(B)));
    assert_eq!(
        analysis.route.as_ref().unwrap().outcome,
        Outcome::Disconnected
    );
    assert_eq!(std::fs::read(&path).unwrap(), bytes);

    view.editor.history(false, view.scene.as_ref().unwrap());
    flat_frame(&mut view, &ctx, None, None, None);
    assert!(view.workbench.analysis.route.is_none());
    wait(&mut view, routed);
    assert_eq!(view.workbench.analysis.route, Some(original));
    assert!(!view.editor.dirty());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
