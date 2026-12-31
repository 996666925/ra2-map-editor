//! CPU-side egui layout/input regressions using explicitly synthetic geometry.
//! These are not OS-input, native-window, GPU-pixel or export-readback evidence.
use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};
use ra2_map_assets::preview::scene3d::{Dependency3d, Part3d, PartRole3d, Vertex3d};

struct LayoutState {
    browser: Browser,
    preview: egui::Rect,
}

fn synthetic_scene(part_count: usize) -> Arc<Scene3d> {
    let identity = [
        [1., 0., 0., 0.],
        [0., 1., 0., 0.],
        [0., 0., 1., 0.],
        [0., 0., 0., 1.],
    ];
    let mut translated = identity;
    translated[3][0] = 1.;
    Arc::new(Scene3d {
        model: None,
        name: "synthetic-layout.vxl".into(),
        source: "synthetic layout fixture / not an installed game sample".into(),
        palette_name: "synthetic.pal".into(),
        palette_source: "synthetic layout fixture".into(),
        palette: [[255; 4]; 256],
        vpl: vec![[0; 256]],
        parts: (0..part_count)
            .map(|i| Part3d {
                role: PartRole3d::Body,
                name: format!("layout-part-{i:03}"),
                vertices: [[0., 0., 0.], [1., 0., 0.], [0., 1., 1.]]
                    .map(|position| Vertex3d {
                        position,
                        normal: [0., 0., 1.],
                        game_normal: [0., 0., 1.],
                        color_index: 1,
                        normal_index: 0,
                    })
                    .to_vec(),
                indices: vec![0, 1, 2],
                poses: vec![identity, translated],
                bounds: Some(([0.; 3], [1.; 3])),
                animation_bounds: Some(([0.; 3], [2., 1., 1.])),
                normals_mode: 2,
            })
            .collect(),
        frame_count: 2,
        voxel_count: part_count,
        geometry_bytes: part_count * 3 * std::mem::size_of::<Vertex3d>(),
        dependencies: (0..160)
            .map(|i| Dependency3d {
                name: format!("layout-dependency-{i:03}"),
                source: format!("synthetic/{}sample.mix", "long-path/".repeat(24)),
                bytes: i,
            })
            .collect(),
        warnings: (0..160)
            .map(|i| format!("synthetic diagnostic {i}: {}", "detail ".repeat(32)))
            .map(crate::i18n::Message::Verbatim)
            .collect(),
    })
}

fn layout_harness(size: [f32; 2], ppp: f32, parts: usize) -> Harness<'static, LayoutState> {
    layout_harness_with_chrome(size, ppp, parts, false)
}

fn layout_rects(harness: &Harness<'_, LayoutState>) -> LayoutRects3d {
    harness.ctx.data(|data| {
        data.get_temp(egui::Id::unique("asset-preview-3d-layout-rects"))
            .expect("production 3D layout allocation")
    })
}

fn layout_harness_with_chrome(
    size: [f32; 2],
    ppp: f32,
    parts: usize,
    real_browser: bool,
) -> Harness<'static, LayoutState> {
    Harness::builder()
        .with_size(size)
        .with_pixels_per_point(ppp)
        .with_accessibility_check(false)
        .with_max_steps(32)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            move |ui, state| {
                if real_browser {
                    egui::Panel::top("layout-editor-header")
                        .exact_size(50.)
                        .show(ui, |ui| {
                            ui.label("Editor");
                        });
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new())
                        .show(ui, |ui| state.browser.show(ui, &mut String::new(), None));
                    state.preview = ui.ctx().data(|data| {
                        data.get_temp::<LayoutRects3d>(egui::Id::unique(
                            "asset-preview-3d-layout-rects",
                        ))
                        .expect("real Browser preview layout")
                        .preview
                    });
                    return;
                }
                // Representative editor + Browser chrome. The preview itself is
                // the production entry point, not a reimplementation of its UI.
                egui::Panel::top("layout-editor-browser-chrome")
                    .exact_size(110.)
                    .show(ui, |ui| {
                        ui.label("Editor / Browser toolbar");
                    });
                egui::Panel::left("layout-library")
                    .exact_size(260.)
                    .show(ui, |ui| {
                        ui.label("Resource library");
                    });
                egui::CentralPanel::default()
                    .frame(egui::Frame::new().inner_margin(12))
                    .show(ui, |ui| {
                        state.preview = ui.available_rect_before_wrap();
                        state.browser.preview3d(ui);
                    });
            },
            {
                let ctx = egui::Context::default();
                let mut browser = Browser::new(ctx, None, &AssetSelection::default()).unwrap();
                browser.preferences.map_source = false;
                browser.selection = Some(PreviewSelection {
                    name: "synthetic-layout.vxl".into(),
                    kind: AssetKind::Vxl,
                    index: 0,
                    palette: PaletteSelection::Unit,
                    options: Default::default(),
                });
                browser.view3d = Some(View3d::new(synthetic_scene(parts)));
                LayoutState {
                    browser,
                    preview: egui::Rect::NOTHING,
                }
            },
        )
}

