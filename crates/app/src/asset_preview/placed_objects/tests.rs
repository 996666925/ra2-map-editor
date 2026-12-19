use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};
use ra2_map_assets::test_support::Fixture;
use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};

struct UiState {
    browser: Browser,
    source: PreviewSource,
}

fn map_fixture() -> (Fixture, ra2_map_scene::map::MapScene, PreviewSource) {
    map_fixture_with(Fixture::with_shp_turret())
}

fn map_fixture_with(fixture: Fixture) -> (Fixture, ra2_map_scene::map::MapScene, PreviewSource) {
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("object-preview.map".into(), "test".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    doc.add_record("Structures", [20, 20], "Neutral", "GUN")
        .unwrap();
    doc.add_record("Units", [20, 20], "Neutral", "TANK")
        .unwrap();
    doc.commit("objects");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "object-preview.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: "map-1".into(),
    };
    (fixture, scene, source)
}

fn harness(
    scene: &ra2_map_scene::map::MapScene,
    source: PreviewSource,
    ppp: f32,
) -> Harness<'static, UiState> {
    let mut harness = Harness::builder()
        .with_size([900., 600.])
        .with_pixels_per_point(ppp)
        .with_accessibility_check(false)
        .with_max_steps(48)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, state| {
                egui::Panel::top("placed-test-header")
                    .exact_size(50.)
                    .show(ui, |ui| {
                        ui.label("Editor");
                    });
                egui::CentralPanel::default().show(ui, |ui| {
                    state
                        .browser
                        .show(ui, &mut String::new(), Some(state.source.clone()));
                });
            },
            UiState {
                browser: Browser::new(egui::Context::default(), None, &AssetSelection::default())
                    .unwrap(),
                source: source.clone(),
            },
        );
    let browser = &mut harness.state_mut().browser;
    browser.source = Some(source.clone());
    browser.followed_map = Some(source.clone());
    browser.set_applied_scene(Some((
        source,
        scene,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    harness.run();
    harness
}

fn click(harness: &mut Harness<'_, UiState>, label: &str) {
    harness.get_by_label(label).scroll_to_me();
    harness.run();
    let rect = harness.get_by_label(label).rect();
    assert!(
        harness.ctx.content_rect().contains_rect(rect),
        "unreachable {label}: {rect:?}"
    );
    harness.get_by_label(label).click();
    harness.step();
    finish(harness);
}

fn finish(harness: &mut Harness<'_, UiState>) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while harness
        .state()
        .browser
        .placed_view
        .as_ref()
        .is_some_and(|view| view.request.is_some())
    {
        let ctx = harness.ctx.clone();
        harness.state_mut().browser.poll_placed(&ctx);
        assert!(Instant::now() < deadline, "placed-object worker timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
    harness.run();
    assert!(
        harness.state().browser.error.is_none(),
        "{:?}",
        harness.state().browser.error
    );
}

#[test]
fn placed_object_widgets_match_map_passes_and_revoke_source_snapshots() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (_fixture, scene, source) = map_fixture();
        let baseline = scene.source.edit_base.as_ref().unwrap();
        let (&owner, record) = baseline
            .records
            .iter()
            .find(|(_, record)| record.type_id() == "GUN")
            .unwrap();
        let label = format!("GUN · Structures [{}]", record.key);
        let mut harness = harness(&scene, source.clone(), 2.);
        click(&mut harness, tr!(object_preview.map_objects));
        click(&mut harness, &label);
        finish(&mut harness);
        let expected = scene
            .visual
            .object_preview_controlled(owner, &|| false)
            .unwrap()
            .render_controlled(ViewOptions::default(), &|| false)
            .unwrap();
        let view = harness.state().browser.placed_view.as_ref().unwrap();
        assert_eq!(view.displayed.as_ref().unwrap().image.rgba, expected.rgba);
        let canvas = harness.state().browser.canvas_rect.unwrap();
        assert!(
            canvas.width() > 120. && canvas.height() > 100.,
            "{canvas:?}"
        );
        assert!(harness.ctx.content_rect().contains_rect(canvas));
        click(&mut harness, tr!(object_preview.map_lighting));
        finish(&mut harness);
        assert!(
            !harness
                .state()
                .browser
                .placed_view
                .as_ref()
                .unwrap()
                .lighting
        );
        click(&mut harness, tr!(object_preview.house_colors));
        finish(&mut harness);
        let expected = scene
            .visual
            .object_preview_controlled(owner, &|| false)
            .unwrap()
            .render_controlled(
                ViewOptions {
                    lighting: false,
                    remap: false,
                    ..Default::default()
                },
                &|| false,
            )
            .unwrap();
        assert_eq!(
            harness
                .state()
                .browser
                .placed_view
                .as_ref()
                .unwrap()
                .displayed
                .as_ref()
                .unwrap()
                .image
                .rgba,
            expected.rgba
        );
        let weak_image = Arc::downgrade(
            &harness
                .state()
                .browser
                .placed_view
                .as_ref()
                .unwrap()
                .displayed
                .as_ref()
                .unwrap()
                .image,
        );
        let mut cloned_map = scene.clone();
        cloned_map.visual = Arc::new(scene.visual.as_ref().clone());
        let cloned = Arc::new(cloned_map);
        harness
            .state_mut()
            .browser
            .set_applied_scene(Some((source, &cloned, baseline.clone())));
        assert!(harness.state().browser.placed_view.is_none());
        assert!(weak_image.upgrade().is_none());
    }
}

#[test]
fn placed_request_is_cancelled_when_opening_a_resource_or_changing_source_mode() {
    let (_fixture, scene, source) = map_fixture();
    let mut harness = harness(&scene, source, 1.);
    click(&mut harness, tr!(object_preview.map_objects));
    let browser = &mut harness.state_mut().browser;
    browser.placed_view.as_mut().unwrap().selected = Some(0);
    browser.request_placed();
    assert!(browser.placed_view.as_ref().unwrap().request.is_some());
    browser.open_name("gi.shp".into(), 0);
    assert!(browser.placed_view.is_none());
    // A pending asynchronous decode legitimately keeps the spinner repainting.
    // Wait for actual completion instead of asking the UI to become idle.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while harness.state().browser.request_id.is_some() {
        harness.step();
        assert!(
            std::time::Instant::now() < deadline,
            "resource decode did not complete"
        );
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    harness.run();
    click(&mut harness, tr!(object_preview.map_objects));
    click(&mut harness, tr!(preview.resource_source));
    click(&mut harness, tr!(preview.separate_game_directory));
    assert!(harness.state().browser.placed_view.is_none());
    assert!(harness.state().browser.displayed.is_none());
}

#[test]
fn placed_house_blackout_toggle_preserves_published_raster_and_retries_current_record() {
    let fixture = Fixture::with_shp_turret();
    let rules = fixture.0.join("rulesmd.ini");
    let source = std::fs::read_to_string(&rules).unwrap();
    std::fs::write(
        &rules,
        source
            .replace("[GUN]\n", "[GUN]\nPoweredSpecial=yes\n")
            .replace("0=GUNTUR\n", "0=GUNTUR\n1=GLOW\n"),
    )
    .unwrap();
    let art = fixture.0.join("artmd.ini");
    let source = std::fs::read_to_string(&art).unwrap();
    std::fs::write(
        &art,
        source.replace(
            "[BODY]\n",
            "[BODY]\nActiveAnim=GLOW\nActiveAnimX=4\nActiveAnimPoweredSpecial=yes\n",
        ) + "\n[GLOW]\nStart=0\n",
    )
    .unwrap();
    std::fs::copy(fixture.0.join("block.shp"), fixture.0.join("glow.shp")).unwrap();

    let (_fixture, scene, source) = map_fixture_with(fixture);
    let baseline = scene.source.edit_base.as_ref().unwrap();
    let (&owner, record) = baseline
        .records
        .iter()
        .find(|(_, record)| record.type_id() == "GUN")
        .unwrap();
    let (&tank_owner, tank) = baseline
        .records
        .iter()
        .find(|(_, record)| record.type_id() == "TANK")
        .unwrap();
    let record_label = format!("GUN · Structures [{}]", record.key);
    let tank_label = format!("TANK · Units [{}]", tank.key);
    let toggle = tr!(object_preview.simulate_house_blackout_rules_art);
    assert!(scene.visual.has_house_blackout_pose(owner));
    assert!(!scene.visual.has_house_blackout_pose(tank_owner));
    let default = scene
        .visual
        .object_preview_controlled(owner, &|| false)
        .unwrap();
    let blackout = scene
        .visual
        .object_preview_house_blackout_controlled(owner, &|| false)
        .unwrap();
    assert!(
        scene
            .visual
            .object_preview_house_blackout_controlled(owner, &|| true)
            .is_err()
    );
    let original = default
        .render_controlled(ViewOptions::default(), &|| false)
        .unwrap()
        .rgba;
    let dark = blackout
        .render_controlled(ViewOptions::default(), &|| false)
        .unwrap()
        .rgba;
    assert_ne!(original, dark);
    assert_eq!(default.draws().len(), blackout.draws().len());
    assert_eq!(
        default.draws().last().unwrap().position,
        blackout.draws().last().unwrap().position,
        "same turret position"
    );

    let mut harness = harness(&scene, source, 1.);
    click(&mut harness, tr!(object_preview.map_objects));
    click(&mut harness, &record_label);
    let displayed = |state: &UiState| {
        state
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .displayed
            .as_ref()
            .unwrap()
            .image
            .clone()
    };
    assert_eq!(displayed(harness.state()).rgba, original);
    click(&mut harness, toggle);
    assert_eq!(displayed(harness.state()).rgba, dark);
    click(&mut harness, toggle);
    assert_eq!(displayed(harness.state()).rgba, original);
    click(&mut harness, toggle);
    click(&mut harness, &tank_label);
    assert!(
        !harness
            .state()
            .browser
            .placed_view
            .as_ref()
            .unwrap()
            .house_blackout
    );
    click(&mut harness, &record_label);
    assert_eq!(displayed(harness.state()).rgba, original);
    assert_eq!(
        scene
            .visual
            .object_preview_controlled(owner, &|| false)
            .unwrap()
            .render_controlled(ViewOptions::default(), &|| false)
            .unwrap()
            .rgba,
        original
    );
}

#[test]
#[cfg(feature = "smoke-test")]
fn vehicle_single_layer_probe_does_not_weaken_multilayer_object_audit() {
    let (_fixture, scene, source) = map_fixture();
    let record = scene
        .source
        .edit_base
        .as_ref()
        .unwrap()
        .records
        .values()
        .find(|record| record.type_id() == "GUN")
        .unwrap();
    let label = format!("GUN · Structures [{}]", record.key);
    let mut h = harness(&scene, source, 1.);
    click(&mut h, tr!(object_preview.map_objects));
    click(&mut h, &label);
    finish(&mut h);
    h.state_mut()
        .browser
        .placed_view
        .as_mut()
        .unwrap()
        .displayed
        .as_mut()
        .unwrap()
        .draw_count = 1;
    assert!(h.state().browser.smoke_placed_probe().is_err());
    let (probe, _) = h
        .state()
        .browser
        .smoke_objects_snapshot(87)
        .unwrap()
        .unwrap();
    assert_eq!(probe["draw_count"], 1);
    h.state_mut()
        .browser
        .placed_view
        .as_mut()
        .unwrap()
        .displayed
        .as_mut()
        .unwrap()
        .draw_count = 0;
    assert!(h.state().browser.smoke_objects_snapshot(87).is_err());
}

// Render the real production panes, but poll asynchronous work explicitly.
// This keeps even an immediately completed worker/export in its busy UI state
// until the test observes it, rather than depending on scheduler timing.
fn layout_harness(
    scene: &ra2_map_scene::map::MapScene,
    source: PreviewSource,
    ppp: f32,
) -> Harness<'static, UiState> {
    let mut h = Harness::builder()
        .with_size([800.0, 600.0])
        .with_pixels_per_point(ppp)
        .with_accessibility_check(false)
        .with_max_steps(64)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, state: &mut UiState| {
                egui::Panel::top("placed-layout-header")
                    .exact_size(50.0)
                    .show(ui, |ui| {
                        ui.label("Editor");
                    });
                egui::Panel::left("placed-layout-library")
                    .exact_size(176.0)
                    .resizable(false)
                    .show(ui, |ui| state.browser.placed_library(ui));
                egui::CentralPanel::default().show(ui, |ui| state.browser.preview_placed(ui));
            },
            UiState {
                browser: Browser::new(egui::Context::default(), None, &AssetSelection::default())
                    .unwrap(),
                source: source.clone(),
            },
        );
    let ctx = h.ctx.clone();
    let browser = &mut h.state_mut().browser;
    browser.source = Some(source.clone());
    browser.followed_map = Some(source.clone());
    browser.set_applied_scene(Some((
        source,
        scene,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    browser.enter_placed_mode(&ctx).unwrap();
    h.run();
    h
}

fn layout_blackout_fixture() -> (Fixture, ra2_map_scene::map::MapScene, PreviewSource) {
    let fixture = Fixture::with_shp_turret();
    let rules = fixture.0.join("rulesmd.ini");
    std::fs::write(
        &rules,
        std::fs::read_to_string(&rules)
            .unwrap()
            .replace("[GUN]\n", "[GUN]\nPoweredSpecial=yes\n")
            .replace("0=GUNTUR\n", "0=GUNTUR\n1=GLOW\n"),
    )
    .unwrap();
    let art = fixture.0.join("artmd.ini");
    std::fs::write(
        &art,
        std::fs::read_to_string(&art).unwrap().replace(
            "[BODY]\n",
            "[BODY]\nActiveAnim=GLOW\nActiveAnimX=4\nActiveAnimPoweredSpecial=yes\n",
        ) + "\n[GLOW]\nStart=0\n",
    )
    .unwrap();
    std::fs::copy(fixture.0.join("block.shp"), fixture.0.join("glow.shp")).unwrap();
    map_fixture_with(fixture)
}

fn placed_layout_rects(h: &Harness<'_, UiState>) -> Vec<egui::Rect> {
    use egui::accesskit::Role;

    let canvas = h
        .state()
        .browser
        .canvas_rect
        .expect("canvas survives without an image");
    let mut rects = vec![canvas];
    for (role, label) in [
        (
            Role::CheckBox,
            tr!(object_preview.simulate_house_blackout_rules_art),
        ),
        (Role::CheckBox, tr!(object_preview.map_lighting)),
        (Role::CheckBox, tr!(object_preview.house_colors)),
        (Role::Button, tr!(common.fit_view)),
        (Role::Button, "1:1"),
        (Role::Button, tr!(common.export_png)),
        (Role::Button, tr!(common.retry_selected_asset)),
    ] {
        let rect = h.get_by_role_and_label(role, label).rect();
        assert!(
            h.ctx.content_rect().contains_rect(rect),
            "unreachable {label}: {rect:?}"
        );
        assert!(
            rect.left() >= canvas.right(),
            "{label} overlaps canvas: {rect:?}"
        );
        rects.push(rect);
    }
    rects
}

fn assert_placed_layout(h: &Harness<'_, UiState>, expected: &[egui::Rect]) {
    let actual = placed_layout_rects(h);
    assert_eq!(actual.len(), expected.len());
    let tolerance = 0.5 / h.ctx.pixels_per_point();
    for (actual, expected) in actual.iter().zip(expected) {
        for (actual, expected) in [
            (actual.left(), expected.left()),
            (actual.top(), expected.top()),
            (actual.right(), expected.right()),
            (actual.bottom(), expected.bottom()),
        ] {
            assert!(
                (actual - expected).abs() <= tolerance,
                "placed UI moved: {actual} != {expected}"
            );
        }
    }
}

fn placed_button_enabled(h: &Harness<'_, UiState>, label: &str, enabled: bool) {
    use egui_kittest::kittest::NodeT as _;
    assert_eq!(
        !h.get_by_role_and_label(egui::accesskit::Role::Button, label)
            .accesskit_node()
            .is_disabled(),
        enabled,
        "{label} enabled"
    );
}

fn shape_uses_texture(shape: &egui::Shape, texture: egui::TextureId) -> bool {
    match shape {
        egui::Shape::Mesh(mesh) => mesh.texture_id == texture,
        egui::Shape::Vec(shapes) => shapes
            .iter()
            .any(|shape| shape_uses_texture(shape, texture)),
        _ => false,
    }
}

fn placed_camera(h: &mut Harness<'_, UiState>, image: egui::Vec2) -> (f32, egui::Vec2) {
    let viewport = h.state().browser.canvas_rect.unwrap().size();
    h.state_mut().browser.camera.view(viewport, image)
}

#[test]
fn placed_controls_stay_fixed_during_requests_errors_exports_and_repeated_options() {
    let (fixture, scene, source) = layout_blackout_fixture();
    let record = scene
        .source
        .edit_base
        .as_ref()
        .unwrap()
        .records
        .values()
        .find(|record| record.type_id() == "GUN")
        .unwrap();
    let label = format!("GUN · Structures [{}]", record.key);
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for ppp in [1.0, 2.0] {
            let mut h = layout_harness(&scene, source.clone(), ppp);
            click(&mut h, &label);
            let image = &h
                .state()
                .browser
                .placed_view
                .as_ref()
                .unwrap()
                .displayed
                .as_ref()
                .unwrap()
                .image;
            let image_size = egui::vec2(image.info.width as f32, image.info.height as f32);
            let baseline = placed_layout_rects(&h);
            assert!(baseline[0].width() > 120.0 && baseline[0].height() > 100.0);
            placed_button_enabled(&h, tr!(common.retry_selected_asset), false);

            // Actual camera gestures, not private Camera fields. Start at a
            // known physical 1:1 scale, zoom, then drag off the fitted center.
            click(&mut h, "1:1");
            let center = h.state().browser.canvas_rect.unwrap().center();
            h.hover_at(center);
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 60.0),
                modifiers: egui::Modifiers::NONE,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
            });
            h.run();
            h.drag_at(center);
            h.step();
            let dragged = center + egui::vec2(19.0, -13.0);
            h.hover_at(dragged);
            h.step();
            h.drop_at(dragged);
            h.run();
            let camera = placed_camera(&mut h, image_size);
            assert!(camera.0 > 1.0 / ppp, "wheel did not zoom");
            assert!(camera.1.length() > 1.0, "drag did not pan");
            assert_placed_layout(&h, &baseline);

            for cycle in 0..3 {
                for option in [
                    tr!(object_preview.map_lighting),
                    tr!(object_preview.house_colors),
                    tr!(object_preview.simulate_house_blackout_rules_art),
                ] {
                    let view = h.state().browser.placed_view.as_ref().unwrap();
                    let old_texture = view.displayed.as_ref().unwrap().texture.id();
                    let old_image = Arc::downgrade(&view.displayed.as_ref().unwrap().image);
                    let old_options = (view.lighting, view.remap, view.house_blackout);
                    h.get_by_label(option).click();
                    h.step();
                    let view = h.state().browser.placed_view.as_ref().unwrap();
                    assert_ne!(
                        (view.lighting, view.remap, view.house_blackout),
                        old_options
                    );
                    assert!(
                        view.request.is_some(),
                        "option did not request production worker"
                    );
                    assert!(view.displayed.is_none(), "request retained old pixels");
                    assert!(
                        old_image.upgrade().is_none(),
                        "view retained old image ownership"
                    );
                    assert!(
                        !h.output()
                            .shapes
                            .iter()
                            .any(|shape| shape_uses_texture(&shape.shape, old_texture)),
                        "old texture was painted"
                    );
                    h.run(); // No asynchronous poll: busy remains observable.
                    assert_placed_layout(&h, &baseline);
                    assert_eq!(placed_camera(&mut h, image_size), camera);
                    for label in [
                        tr!(common.fit_view),
                        "1:1",
                        tr!(common.export_png),
                        tr!(common.retry_selected_asset),
                    ] {
                        placed_button_enabled(&h, label, false);
                    }
                    // Clicking a disabled export must not launch a dialog/job.
                    h.get_by_role_and_label(egui::accesskit::Role::Button, tr!(common.export_png))
                        .click();
                    h.run();
                    assert!(!h.state().browser.exporter.busy());
                    finish(&mut h);
                    assert_placed_layout(&h, &baseline);
                    assert_eq!(placed_camera(&mut h, image_size), camera);
                    placed_button_enabled(&h, tr!(common.export_png), true);
                }

                // Freeze a real same-owner request, then inject a worker error
                // through existing public-to-parent state. No new metadata or
                // requested-owner internals are read or fabricated here.
                h.state_mut().browser.request_placed();
                h.state().browser.placed_service.as_ref().unwrap().cancel();
                let browser = &mut h.state_mut().browser;
                browser.placed_view.as_mut().unwrap().request = None;
                browser.error = Some(format!(
                    "load failure {cycle}: {}",
                    "very-long-resource-path/".repeat(40)
                ));
                h.run();
                assert_placed_layout(&h, &baseline);
                assert_eq!(placed_camera(&mut h, image_size), camera);
                assert!(
                    h.state()
                        .browser
                        .placed_view
                        .as_ref()
                        .unwrap()
                        .displayed
                        .is_none()
                );
                placed_button_enabled(&h, tr!(common.retry_selected_asset), true);
                placed_button_enabled(&h, tr!(common.export_png), false);
                h.get_by_role_and_label(
                    egui::accesskit::Role::Button,
                    tr!(common.retry_selected_asset),
                )
                .click();
                h.step();
                assert!(h.state().browser.error.is_none());
                assert!(
                    h.state()
                        .browser
                        .placed_view
                        .as_ref()
                        .unwrap()
                        .request
                        .is_some()
                );
                assert_placed_layout(&h, &baseline);
                finish(&mut h);
                assert_placed_layout(&h, &baseline);
                assert_eq!(placed_camera(&mut h, image_size), camera);
                placed_button_enabled(&h, tr!(common.retry_selected_asset), false);
                placed_button_enabled(&h, tr!(common.export_png), true);

                // A real export stays busy until explicitly polled, even if
                // this tiny fixture has already been encoded by the worker.
                let image = h
                    .state()
                    .browser
                    .placed_view
                    .as_ref()
                    .unwrap()
                    .displayed
                    .as_ref()
                    .unwrap()
                    .image
                    .clone();
                let size = [image.info.width, image.info.height];
                let ctx = h.ctx.clone();
                let path = fixture.0.join(format!("placed-layout-{ppp}-{cycle}.png"));
                h.state_mut()
                    .browser
                    .exporter
                    .start(&ctx, image, size, [0, 0], path)
                    .unwrap();
                h.run();
                assert!(h.state().browser.exporter.busy());
                placed_button_enabled(&h, tr!(common.export_png), false);
                assert_placed_layout(&h, &baseline);
                assert_eq!(placed_camera(&mut h, image_size), camera);
                let deadline = Instant::now() + Duration::from_secs(15);
                let exported = loop {
                    if let Some(result) = h.state_mut().browser.exporter.poll() {
                        break result.unwrap();
                    }
                    assert!(Instant::now() < deadline, "export worker timed out");
                    std::thread::sleep(Duration::from_millis(1));
                };
                assert!(exported.exists());
                h.state_mut().browser.export_status = Some(tr!(
                    preview.exported_path,
                    path = format!("H:/{}result-{cycle}.png", "a-long-directory/".repeat(40))
                ));
                h.run();
                assert_placed_layout(&h, &baseline);
                assert_eq!(placed_camera(&mut h, image_size), camera);
                placed_button_enabled(&h, tr!(common.export_png), true);
            }
        }
    }
}

#[test]
fn vehicle_map_record_labels_format_optional_coordinates_without_debug_wrappers() {
    let (_fixture, scene, source) = map_fixture();
    let mut h = harness(&scene, source, 1.0);
    let entry = h
        .state()
        .browser
        .current_scene()
        .unwrap()
        .entries
        .iter()
        .find(|entry| entry.section == "Units" && entry.kind == "TANK")
        .unwrap();
    let owner = entry.owner;
    let key = entry.key.clone();
    let [x, y] = entry.cell.unwrap();
    let expected = format!("{key} · TANK [{x}, {y}]");
    assert_eq!(
        h.state().browser.vehicle_map_records("tank"),
        vec![(owner, expected)]
    );
    h.state_mut()
        .browser
        .applied_scene
        .as_mut()
        .unwrap()
        .entries
        .iter_mut()
        .find(|entry| entry.owner == owner)
        .unwrap()
        .cell = None;
    let labels = h.state().browser.vehicle_map_records("TANK");
    assert_eq!(labels, vec![(owner, format!("{key} · TANK"))]);
    assert!(
        labels
            .iter()
            .all(|(_, label)| !label.contains("Some") && !label.contains("None"))
    );
}

#[path = "activity_ui_tests.rs"]
mod activity_ui;