fn assert_viewport(harness: &Harness<'_, LayoutState>, min_height: f32) -> egui::Rect {
    let state = harness.state();
    let canvas = state
        .browser
        .canvas_rect
        .expect("actual allocated viewport");
    let preview = state.preview;
    assert!(preview.contains_rect(canvas), "{preview:?}: {canvas:?}");
    assert!(canvas.width() >= 240., "{canvas:?}");
    assert!(canvas.height() >= min_height, "{canvas:?}");
    assert!(
        canvas.height() / preview.height() > 0.85,
        "viewport must dominate preview height: {canvas:?} / {preview:?}"
    );
    assert!(
        canvas.area() / preview.area() > 0.45,
        "viewport must dominate preview area: {canvas:?} / {preview:?}"
    );
    assert!(state.browser.request_id.is_none());
    assert!(state.browser.renderer3d.is_none());
    canvas
}

fn assert_common_controls(harness: &mut Harness<'_, LayoutState>) {
    let preview = harness.state().preview;
    let canvas = harness.state().browser.canvas_rect.unwrap();
    for label in [
        tr!(model.free_3d),
        tr!(model.unlit),
        tr!(model.geometry_normals),
        tr!(model.perspective),
        tr!(model.orthographic),
        tr!(common.fit_view),
        tr!(model.reset_camera),
        tr!(model.game_view),
        tr!(model.isometric),
        tr!(model.export_3d_view_png),
        tr!(common.previous_frame),
        tr!(common.next_frame),
    ] {
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        let rect = harness.get_by_label(label).rect();
        assert!(
            preview.contains_rect(rect),
            "{label}: {rect:?} / {preview:?}"
        );
        assert!(
            rect.bottom() <= canvas.top() || rect.left() >= canvas.right(),
            "{label} overlaps viewport: {rect:?} / {canvas:?}"
        );
    }
}

fn assert_secondary_sliders_fit_width(harness: &Harness<'_, LayoutState>) {
    let preview = harness.state().preview;
    // Vertical scrolling may hide these controls, but it must never shift
    // their intrinsic horizontal allocations beyond the preview's boundary.
    for label in [
        tr!(model.turret_yaw),
        tr!(model.barrel_pitch),
        tr!(model.light_direction),
        tr!(model.main_light_intensity),
        tr!(model.ambient_light),
    ] {
        let mut count = 0;
        for control in harness.get_all_by_label(label) {
            let rect = control.rect();
            assert!(
                rect.left() >= preview.left() && rect.right() <= preview.right(),
                "secondary composite {label} exceeds preview width: {rect:?} / {preview:?}"
            );
            count += 1;
        }
        assert!(count > 0, "missing expanded control: {label}");
    }
}

fn open_section(harness: &mut Harness<'_, LayoutState>, label: &str) {
    if harness.query_by_label(label).is_none() {
        harness.get_by_label(tr!(common.preview_settings)).click();
        harness.run();
    }
    harness.get_by_label(label).scroll_to_me();
    harness.run();
    harness.get_by_label(label).click();
    harness.run();
}

#[test]
fn viewport_dominates_ordinary_compact_and_high_dpi_layouts_in_both_languages() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for (size, ppp, min_height) in [
            ([1024., 768.], 1., 350.),
            ([900., 600.], 1., 250.),
            ([1024., 768.], 1.5, 350.),
            // 1024x768 physical pixels with 125% desktop scaling.
            ([819.2, 614.4], 1.25, 260.),
            ([1280., 800.], 2., 370.),
        ] {
            let mut harness = layout_harness(size, ppp, 3);
            harness.run();
            assert!((harness.ctx.pixels_per_point() - ppp).abs() < 0.001);
            assert_viewport(&harness, min_height);
            if layout_rects(&harness).inspector == egui::Rect::NOTHING {
                harness.get_by_label(tr!(common.preview_settings)).click();
                harness.run();
            }
            assert_common_controls(&mut harness);
            assert!(
                harness.query_by_label(tr!(model.front)).is_none(),
                "secondary presets start folded"
            );
            harness.get_by_label(tr!(common.next_frame)).scroll_to_me();
            harness.run();
            harness.get_by_label(tr!(common.next_frame)).click();
            harness.run();
            assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
            harness.get_by_label(tr!(model.orthographic)).click();
            harness.run();
            assert_eq!(
                harness
                    .state()
                    .browser
                    .view3d
                    .as_ref()
                    .unwrap()
                    .camera
                    .projection(),
                Projection::Orthographic
            );
            assert_viewport(&harness, min_height);
            if layout_rects(&harness).inspector == egui::Rect::NOTHING {
                harness.get_by_label(tr!(common.preview_settings)).click();
                harness.run();
            }
            assert_common_controls(&mut harness);
        }
    }
}

#[test]
fn expanded_inspector_long_errors_parts_and_diagnostics_cannot_displace_viewport() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    for (size, ppp, min_height) in [([1024., 768.], 1.5, 350.), ([900., 600.], 1., 250.)] {
        let mut harness = layout_harness(size, ppp, 192);
        harness.run();
        for label in [
            tr!(model.camera_presets_background),
            tr!(model.parts_inspection_lighting),
            tr!(model.model_sources_diagnostics),
            tr!(model.model_dependencies),
        ] {
            open_section(&mut harness, label);
            if label == tr!(model.parts_inspection_lighting) {
                assert_secondary_sliders_fit_width(&harness);
            }
            assert_viewport(&harness, min_height);
            if layout_rects(&harness).inspector == egui::Rect::NOTHING {
                harness.get_by_label(tr!(common.preview_settings)).click();
                harness.run();
            }
            assert_common_controls(&mut harness);
        }
        harness.state_mut().browser.error = Some("synthetic long decoder diagnostic\n".repeat(120));
        harness.run();
        assert_viewport(&harness, min_height);
        assert_common_controls(&mut harness);
        harness.get_by_label(tr!(common.next_frame)).scroll_to_me();
        harness.run();
        harness.get_by_label(tr!(common.next_frame)).click();
        harness.run();
        assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
        harness.get_by_label(tr!(model.isometric)).click();
        harness.run();
        harness.get_by_label(tr!(common.play)).click();
        harness.run();
        assert!(harness.state().browser.playing);
        assert!(harness.query_by_label(tr!(common.pause)).is_some());
        assert_viewport(&harness, min_height);
    }
}

#[test]
fn bounded_part_list_keeps_last_part_reachable_without_moving_transport_or_canvas() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let mut harness = layout_harness([1024., 768.], 1.25, 192);
    harness.run();
    open_section(&mut harness, tr!(model.parts_inspection_lighting));
    let last = "layout-part-191";
    harness.get_by_label(last).scroll_to_me();
    harness.run();
    assert_viewport(&harness, 350.);
    let before = harness.state().browser.canvas_rect.unwrap();
    let control = harness.get_by_label(last).rect();
    assert!(
        layout_rects(&harness).inspector.contains_rect(control),
        "scrolled part must be inside the actual inspector: {control:?} / {:?}",
        layout_rects(&harness).inspector
    );
    assert!(
        harness.state().preview.contains_rect(control),
        "{control:?}"
    );
    assert!(
        control.left() >= before.right(),
        "part escaped its inspector"
    );
    harness.get_by_label(last).click();
    harness.run();
    assert!(!harness.state().browser.view3d.as_ref().unwrap().visible[191]);
    assert_eq!(harness.state().browser.canvas_rect.unwrap(), before);
    assert_common_controls(&mut harness);
    open_section(&mut harness, tr!(model.model_sources_diagnostics));
    harness.get_by_label(tr!(common.next_frame)).scroll_to_me();
    harness.run();
    harness.get_by_label(tr!(common.next_frame)).click();
    harness.run();
    assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
    assert_viewport(&harness, 350.);
}

#[test]
fn real_browser_chrome_keeps_compact_viewport_dominant_with_scrolled_parts_and_errors() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for (size, ppp, min_height) in [
            ([900., 600.], 1., 160.),
            ([1024., 768.], 1.5, 250.),
            ([819.2, 614.4], 1.25, 140.),
        ] {
            let mut harness = layout_harness_with_chrome(size, ppp, 192, true);
            harness.run();
            assert_viewport(&harness, min_height);
            if layout_rects(&harness).inspector == egui::Rect::NOTHING {
                harness.get_by_label(tr!(common.preview_settings)).click();
                harness.run();
            }
            assert_common_controls(&mut harness);
            open_section(&mut harness, tr!(model.camera_presets_background));
            for label in [tr!(model.ground_grid), tr!(model.axes)] {
                harness.get_by_label(label).scroll_to_me();
                harness.run();
                let inspector = layout_rects(&harness).inspector;
                assert!(
                    inspector.height() >= 22.,
                    "{language:?} {size:?} ppp={ppp}: inspector too short: {inspector:?}"
                );
                assert!(
                    inspector.contains_rect(harness.get_by_label(label).rect()),
                    "secondary overlay toggle must be completely inside {inspector:?}"
                );
                harness.get_by_label(label).click();
                harness.run();
                assert_viewport(&harness, min_height);
            }
            assert!(!harness.state().browser.view3d.as_ref().unwrap().grid);
            assert!(!harness.state().browser.view3d.as_ref().unwrap().axes);
            open_section(&mut harness, tr!(model.parts_inspection_lighting));
            assert_secondary_sliders_fit_width(&harness);
            let last = "layout-part-191";
            harness.get_by_label(last).scroll_to_me();
            harness.run();
            let inspector = layout_rects(&harness).inspector;
            assert!(
                inspector.height() >= 22.,
                "{language:?} {size:?} ppp={ppp}: inspector must fit a complete checkbox: {inspector:?}"
            );
            assert!(
                inspector.contains_rect(harness.get_by_label(last).rect()),
                "last part {:?} must be genuinely clickable within {inspector:?}",
                harness.get_by_label(last).rect()
            );
            harness.get_by_label(last).click();
            harness.run();
            assert!(!harness.state().browser.view3d.as_ref().unwrap().visible[191]);
            assert_viewport(&harness, min_height);
            open_section(&mut harness, tr!(model.model_sources_diagnostics));
            harness.state_mut().browser.error =
                Some("synthetic multiline diagnostic\n".repeat(120));
            harness.run();
            assert_viewport(&harness, min_height);
            if layout_rects(&harness).inspector == egui::Rect::NOTHING {
                harness.get_by_label(tr!(common.preview_settings)).click();
                harness.run();
            }
            assert_common_controls(&mut harness);
            harness.get_by_label(tr!(common.next_frame)).scroll_to_me();
            harness.run();
            harness.get_by_label(tr!(common.next_frame)).click();
            harness.run();
            assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
        }
    }
}

#[test]
fn collapsing_settings_expands_canvas_without_changing_frame_or_camera() {
    let mut h = layout_harness([1024., 768.], 1.25, 192);
    h.run();
    let before = assert_viewport(&h, 500.);
    let view = h.state_mut().browser.view3d.as_mut().unwrap();
    view.inspection_camera_command(
        &scene_controls::CameraOperation::Orbit {
            delta_radians: [0.3, -0.2],
        },
        false,
    );
    let camera = view.camera.clone();
    let frame = view.frame;
    h.get_by_label(tr!(common.preview_settings)).click();
    h.run();
    let after = assert_viewport(&h, 500.);
    assert!(after.width() > before.width() + 200.);
    assert_eq!(before.y_range(), after.y_range());
    let view = h.state().browser.view3d.as_ref().unwrap();
    assert_eq!(view.frame, frame);
    assert_eq!(view.camera, camera);
    assert!(h.query_by_label(tr!(model.model_dependencies)).is_none());
    h.get_by_label(tr!(common.preview_settings)).click();
    h.run();
    assert_eq!(assert_viewport(&h, 500.), before);
    assert_eq!(h.state().browser.view3d.as_ref().unwrap().camera, camera);
}

#[test]
fn frequent_numeric_property_edits_keep_inspector_controls_stationary() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut h = layout_harness([1024., 768.], 1., 3);
        h.run();
        open_section(&mut h, tr!(model.parts_inspection_lighting));
        h.get_by_role_and_label(egui::accesskit::Role::Slider, tr!(model.light_direction))
            .scroll_to_me();
        h.run();
        let before = h
            .get_by_role_and_label(egui::accesskit::Role::Slider, tr!(model.light_direction))
            .rect();
        let canvas = h.state().browser.canvas_rect;
        for (i, value) in [0., 9., -9., 99., -99., 180., -180., 0.]
            .into_iter()
            .cycle()
            .take(40)
            .enumerate()
        {
            let view = h.state_mut().browser.view3d.as_mut().unwrap();
            view.light_angle = value;
            view.turret_yaw = value;
            view.barrel_pitch = value.clamp(-45., 75.);
            view.remap = if i % 2 == 0 { [0; 3] } else { [255; 3] };
            h.state_mut().browser.preferences.fps = if i % 2 == 0 { 1. } else { 30. };
            h.step();
            let actual = h
                .get_by_role_and_label(egui::accesskit::Role::Slider, tr!(model.light_direction))
                .rect();
            assert!(
                (before.min - actual.min).length() < 0.75
                    && (before.height() - actual.height()).abs() < 0.75,
                "property edit {i}/{value}: {before:?} -> {actual:?}"
            );
            assert_eq!(canvas, h.state().browser.canvas_rect);
        }
    }
}
