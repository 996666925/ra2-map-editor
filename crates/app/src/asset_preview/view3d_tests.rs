//! P3 browser regressions. Include this file as a child of `asset_preview::tests`:
//! `#[path = "view3d_tests.rs"] mod view3d_tests;`
//!
//! These tests exercise real fixture decoding plus CPU-side egui interaction and
//! layout without a Renderer3d. The explicitly ignored GPU regression at the end
//! exercises the production export callback through egui-wgpu and PNG completion.
use super::*;

use ra2_map_assets::{
    preview::scene3d::{PartRole3d, Selection3d},
    test_support::Fixture,
};
use ra2_map_render::asset_preview3d::Style3d;
use ra2_map_scene::preview_camera::{Bounds3, Projection};

fn model_fixture() -> Fixture {
    use vera20k_core::assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl};
    let fixture = Fixture::with_startup_archives();
    // The core fixture contains real encoded VXL spans and two real HVA poses.
    // Companions are on by default, so provide all three matching resources.
    for stem in ["p3unit", "p3unittur", "p3unitbarl"] {
        std::fs::write(fixture.0.join(format!("{stem}.vxl")), minimal_test_vxl()).unwrap();
        std::fs::write(fixture.0.join(format!("{stem}.hva")), minimal_test_hva()).unwrap();
    }
    std::fs::write(fixture.0.join("p3rigid.vxl"), minimal_test_vxl()).unwrap();
    std::fs::write(fixture.0.join("broken.hva"), b"not an HVA file").unwrap();
    fixture
}

fn load_model(browser: &mut Browser, ctx: &egui::Context, fixture: &Fixture) {
    use_fixture(browser, fixture);
    browser.open_name("p3unit.vxl".into(), 0);
    finish_preview_request(browser, ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert!(
        browser.view3d.is_some(),
        "worker did not publish a 3D scene"
    );
}

// `submit_selection` is private to the sibling view3d module. Normal reloads
// below go through open_name; preserving an in-flight scene uses the parent's
// request boundary explicitly so this nested tests module needs no visibility
// changes in production code.
fn reload_preserving_scene(browser: &mut Browser) {
    let selection = browser.selection.as_ref().unwrap();
    let action = PreviewAction::Scene3d(Selection3d {
        name: selection.name.clone(),
        palette: selection.palette.clone(),
        attach_companions: browser.options3d.companions,
        bound_voxels: None,
        hva: (!browser.options3d.hva.is_empty()).then(|| browser.options3d.hva.clone()),
        vpl: (!browser.options3d.vpl.is_empty()).then(|| browser.options3d.vpl.clone()),
    });
    browser.submit(action, false, true);
}
fn model_harness(fixture: &Fixture, size: [f32; 2]) -> Harness<'static, UiState> {
    let mut harness = harness(size, 0);
    let ctx = harness.ctx.clone();
    load_model(&mut harness.state_mut().browser, &ctx, fixture);
    assert!(harness.state().browser.renderer3d.is_none());
    harness.run();
    harness
}

fn contains_painted_text(shape: &egui::Shape, needle: &str) -> bool {
    match shape {
        egui::Shape::Text(text) => text.galley.text().contains(needle),
        egui::Shape::Vec(children) => children
            .iter()
            .any(|child| contains_painted_text(child, needle)),
        _ => false,
    }
}

fn paints_text(harness: &Harness<'_, UiState>, needle: &str) -> bool {
    harness
        .output()
        .shapes
        .iter()
        .any(|shape| contains_painted_text(&shape.shape, needle))
}

fn contains_callback(shape: &egui::Shape) -> bool {
    match shape {
        egui::Shape::Callback(_) => true,
        egui::Shape::Vec(children) => children.iter().any(contains_callback),
        _ => false,
    }
}

fn assert_usable_canvas(harness: &Harness<'_, UiState>, size: [f32; 2]) {
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
    let canvas = harness
        .state()
        .browser
        .canvas_rect
        .expect("3D canvas allocation");
    assert!(bounds.contains_rect(canvas), "{size:?}: {canvas:?}");
    assert!(
        canvas.width() >= 300. && canvas.height() >= 110.,
        "{size:?}: {canvas:?}"
    );
}

#[test]
fn real_vxl_worker_replaces_2d_pixels_with_animated_geometry_and_default_companions() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    display(&ctx, &mut browser);
    assert!(
        browser.options3d.companions,
        "same-name companions start enabled"
    );
    use_fixture(&mut browser, &fixture);
    browser.open_name("p3unit.vxl".into(), 1);
    assert!(
        browser.displayed.is_none(),
        "old 2D pixels must disappear at submission"
    );
    assert!(browser.view3d.is_none());
    assert!(browser.request_id.is_some());
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert!(browser.displayed.is_none());
    let view = browser.view3d.as_ref().unwrap();
    assert_eq!(view.scene.name, "p3unit.vxl");
    assert_eq!(view.scene.frame_count, 2);
    assert_eq!(view.frame, 1);
    assert_eq!(browser.manual_index, 1);
    assert_eq!(browser.selection.as_ref().unwrap().index, 1);
    assert_eq!(view.scene.parts.len(), 3);
    assert_eq!(view.scene.voxel_count, 9);
    assert_eq!(view.visible, vec![true; 3]);
    for role in [PartRole3d::Body, PartRole3d::Turret, PartRole3d::Barrel] {
        let part = view
            .scene
            .parts
            .iter()
            .find(|part| part.role == role)
            .unwrap();
        assert!(!part.vertices.is_empty());
        assert!(!part.indices.is_empty());
        assert!(part.bounds.is_some());
        assert_eq!(part.poses.len(), 2);
        assert_ne!(part.poses[0], part.poses[1]);
    }
    for name in [
        "p3unit.vxl",
        "p3unit.hva",
        "p3unittur.vxl",
        "p3unitbarl.vxl",
        "unittem.pal",
    ] {
        assert!(
            view.scene
                .dependencies
                .iter()
                .any(|dependency| dependency.name == name),
            "missing {name}"
        );
    }
    assert!(browser.renderer3d.is_none());
}

#[test]
fn returning_to_a_real_2d_resource_revokes_3d_before_the_worker_finishes() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.playing = true;
    browser.open_name("gi.shp".into(), 0);
    assert!(browser.view3d.is_none());
    assert!(browser.displayed.is_none());
    assert!(!browser.playing);
    assert!(browser.request_id.is_some());
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert!(browser.view3d.is_none());
    let displayed = browser.displayed.as_ref().unwrap();
    assert_eq!(displayed.metadata.kind, AssetKind::Shp);
    assert_eq!(displayed.metadata.name, "gi.shp");
    assert_eq!(displayed.image.indices, [1, 0]);
}

#[test]
fn unsupported_format_notice_cancels_pending_geometry_and_clears_the_old_scene() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    for name in ["p3unit.ogg", "p3unit.vqa", "no-extension"] {
        load_model(&mut browser, &ctx, &fixture);
        let old_scene = browser.view3d.as_ref().unwrap().scene.clone();
        // Reload with preserve=true to keep a committed scene while a real job
        // is outstanding; then revoke both identities with an unsupported name.
        reload_preserving_scene(&mut browser);
        let stale_id = browser.request_id.unwrap();
        let stale_source = browser.source.clone().unwrap();
        browser.playing = true;
        browser.error = Some("old diagnostic".into());
        browser.open_name(name.into(), 0);
        assert!(browser.view3d.is_none());
        assert!(browser.displayed.is_none());
        assert!(browser.selection.is_none());
        assert!(browser.request_id.is_none());
        assert!(!browser.playing);
        assert!(browser.error.is_none());
        let notice = browser
            .notice
            .as_ref()
            .expect("recoverable format notice")
            .clone();
        if let Some(format) = preview::format_for_name(name) {
            assert!(notice.contains(format.label));
        }
        assert!(!browser.accepts(&preview::PreviewResponse {
            id: stale_id,
            source: stale_source,
            catalog: Ok(Arc::new(PreviewCatalog::default())),
            result: Ok(PreviewOutput::Scene3d(old_scene)),
        }));
        browser.poll(&ctx);
        assert!(browser.view3d.is_none());
        assert_eq!(browser.notice.as_deref(), Some(notice.as_str()));
    }
}

#[test]
fn switching_source_cancels_geometry_and_resets_source_specific_hva_override() {
    let old_fixture = model_fixture();
    let next_fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &old_fixture);
    browser.options3d.hva = "p3unit.hva".into();
    reload_preserving_scene(&mut browser);
    let old_id = browser.request_id.unwrap();
    let old_source = browser.source.clone().unwrap();
    let old_scene = browser.view3d.as_ref().unwrap().scene.clone();
    browser.playing = true;
    browser.preferences.name.clear(); // inspect catalog-only mount, not auto-open
    browser.apply_source_mode(next_fixture.0.to_str().unwrap(), None);
    assert!(browser.view3d.is_none());
    assert!(browser.displayed.is_none());
    assert!(browser.selection.is_none());
    assert!(!browser.playing);
    assert_ne!(browser.request_id, Some(old_id));
    assert_eq!(browser.source.as_ref().unwrap().directory, next_fixture.0);
    assert!(!browser.accepts(&preview::PreviewResponse {
        id: old_id,
        source: old_source,
        catalog: Ok(Arc::new(PreviewCatalog::default())),
        result: Ok(PreviewOutput::Scene3d(old_scene)),
    }));
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert!(browser.catalog.is_some());
    assert!(
        browser.view3d.is_none(),
        "a stale scene must not be republished"
    );
    assert!(
        browser.options3d.hva.is_empty(),
        "HVA override must not leak into a different source"
    );
}

#[test]
fn another_model_resets_hva_override_but_case_only_reselection_keeps_it() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.options3d.hva = "p3unit.hva".into();
    browser.open_name("P3UNIT.VXL".into(), 0);
    assert_eq!(browser.options3d.hva, "p3unit.hva");
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    browser.open_name("p3rigid.vxl".into(), 99);
    assert!(browser.options3d.hva.is_empty());
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let view = browser.view3d.as_ref().unwrap();
    assert_eq!(view.scene.frame_count, 1, "missing automatic HVA is rigid");
    assert_eq!(view.scene.parts.len(), 1);
    assert_eq!(view.frame, 0);
    assert_eq!(browser.manual_index, 0);
    assert_eq!(browser.selection.as_ref().unwrap().index, 0);
}

#[test]
fn invalid_explicit_hva_is_recoverable_by_clearing_the_override_and_reloading() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.options3d.hva = "broken.hva".into();
    browser.open_name("p3unit.vxl".into(), 0);
    assert!(browser.view3d.is_none());
    finish_preview_request(&mut browser, &ctx);
    assert!(
        browser.error.is_some(),
        "invalid HVA must not silently become a rigid scene"
    );
    assert!(browser.view3d.is_none());
    assert!(browser.displayed.is_none());
    assert_eq!(browser.selection.as_ref().unwrap().name, "p3unit.vxl");
    browser.options3d.hva.clear();
    browser.open_name("p3unit.vxl".into(), 0);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let view = browser.view3d.as_ref().unwrap();
    assert_eq!(view.scene.frame_count, 2);
    assert!(
        view.scene
            .dependencies
            .iter()
            .any(|dependency| dependency.name == "p3unit.hva")
    );
    assert!(
        !view
            .scene
            .dependencies
            .iter()
            .any(|dependency| dependency.name == "broken.hva")
    );
}

#[test]
fn local_hva_seek_clamps_without_worker_requests_or_replacing_the_scene_arc() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    use_fixture(&mut browser, &fixture);
    browser.open_name("p3unit.vxl".into(), 0);
    let decode_id = browser.request_id.unwrap();
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let scene = browser.view3d.as_ref().unwrap().scene.clone();
    let first_pose = scene.parts[0].poses[0];
    for (requested, expected) in [(1, 1), (usize::MAX, 1), (0, 0)] {
        browser.frame(requested);
        assert!(
            browser.request_id.is_none(),
            "local seek must not submit a worker job"
        );
        let view = browser.view3d.as_ref().unwrap();
        assert_eq!(view.frame, expected);
        assert_eq!(browser.manual_index, expected);
        assert_eq!(browser.selection.as_ref().unwrap().index, expected);
        assert!(Arc::ptr_eq(&scene, &view.scene));
        assert_eq!(scene.parts[0].poses[0], first_pose);
        assert!(browser.displayed.is_none());
    }
    // IDs are monotonic per service: the next explicit request proves no hidden
    // requests were issued by any of the local frame changes above.
    browser.open_name("p3unit.vxl".into(), 0);
    assert_eq!(browser.request_id, Some(decode_id + 1));
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
}

#[test]
fn hva_playback_advances_locally_and_ui_pause_and_hidden_tab_hook_stop_it() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [900., 600.]);
    harness.state_mut().browser.preferences.fps = 1.;
    let scene = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .clone();
    harness.get_by_label(tr!(common.play)).click();
    harness.run();
    assert!(harness.state().browser.playing);
    harness.state_mut().browser.presented_at = Instant::now() - Duration::from_secs(2);
    harness.run();
    assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
    assert!(harness.state().browser.request_id.is_none());
    assert!(Arc::ptr_eq(
        &scene,
        &harness.state().browser.view3d.as_ref().unwrap().scene
    ));
    harness.get_by_label(tr!(common.pause)).click();
    harness.run();
    assert!(!harness.state().browser.playing);
    harness.state_mut().browser.presented_at = Instant::now() - Duration::from_secs(2);
    harness.run();
    assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
    harness.get_by_label(tr!(common.play)).click();
    harness.run();
    assert!(harness.state().browser.playing);
    // EditorApp calls this exact boundary when the browser tab is hidden.
    // This tests that hook's state contract, not the app's tab event routing.
    harness.state_mut().browser.pause();
    harness.state_mut().browser.presented_at = Instant::now() - Duration::from_secs(2);
    harness.run();
    assert!(!harness.state().browser.playing);
    assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
    assert!(Arc::ptr_eq(
        &scene,
        &harness.state().browser.view3d.as_ref().unwrap().scene
    ));
}

#[test]
fn viewport_controls_change_local_style_projection_and_frame_without_worker_reload() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [900., 600.]);
    let scene = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .clone();
    for (label, style) in [
        (tr!(model.unlit), Style3d::Unlit),
        (tr!(model.geometry_normals), Style3d::Normals),
        (tr!(model.studio), Style3d::Studio),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        assert_eq!(
            harness.state().browser.view3d.as_ref().unwrap().style,
            style
        );
    }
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
    harness.get_by_label(tr!(model.perspective)).click();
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
        Projection::Perspective
    );
    harness.get_by_label(tr!(common.next_frame)).click();
    harness.run();
    assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
    harness.get_by_label(tr!(common.previous_frame)).click();
    harness.run();
    assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 0);
    // Secondary overlays are grouped with background/presets. Open the
    // section, then scroll to the real toggle before sending its input.
    harness
        .get_by_label(tr!(model.camera_presets_background))
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label(tr!(model.camera_presets_background))
        .click();
    harness.run();
    harness.get_by_label(tr!(model.ground_grid)).scroll_to_me();
    harness.run();
    harness.get_by_label(tr!(model.ground_grid)).click();
    harness.run();
    assert!(!harness.state().browser.view3d.as_ref().unwrap().grid);
    harness.get_by_label(tr!(model.axes)).scroll_to_me();
    harness.run();
    harness.get_by_label(tr!(model.axes)).click();
    harness.run();
    assert!(!harness.state().browser.view3d.as_ref().unwrap().axes);
    assert!(harness.state().browser.request_id.is_none());
    assert!(Arc::ptr_eq(
        &scene,
        &harness.state().browser.view3d.as_ref().unwrap().scene
    ));
}

#[test]
fn compact_3d_controls_keep_a_canvas_in_both_languages_without_a_gpu_renderer() {
    let fixture = model_fixture();
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let size = [900., 600.];
        let mut harness = model_harness(&fixture, size);
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
        for label in [
            tr!(preview.open_asset),
            tr!(model.unlit),
            tr!(model.geometry_normals),
            tr!(model.perspective),
            tr!(model.orthographic),
            tr!(common.fit_view),
            tr!(model.reset_camera),
            tr!(common.previous_frame),
            tr!(common.next_frame),
            tr!(common.play),
        ] {
            let rect = harness.get_by_label(label).rect();
            assert!(bounds.contains_rect(rect), "{language:?}: {label} {rect:?}");
        }
        assert_usable_canvas(&harness, size);
        assert!(paints_text(
            &harness,
            tr!(model.value_3d_viewport_not_connected_gpu)
        ));
        assert!(
            !harness
                .output()
                .shapes
                .iter()
                .any(|shape| contains_callback(&shape.shape))
        );
        // Expanded metadata and a large error remain in the inspector's scroll
        // area rather than displacing the lower viewport beyond the window.
        harness
            .get_by_label(tr!(model.model_sources_diagnostics))
            .scroll_to_me();
        harness.run();
        harness
            .get_by_label(tr!(model.model_sources_diagnostics))
            .click();
        harness.run();
        harness.state_mut().browser.error = Some("Long 3D decoder diagnostic\n".repeat(30));
        harness.run();
        assert_usable_canvas(&harness, size);
        assert!(harness.state().browser.renderer3d.is_none());
        assert!(paints_text(
            &harness,
            tr!(model.value_3d_viewport_not_connected_gpu)
        ));
        // Playback is outside the diagnostic scroller, so even expanded
        // metadata and multiline errors cannot conceal the actual input hit.
        harness.get_by_label(tr!(common.next_frame)).click();
        harness.run();
        assert_eq!(harness.state().browser.view3d.as_ref().unwrap().frame, 1);
    }
}

#[test]
fn hiding_every_part_paints_an_empty_state_and_restoring_a_part_recovers_the_canvas() {
    let fixture = model_fixture();
    // Real part controls live in the single bounded inspector. Scroll each
    // requested checkbox into its actual hit region before sending the click.
    let mut harness = model_harness(&fixture, [1200., 1000.]);
    let scene = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .clone();
    harness
        .get_by_label(tr!(model.parts_inspection_lighting))
        .click();
    harness.run();
    // The tiny companion fixtures all have a limb called body; disambiguate
    // checkbox nodes with the query-all API rather than altering production names.
    let label = scene.parts[0].name.clone();
    for index in 0..scene.parts.len() {
        harness
            .get_all_by_label(&label)
            .nth(index)
            .unwrap()
            .scroll_to_me();
        harness.run();
        harness.get_all_by_label(&label).nth(index).unwrap().click();
        harness.run();
        assert!(!harness.state().browser.view3d.as_ref().unwrap().visible[index]);
    }
    assert!(
        harness
            .state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .visible
            .iter()
            .all(|visible| !visible)
    );
    assert!(paints_text(&harness, tr!(model.no_visible_geometry_parts)));
    assert!(
        !paints_text(&harness, tr!(model.value_3d_viewport_not_connected_gpu)),
        "empty geometry takes precedence over GPU status"
    );
    assert_usable_canvas(&harness, [1200., 1000.]);
    harness
        .get_all_by_label(&label)
        .next()
        .unwrap()
        .scroll_to_me();
    harness.run();
    harness.get_all_by_label(&label).next().unwrap().click();
    harness.run();
    assert!(harness.state().browser.view3d.as_ref().unwrap().visible[0]);
    assert!(!paints_text(&harness, tr!(model.no_visible_geometry_parts)));
    assert!(paints_text(
        &harness,
        tr!(model.value_3d_viewport_not_connected_gpu)
    ));
    assert!(harness.state().browser.request_id.is_none());
    assert!(Arc::ptr_eq(
        &scene,
        &harness.state().browser.view3d.as_ref().unwrap().scene
    ));
}

#[test]
fn toggling_same_name_companions_reloads_real_geometry_without_retaining_old_parts() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [900., 600.]);
    assert_eq!(
        harness
            .state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .parts
            .len(),
        3
    );
    harness.get_by_label(tr!(model.model_dependencies)).click();
    harness.run();
    for (enabled, expected_parts) in [(false, 1), (true, 3)] {
        harness
            .get_by_label(tr!(model.attach_same_name_turret_barrel))
            .click();
        harness.step();
        assert_eq!(harness.state().browser.options3d.companions, enabled);
        finish_ui_preview_request(&mut harness);
        let browser = &harness.state().browser;
        assert!(browser.error.is_none(), "{:?}", browser.error);
        assert!(browser.displayed.is_none());
        let scene = &browser.view3d.as_ref().unwrap().scene;
        assert_eq!(scene.parts.len(), expected_parts);
        assert_eq!(scene.voxel_count, expected_parts * 3);
        assert_eq!(
            scene
                .parts
                .iter()
                .filter(|part| part.role == PartRole3d::Body)
                .count(),
            1
        );
        assert_eq!(
            browser.view3d.as_ref().unwrap().visible,
            vec![true; expected_parts]
        );
    }
}

#[test]
fn hidden_parts_cancel_pending_export_instead_of_capturing_when_restored() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [1200., 1000.]);
    let destination = fixture.0.join("must-not-export-later.png");
    {
        let browser = &mut harness.state_mut().browser;
        browser.view3d.as_mut().unwrap().visible.fill(false);
        browser.pending_export3d = Some(destination.clone());
        browser.export_status = Some("stale success".into());
    }
    harness.run();
    let browser = &harness.state().browser;
    assert!(browser.pending_export3d.is_none());
    assert!(browser.export_draw3d.is_none());
    assert!(!browser.exporter.busy());
    assert_eq!(
        browser.export_status.as_deref(),
        Some(tr!(model.no_visible_geometry_cannot_export_3d))
    );
    // Status is above the canvas, so it must be painted on the following pass.
    harness.run();
    assert!(paints_text(
        &harness,
        tr!(model.no_visible_geometry_cannot_export_3d)
    ));
    harness.state_mut().browser.view3d.as_mut().unwrap().visible[0] = true;
    harness.run();
    let browser = &harness.state().browser;
    assert!(browser.view3d.as_ref().unwrap().bounds().is_some());
    assert!(
        browser.pending_export3d.is_none(),
        "restoring geometry must not resurrect the request"
    );
    assert!(browser.export_draw3d.is_none());
    assert!(!browser.exporter.busy());
    assert!(!destination.exists());
}

fn checker_tiles(shape: &egui::Shape, canvas: egui::Rect) -> usize {
    match shape {
        egui::Shape::Rect(rect) => usize::from(
            rect.fill == theme::BACKGROUND
                && canvas.contains_rect(rect.rect)
                && rect.rect.width() <= 24.
                && rect.rect.height() <= 24.,
        ),
        egui::Shape::Vec(children) => children
            .iter()
            .map(|shape| checker_tiles(shape, canvas))
            .sum(),
        _ => 0,
    }
}

#[test]
fn background_buttons_switch_dark_light_and_transparent_with_optional_checkerboard() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [1200., 1000.]);
    let scene = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .clone();
    assert_eq!(
        harness.state().browser.view3d.as_ref().unwrap().background,
        [0.055, 0.065, 0.08, 1.]
    );
    harness
        .get_by_label(tr!(model.camera_presets_background))
        .scroll_to_me();
    harness.run();
    harness
        .get_by_label(tr!(model.camera_presets_background))
        .click();
    harness.run();
    for (label, expected) in [
        (tr!(model.light), [0.85, 0.87, 0.9, 1.]),
        (tr!(model.transparent), [0.; 4]),
        (tr!(model.dark), [0.055, 0.065, 0.08, 1.]),
        (tr!(model.transparent), [0.; 4]),
    ] {
        harness.get_by_label(label).click();
        harness.run();
        let browser = &harness.state().browser;
        assert_eq!(browser.view3d.as_ref().unwrap().background, expected);
        assert!(browser.request_id.is_none());
        assert!(Arc::ptr_eq(&scene, &browser.view3d.as_ref().unwrap().scene));
        let canvas = browser.canvas_rect.unwrap();
        let tiles: usize = harness
            .output()
            .shapes
            .iter()
            .map(|s| checker_tiles(&s.shape, canvas))
            .sum();
        assert_eq!(
            tiles > 0,
            expected[3] == 0.,
            "checkerboard belongs only to transparent preview"
        );
    }
    harness.state_mut().browser.preferences.checkerboard = false;
    harness.run();
    let canvas = harness.state().browser.canvas_rect.unwrap();
    assert_eq!(
        harness
            .output()
            .shapes
            .iter()
            .map(|s| checker_tiles(&s.shape, canvas))
            .sum::<usize>(),
        0
    );
    assert_eq!(
        harness.state().browser.view3d.as_ref().unwrap().background,
        [0.; 4]
    );
}

// Independently combine the published per-part ALL-FRAME bounds. Do not call
// View3d's private animation_bounds or use only the current pose for the oracle.
fn published_animation_bounds(view: &view3d::View3d) -> Bounds3 {
    let mut combined: Option<Bounds3> = None;
    for (index, part) in view.scene.parts.iter().enumerate() {
        if !view.visible[index] {
            continue;
        }
        let (min, max) = part
            .animation_bounds
            .expect("fixture must publish all-HVA-frame bounds");
        let bounds = Bounds3::new(min, max)
            .unwrap()
            .transformed(ra2_map_render::asset_preview3d::role_matrix(
                part.role,
                view.turret_yaw.to_radians(),
                view.barrel_pitch.to_radians(),
            ))
            .unwrap();
        combined = Some(combined.map_or(bounds, |old| old.union(bounds).unwrap()));
    }
    combined.expect("at least one visible part")
}

fn transform_point(matrix: [[f32; 4]; 4], point: [f32; 3]) -> [f32; 4] {
    std::array::from_fn(|row| {
        matrix[3][row]
            + (0..3)
                .map(|axis| matrix[axis][row] * point[axis])
                .sum::<f32>()
    })
}

fn assert_animation_fitted(browser: &Browser) {
    let view = browser.view3d.as_ref().unwrap();
    assert!(view.auto_fit);
    let canvas = browser.canvas_rect.unwrap();
    let aspect = canvas.width() / canvas.height();
    let bounds = published_animation_bounds(view);
    let mut expected = view.camera.clone();
    expected.fit(bounds, aspect);
    assert_eq!(
        view.camera, expected,
        "Browser must refit the published animation envelope"
    );
    let vp = view.camera.matrix(aspect, bounds);
    for (index, part) in view.scene.parts.iter().enumerate() {
        if !view.visible[index] {
            continue;
        }
        let (min, max) = part.animation_bounds.unwrap();
        for frame in 0..view.scene.frame_count {
            // Check real decoded vertices, not just the oracle AABB corners.
            let pose = ra2_map_render::asset_preview3d::part_matrix(part, frame, 0., 0.);
            let model = ra2_map_render::asset_preview3d::part_matrix(
                part,
                frame,
                view.turret_yaw.to_radians(),
                view.barrel_pitch.to_radians(),
            );
            for vertex in &part.vertices {
                let local = transform_point(pose, vertex.position);
                for axis in 0..3 {
                    assert!(
                        local[axis] >= min[axis] - 1e-4 && local[axis] <= max[axis] + 1e-4,
                        "published animation bounds miss part {index}, frame {frame}: {local:?}"
                    );
                }
                let world = transform_point(model, vertex.position);
                let clip = transform_point(vp, [world[0], world[1], world[2]]);
                assert!(clip.iter().all(|v| v.is_finite()) && clip[3] > 0.);
                let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
                assert!(
                    ndc[0].abs() <= 1.0001
                        && ndc[1].abs() <= 1.0001
                        && ndc[2] >= -1e-4
                        && ndc[2] <= 1.0001,
                    "animation clipped: part {index}, frame {frame}, {ndc:?}"
                );
            }
        }
    }
}

#[test]
fn frame_switches_keep_camera_stable_and_fit_every_hva_pose_in_both_projections() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [1200., 1000.]);
    for projection in [tr!(model.perspective), tr!(model.orthographic)] {
        harness.get_by_label(projection).click();
        harness.get_by_label(tr!(common.fit_view)).click();
        harness.run();
        assert_animation_fitted(&harness.state().browser);
        let initial = harness
            .state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .camera
            .clone();
        let first_pose_bounds = harness.state().browser.view3d.as_ref().unwrap().bounds();
        harness.get_by_label(tr!(common.next_frame)).click();
        harness.run();
        let browser = &harness.state().browser;
        assert_eq!(browser.view3d.as_ref().unwrap().frame, 1);
        assert_ne!(
            browser.view3d.as_ref().unwrap().bounds(),
            first_pose_bounds,
            "fixture must move so per-frame fitting would make the camera breathe"
        );
        assert_eq!(browser.view3d.as_ref().unwrap().camera, initial);
        assert_animation_fitted(browser);
        harness.get_by_label(tr!(common.previous_frame)).click();
        harness.run();
        assert_eq!(
            harness.state().browser.view3d.as_ref().unwrap().camera,
            initial
        );
        assert_animation_fitted(&harness.state().browser);
    }
}

#[test]
fn auto_fit_refreshes_when_articulation_or_visible_parts_change_without_a_fit_click() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [1200., 1000.]);
    assert_animation_fitted(&harness.state().browser);
    let initial = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .camera
        .clone();
    // Deliberately do not set fit_dirty: the animation-envelope cache key must
    // notice changed articulation, even without an explicit Fit action.
    {
        let view = harness.state_mut().browser.view3d.as_mut().unwrap();
        view.turret_yaw = 63.;
        view.barrel_pitch = 24.;
    }
    harness.run();
    assert_animation_fitted(&harness.state().browser);
    let articulated = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .camera
        .clone();
    assert_ne!(
        articulated, initial,
        "articulated fixture must change its fit envelope"
    );
    harness
        .get_by_label(tr!(model.parts_inspection_lighting))
        .click();
    harness.run();
    let part = &harness.state().browser.view3d.as_ref().unwrap().scene.parts[0];
    let label = part.name.clone();
    for index in [1, 2] {
        harness
            .get_all_by_label(&label)
            .nth(index)
            .unwrap()
            .scroll_to_me();
        harness.run();
        harness.get_all_by_label(&label).nth(index).unwrap().click();
        harness.run();
    }
    assert_eq!(
        harness.state().browser.view3d.as_ref().unwrap().visible,
        [true, false, false]
    );
    assert_animation_fitted(&harness.state().browser);
    assert_ne!(
        harness.state().browser.view3d.as_ref().unwrap().camera,
        articulated
    );
    assert!(harness.state().browser.request_id.is_none());
}

fn browser_input(size: [f32; 2]) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
        ..Default::default()
    }
}

fn show_browser(ui: &mut egui::Ui, browser: &mut Browser, directory: &mut String) {
    let map_source = browser
        .current_objects()
        .map(|objects| objects.source.clone());
    egui::CentralPanel::default()
        .frame(egui::Frame::new())
        .show(ui, |ui| {
            browser.show(ui, directory, map_source);
        });
}

#[test]
fn export_callback_survives_relayout_passes_but_is_released_on_the_next_frame() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(3).unwrap());
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    let mut directory = fixture.0.to_string_lossy().into_owned();
    let mut weak = None;
    let mut frame_number = None;
    let mut passes = 0;
    let output = ctx.run_ui(browser_input([1200., 1000.]), |ui| {
        let frame = ui.ctx().cumulative_frame_nr();
        if passes == 0 {
            let payload: Arc<dyn std::any::Any + Send + Sync> = Arc::new("export-lifetime-probe");
            weak = Some(Arc::downgrade(&payload));
            frame_number = Some(frame);
            browser.export_draw3d = Some((
                frame,
                egui::PaintCallback {
                    rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(10., 10.)),
                    callback: payload,
                },
            ));
        }
        assert_eq!(frame_number, Some(frame));
        show_browser(ui, &mut browser, &mut directory);
        let (stored_frame, callback) = browser
            .export_draw3d
            .as_ref()
            .expect("same-frame show must retain export");
        assert_eq!(*stored_frame, frame);
        assert!(Arc::ptr_eq(
            &callback.callback,
            &weak.as_ref().unwrap().upgrade().unwrap()
        ));
        passes += 1;
        if passes < 3 {
            ui.ctx()
                .request_discard("P3 export same-frame lifetime regression");
        }
    });
    assert_eq!(passes, 3, "must actually exercise repeated egui passes");
    output.drop_without_applying_deltas();
    assert!(weak.as_ref().unwrap().upgrade().is_some());
    ctx.run_ui(browser_input([1200., 1000.]), |ui| {
        assert_ne!(Some(ui.ctx().cumulative_frame_nr()), frame_number);
        show_browser(ui, &mut browser, &mut directory);
        assert!(browser.export_draw3d.is_none());
    })
    .drop_without_applying_deltas();
    assert!(
        weak.unwrap().upgrade().is_none(),
        "no hidden strong reference after next-frame cleanup"
    );
    // No GPU here: this verifies Browser.show ownership, not callback emission
    // or readback. The following ignored test covers those production paths.
}

#[test]
#[ignore = "requires a real GPU adapter; runs production Browser export through a discarded first egui pass"]
fn gpu_export_completes_after_first_pass_is_discarded_and_only_final_pass_is_rendered() {
    gpu_export_final_pass(false, false, false);
}

#[test]
#[ignore = "requires GPU; common GLB pipeline and PNG export survive discarded egui passes"]
fn gpu_glb_export_survives_discarded_layout_pass() {
    gpu_export_final_pass(true, false, false);
}

#[test]
#[ignore = "requires GPU; verifies visible selected-clip fit through the production PNG callback"]
fn gpu_glb_selected_clip_fit_exports_visible_geometry_without_global_envelope_shrink() {
    gpu_export_final_pass(true, true, false);
}

#[test]
#[ignore = "requires GPU; verifies posed Aircraft fit and frozen export through discarded egui passes"]
fn gpu_glb_aircraft_fit_export_keeps_the_frozen_draw_pose() {
    gpu_export_final_pass(true, false, true);
}

fn aircraft_export_fixture() -> Fixture {
    use vera20k_core::assets::model_file::test_glb::GlbBuilder;
    let fixture = model3d_tests::glb_fixture();
    let mut glb = GlbBuilder::default();
    let positions = glb.floats(&[0., 0., 0., 7., 0., 0., 0., 1., 0.5], "VEC3", 3);
    let bytes = glb.build(serde_json::json!({
        "scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"translation":[14.,-3.,5.],"children":[1]},
            {"name":"body","mesh":0,"translation":[2.,1.,-1.]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":positions}}]}]
    }));
    std::fs::write(fixture.0.join("animated.glb"), bytes).unwrap();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        "[AircraftTypes]\n0=FIT\n[FIT]\nImage=FIT\nVoxel=yes\nLocomotor=Fly\nNoShadow=yes\n",
    )
    .unwrap();
    for name in ["art.ini", "artmd.ini"] {
        std::fs::write(
            fixture.0.join(name),
            "[FIT]\nModel=animated.glb\nModelSize=256\nVoxel=yes\n",
        )
        .unwrap();
    }
    fixture
}

fn gpu_export_final_pass(glb: bool, isolated_clips: bool, aircraft: bool) {
    use eframe::egui_wgpu;
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut task = std::task::Context::from_waker(&waker);
    let config = egui_wgpu::WgpuConfiguration::default();
    let mut future = std::pin::pin!(egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        Default::default()
    ));
    let mut state = loop {
        match std::future::Future::poll(future.as_mut(), &mut task) {
            std::task::Poll::Ready(result) => break result.expect("GPU adapter required"),
            std::task::Poll::Pending => std::thread::park(),
        }
    };
    state.target_format = wgpu::TextureFormat::Rgba8Unorm;
    *state.renderer.write() =
        egui_wgpu::Renderer::new(&state.device, state.target_format, Default::default());
    let fixture = if aircraft {
        aircraft_export_fixture()
    } else if isolated_clips {
        model3d_tests::isolated_clips_fixture()
    } else if glb {
        model3d_tests::glb_fixture()
    } else {
        model_fixture()
    };
    let ctx = egui::Context::default();
    ctx.options_mut(|o| o.max_passes = std::num::NonZeroUsize::new(2).unwrap());
    let mut browser = browser(&ctx).with_renderer3d(&state.device, state.target_format);
    assert!(
        browser.renderer3d.is_some(),
        "{:?}",
        browser.renderer3d_error
    );
    if glb {
        model3d_tests::load_glb(&mut browser, &ctx, &fixture);
    } else {
        load_model(&mut browser, &ctx, &fixture);
    }
    if aircraft {
        let install = fixture.install();
        let catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let source = browser.source.clone().unwrap();
        browser.preferences.map_source = true;
        browser.followed_map = Some(source.clone());
        browser.set_applied_objects(Some((source, catalog)));
        browser.enter_aircraft_mode();
        browser.select_aircraft("FIT");
        finish_preview_request(&mut browser, &ctx);
        assert!(browser.error.is_none(), "{:?}", browser.error);
        let pose = &mut browser.aircraft_view.as_mut().unwrap().pose;
        pose.secondary_facing = 16384;
        pose.pitch_degrees = 25.;
        pose.roll_degrees = -20.;
        browser.view3d.as_mut().unwrap().style = Style3d::Game;
    }
    if isolated_clips {
        let view = browser.view3d.as_mut().unwrap();
        view.model_clip = Some(0);
        view.model_seconds = 0.5;
        let model = view.scene.model.as_ref().unwrap();
        for (visible, instance) in view.visible.iter_mut().zip(&model.instances) {
            *visible = instance.node == 0;
        }
        view.auto_fit = true;
    }
    // Disable guides so non-flat PNG evidence must come from model geometry.
    browser.view3d.as_mut().unwrap().grid = false;
    browser.view3d.as_mut().unwrap().axes = false;
    let mut directory = fixture.0.to_string_lossy().into_owned();
    // Settle the normal layout before injecting a capture request.
    for _ in 0..2 {
        ctx.run_ui(browser_input([1200., 1000.]), |ui| {
            show_browser(ui, &mut browser, &mut directory)
        })
        .drop_without_applying_deltas();
    }
    let destination = fixture.0.join("discarded-first-pass.png");
    browser.pending_export3d = Some(destination.clone());
    let mut passes = 0;
    let mut callback_identity = None;
    let mut export_size = [0; 2];
    let mut export_frame = None;
    let mut expected_projected_area = None;
    let mut expected_projected_centroid = None;
    let mut output = ctx.run_ui(browser_input([1200., 1000.]), |ui| {
        // Real layout change between passes; the capture must still describe
        // the original immutable viewport rather than become a different job.
        egui::Panel::top("export-relayout")
            .exact_size(if passes == 0 { 20. } else { 40. })
            .show(ui, |ui| {
                ui.label("export relayout");
            });
        if aircraft && passes == 1 {
            // The live view changes on the discarded-pass retry; the retained
            // export callback must continue to own the first pass's pose.
            let pose = &mut browser.aircraft_view.as_mut().unwrap().pose;
            pose.secondary_facing = 43008;
            pose.pitch_degrees = -35.;
            pose.roll_degrees = 30.;
        }
        show_browser(ui, &mut browser, &mut directory);
        assert!(browser.pending_export3d.is_none());
        assert!(browser.exporter.busy());
        let (frame, draw) = browser
            .export_draw3d
            .as_ref()
            .expect("production export callback");
        assert_eq!(*frame, ui.ctx().cumulative_frame_nr());
        if passes == 0 {
            callback_identity = Some(Arc::downgrade(&draw.callback));
            export_frame = Some(*frame);
            let ppp = ui.ctx().pixels_per_point();
            export_size = [
                (draw.rect.width() * ppp).round() as u32,
                (draw.rect.height() * ppp).round() as u32,
            ];
            if isolated_clips {
                let view = browser.view3d.as_ref().unwrap();
                let scene = view.scene.model.as_ref().unwrap();
                let index = view.visible.iter().position(|visible| *visible).unwrap();
                let instance = &scene.instances[index];
                let raw_world = scene
                    .instance_world_matrix(index, view.model_clip, view.model_seconds)
                    .unwrap();
                let camera = view.camera.matrix(
                    draw.rect.aspect_ratio(),
                    view.model_animation_bounds().unwrap(),
                );
                let positions =
                    &scene.model.meshes[instance.mesh].primitives[instance.primitive].positions;
                let triangle: Vec<_> = positions
                    .iter()
                    .map(|point| {
                        let raw =
                            vera20k_core::assets::model_file::transform_point(&raw_world, *point);
                        let clip = transform_point(camera, [raw[2], raw[0], raw[1]]);
                        [
                            f64::from(clip[0] / clip[3]) * f64::from(export_size[0]) / 2.,
                            f64::from(clip[1] / clip[3]) * f64::from(export_size[1]) / 2.,
                        ]
                    })
                    .collect();
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                expected_projected_area = Some(
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.,
                );
            }
            if aircraft {
                use vera20k_core::assets::model_file::{
                    mul_matrix, transform_point as model_point,
                };
                let view = browser.view3d.as_ref().unwrap();
                let model = view.scene.model.as_ref().unwrap();
                let game = model.game.as_ref().unwrap();
                let pose = browser.aircraft_frame_state().0.unwrap();
                let local = model.game_instance_pose(0, None).unwrap().local_to_voxel;
                let matrix = mul_matrix(
                    &pose.matrices().unwrap().viewport[0].to_cols_array(),
                    &local,
                );
                let fit = view.game_fit_envelope_with_aircraft(Some(pose)).unwrap();
                let vp = view.camera.matrix(draw.rect.aspect_ratio(), fit);
                let source = &game.instances[0];
                let triangle: Vec<_> = model.model.meshes[source.mesh].primitives[source.primitive]
                    .positions
                    .iter()
                    .map(|p| {
                        let clip = transform_point(vp, model_point(&matrix, *p));
                        assert!(clip[3] > 0. && clip[0].abs() < clip[3] && clip[1].abs() < clip[3]);
                        [
                            f64::from(clip[0] / clip[3]) * f64::from(export_size[0]) / 2.,
                            f64::from(clip[1] / clip[3]) * f64::from(export_size[1]) / 2.,
                        ]
                    })
                    .collect();
                let [a, b, c] = [triangle[0], triangle[1], triangle[2]];
                expected_projected_centroid = Some([
                    f64::from(export_size[0]) / 2. + (a[0] + b[0] + c[0]) / 3.,
                    f64::from(export_size[1]) / 2. - (a[1] + b[1] + c[1]) / 3.,
                ]);
                expected_projected_area = Some(
                    ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.,
                );
            }
        } else {
            assert_eq!(Some(*frame), export_frame);
            assert!(Arc::ptr_eq(
                &draw.callback,
                &callback_identity.as_ref().unwrap().upgrade().unwrap()
            ));
            assert_ne!(
                draw.rect,
                browser.canvas_rect.unwrap(),
                "second pass must really change layout"
            );
        }
        passes += 1;
        if passes == 1 {
            ui.ctx()
                .request_discard("discard first production export pass");
        }
    });
    assert_eq!(passes, 2);
    assert!(!destination.exists(), "no GPU work has been submitted yet");
    // Render ONLY the final output; never salvage a discarded pass's shapes.
    let callbacks: Vec<_> = output
        .shapes
        .iter()
        .filter(|s| contains_callback(&s.shape))
        .cloned()
        .collect();
    assert_eq!(callbacks.len(), 1);
    if let egui::Shape::Callback(draw) = &callbacks[0].shape {
        assert!(Arc::ptr_eq(
            &draw.callback,
            &callback_identity.as_ref().unwrap().upgrade().unwrap()
        ));
    } else {
        panic!("expected production callback");
    }
    let jobs = ctx.tessellate(callbacks, output.pixels_per_point);
    output.textures_delta.clear();
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: [1200, 1000],
        pixels_per_point: output.pixels_per_point,
    };
    let mut encoder = state.device.create_command_encoder(&Default::default());
    let commands = state.renderer.write().update_buffers(
        &state.device,
        &state.queue,
        &mut encoder,
        &jobs,
        &screen,
    );
    let target = state.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("P3 export final-pass target"),
        size: wgpu::Extent3d {
            width: 1200,
            height: 1000,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: state.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let color = target.create_view(&Default::default());
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("P3 export final-pass render"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &color,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        state.renderer.read().render(&mut pass, &jobs, &screen);
    }
    state
        .queue
        .submit(commands.into_iter().chain([encoder.finish()]));
    let deadline = Instant::now() + Duration::from_secs(35);
    let result = loop {
        if let Some(result) = browser.exporter.poll() {
            break result;
        }
        assert!(Instant::now() < deadline, "export completion timed out");
        std::thread::sleep(Duration::from_millis(4));
    };
    assert_eq!(
        result.expect("retained callback must finish real PNG export"),
        destination
    );
    assert!(!browser.exporter.busy());
    let png = image::open(&destination)
        .expect("valid PNG from production Exporter")
        .to_rgba8();
    assert_eq!([png.width(), png.height()], export_size);
    let first_pixel = png.get_pixel(0, 0);
    assert!(
        png.pixels().any(|p| p != first_pixel),
        "capture must contain rendered geometry, not just a flat clear"
    );
    if isolated_clips || aircraft {
        let background = png.get_pixel(0, 0);
        let visible_pixels = png.pixels().filter(|pixel| *pixel != background).count();
        let expected_area = expected_projected_area.unwrap();
        assert!(
            expected_area > 100.,
            "selected fit must leave the authored triangle inspectable"
        );
        assert!(
            visible_pixels as f64 >= expected_area * 0.7
                && visible_pixels as f64 <= expected_area * 1.3,
            "visible triangle area mismatch: {visible_pixels} pixels, projected area {expected_area}"
        );
        if let Some(expected) = expected_projected_centroid {
            let mut sum = [0.0; 2];
            for (x, y, _) in png.enumerate_pixels().filter(|(_, _, p)| *p != background) {
                sum[0] += f64::from(x) + 0.5;
                sum[1] += f64::from(y) + 0.5;
            }
            let actual = sum.map(|v| v / visible_pixels as f64);
            assert!(
                (actual[0] - expected[0]).abs() < 2. && (actual[1] - expected[1]).abs() < 2.,
                "frozen Aircraft export centroid {actual:?} differs from first-pass draw {expected:?}"
            );
        }
        if isolated_clips {
            assert!(browser.view3d.as_ref().unwrap().camera.distance < 100.);
        }
    }
    assert!(browser.renderer3d.as_ref().unwrap().last_error().is_none());
    drop(jobs);
    drop(output);
    ctx.run_ui(browser_input([1200., 1000.]), |ui| {
        show_browser(ui, &mut browser, &mut directory);
        assert!(browser.export_draw3d.is_none());
    })
    .drop_without_applying_deltas();
    assert!(callback_identity.unwrap().upgrade().is_none());
}

#[test]
fn horizontal_drag_moves_model_surface_with_pointer_in_vxl_and_glb_views() {
    let fixture = model3d_tests::glb_fixture();
    for glb in [false, true] {
        for projection in [Projection::Perspective, Projection::Orthographic] {
            for dx in [-20., 20.] {
                let mut h = harness([1200., 1000.], 0);
                let ctx = h.ctx.clone();
                if glb {
                    model3d_tests::load_glb(&mut h.state_mut().browser, &ctx, &fixture);
                } else {
                    load_model(&mut h.state_mut().browser, &ctx, &fixture);
                }
                h.state_mut()
                    .browser
                    .view3d
                    .as_mut()
                    .unwrap()
                    .camera
                    .set_projection(projection);
                h.run();
                let browser = &h.state().browser;
                let view = browser.view3d.as_ref().unwrap();
                let initial = view.camera.clone();
                let bounds = view.bounds().unwrap();
                let canvas = browser.canvas_rect.unwrap();
                let aspect = canvas.aspect_ratio();
                // Track a fixed point on the viewer-facing side of the model's
                // bounds. Its projected motion tests what the user sees, rather
                // than repeating the yaw sign used by the input implementation.
                let eye = initial.position();
                let center = bounds.center();
                let surface = std::array::from_fn(|axis| {
                    center[axis]
                        + if eye[axis] >= center[axis] { 0.5 } else { -0.5 }
                            * (bounds.max[axis] - bounds.min[axis])
                });
                let screen_x = |camera: &ra2_map_scene::preview_camera::OrbitCamera| {
                    let clip = transform_point(camera.matrix(aspect, bounds), surface);
                    clip[0] / clip[3]
                };
                let before = screen_x(&initial);
                let start = canvas.center();
                h.hover_at(start);
                h.run();
                h.drag_at(start);
                h.run();
                // Two distinct frames also guard against using cumulative drag
                // distance and reapplying an earlier movement each frame.
                for step in [1., 2.] {
                    h.hover_at(start + egui::vec2(dx * step, 0.));
                    h.run();
                }
                let dragged = h.state().browser.view3d.as_ref().unwrap().camera.clone();
                let motion = screen_x(&dragged) - before;
                assert!(
                    motion * dx > 0.001,
                    "surface must follow horizontal drag: glb={glb}, {projection:?}, dx={dx}, motion={motion}"
                );
                assert_eq!(dragged.pitch, initial.pitch);
                assert_eq!(dragged.target, initial.target);
                assert_eq!(dragged.distance, initial.distance);
                assert!(!h.state().browser.view3d.as_ref().unwrap().auto_fit);
                h.run();
                assert_eq!(h.state().browser.view3d.as_ref().unwrap().camera, dragged);
                h.drop_at(start + egui::vec2(dx * 2., 0.));
                h.run();
                assert_eq!(h.state().browser.view3d.as_ref().unwrap().camera, dragged);
            }
        }
    }
}

#[test]
fn pointer_orbit_pan_wheel_and_dpi_resize_preserve_scene_and_use_sane_zoom_steps() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [1200., 1000.]);
    let scene = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .clone();
    let initial = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .camera
        .clone();
    let center = harness.state().browser.canvas_rect.unwrap().center();
    harness.hover_at(center);
    harness.run();
    harness.drag_at(center);
    harness.run();
    harness.hover_at(center + egui::vec2(40., 20.));
    harness.run();
    harness.drop_at(center + egui::vec2(40., 20.));
    harness.run();
    let orbit = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .camera
        .clone();
    assert!((orbit.yaw - initial.yaw).abs() > 0.1);
    assert!((orbit.distance - initial.distance).abs() < 1e-6);
    assert!(!harness.state().browser.view3d.as_ref().unwrap().auto_fit);
    let center = harness.state().browser.canvas_rect.unwrap().center();
    harness.hover_at(center);
    harness.event(egui::Event::PointerButton {
        pos: center,
        button: egui::PointerButton::Secondary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    harness.hover_at(center + egui::vec2(30., -15.));
    harness.run();
    harness.event(egui::Event::PointerButton {
        pos: center + egui::vec2(30., -15.),
        button: egui::PointerButton::Secondary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    harness.run();
    let pan = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .camera
        .clone();
    assert_ne!(pan.target, orbit.target);
    assert_eq!(pan.yaw, orbit.yaw);
    harness.hover_at(center);
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0., 100.),
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run();
    let zoom = harness
        .state()
        .browser
        .view3d
        .as_ref()
        .unwrap()
        .camera
        .clone();
    let ratio = zoom.distance / pan.distance;
    assert!(
        ratio > 0.5 && ratio < 0.9,
        "100-point wheel should zoom moderately, not vanish: {ratio}"
    );
    harness.set_pixels_per_point(2.);
    harness.run();
    harness.set_size(egui::vec2(900., 600.));
    harness.run();
    assert_usable_canvas(&harness, [900., 600.]);
    assert_eq!(
        harness.state().browser.view3d.as_ref().unwrap().camera,
        zoom,
        "manual camera survives DPI/resize"
    );
    harness.get_by_label(tr!(common.fit_view)).scroll_to_me();
    harness.run();
    harness.get_by_label(tr!(common.fit_view)).click();
    harness.run();
    assert_animation_fitted(&harness.state().browser);
    harness.set_size(egui::vec2(1280., 800.));
    harness.run();
    assert_animation_fitted(&harness.state().browser);
    assert_usable_canvas(&harness, [1280., 800.]);
    assert!(harness.state().browser.request_id.is_none());
    assert!(Arc::ptr_eq(
        &scene,
        &harness.state().browser.view3d.as_ref().unwrap().scene
    ));
}

#[test]
fn native_comparison_cancels_late_worker_pixels_and_keeps_free_camera() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.frame(1);
    let scene = browser.view3d.as_ref().unwrap().scene.clone();
    let camera = browser.view3d.as_ref().unwrap().camera.clone();
    browser.playing = true;
    browser.switch_native3d(true);
    assert!(browser.request_id.is_some());
    assert!(!browser.playing);
    assert!(browser.native3d.enabled);
    browser.switch_native3d(false);
    assert!(browser.request_id.is_none());
    assert!(browser.displayed.is_none());
    // Even a completed response from the cancelled fixed-raster request is stale.
    for _ in 0..5 {
        browser.poll(&ctx);
    }
    assert!(browser.displayed.is_none());
    assert!(Arc::ptr_eq(&scene, &browser.view3d.as_ref().unwrap().scene));
    assert_eq!(browser.view3d.as_ref().unwrap().frame, 1);
    assert_eq!(browser.view3d.as_ref().unwrap().camera, camera);
}

#[test]
fn native_comparison_failure_is_visible_and_resource_switch_revokes_it() {
    let fixture = model_fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.options3d.vpl = "missing-explicit.vpl".into();
    browser.submit_selection(browser.selection.clone().unwrap(), false);
    finish_preview_request(&mut browser, &ctx);
    browser.switch_native3d(true);
    finish_preview_request(&mut browser, &ctx);
    assert!(
        browser
            .error
            .as_ref()
            .is_some_and(|e| e.contains("missing-explicit.vpl")),
        "{:?}",
        browser.error
    );
    assert!(browser.displayed.is_none());
    assert!(browser.native3d.enabled);
    browser.open_name("gi.shp".into(), 0);
    assert!(browser.view3d.is_none());
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(
        browser.displayed.as_ref().unwrap().metadata.kind,
        AssetKind::Shp
    );
}

#[test]
fn native_comparison_controls_remain_available_without_a_gpu_renderer() {
    let fixture = model_fixture();
    let mut harness = model_harness(&fixture, [1100., 760.]);
    harness.state_mut().browser.switch_native3d(true);
    let ctx = harness.ctx.clone();
    finish_preview_request(&mut harness.state_mut().browser, &ctx);
    harness.run();
    assert!(harness.state().browser.renderer3d.is_none());
    assert!(paints_text(&harness, "固定游戏栅格"));
    assert!(paints_text(&harness, "朝向"));
    assert!(paints_text(&harness, "自由三维"));
}

#[test]
fn fixed_native_pixels_preserve_free_pose_and_restore_after_parameter_update() {
    let fixture = model_fixture();
    write_native_vpl(&fixture);
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.frame(1);
    browser.switch_native3d(true);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let displayed = browser.displayed.as_ref().unwrap();
    assert_eq!(displayed.metadata.kind, AssetKind::Vxl);
    assert_eq!(displayed.image.info.offset, [0, 0]);
    assert_eq!(browser.view3d.as_ref().unwrap().frame, 1);
    assert_eq!(browser.selection.as_ref().unwrap().index, 1);
    browser.request_native3d();
    assert!(
        browser.displayed.is_none(),
        "a pending update must hide old pixels"
    );
    browser.switch_native3d(false);
    assert!(!browser.native3d.enabled);
    assert_eq!(browser.view3d.as_ref().unwrap().frame, 1);
    assert!(browser.request_id.is_none());
}

fn write_native_vpl(fixture: &Fixture) {
    // The synthetic geometry fixture also needs valid reverse span ends for
    // the production native painter (the surface reader only uses starts).
    for name in ["p3unit.vxl", "p3unittur.vxl", "p3unitbarl.vxl"] {
        let path = fixture.0.join(name);
        if !path.exists() {
            continue;
        }
        let mut bytes = std::fs::read(&path).unwrap();
        let ends = 32 + 770 + 28 + 16;
        for (i, value) in [6i32, -1, -1, 11].into_iter().enumerate() {
            bytes[ends + i * 4..ends + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        std::fs::write(path, bytes).unwrap();
    }
    let mut vpl = Vec::new();
    for value in [16u32, 31, 1, 0] {
        vpl.extend(value.to_le_bytes());
    }
    vpl.resize(784, 0);
    vpl.extend(0..=255u8);
    std::fs::write(fixture.0.join("voxels.vpl"), vpl).unwrap();
}

#[test]
fn fixed_native_frame_range_uses_primary_not_longer_companion_animation() {
    let fixture = model_fixture();
    write_native_vpl(&fixture);
    let path = fixture.0.join("p3unit.hva");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    bytes.truncate(88);
    std::fs::write(path, bytes).unwrap();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    assert_eq!(browser.view3d.as_ref().unwrap().scene.frame_count, 2);
    browser.frame(1);
    browser.switch_native3d(true);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let metadata = &browser.displayed.as_ref().unwrap().metadata;
    assert_eq!((metadata.index, metadata.count), (0, 1));
    browser.switch_native3d(false);
    assert_eq!(browser.view3d.as_ref().unwrap().frame, 1);
    assert_eq!(browser.selection.as_ref().unwrap().index, 1);
}

#[test]
fn native_primary_survives_broken_companion_scene() {
    let fixture = model_fixture();
    write_native_vpl(&fixture);
    std::fs::write(fixture.0.join("p3unittur.vxl"), b"broken").unwrap();
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    use_fixture(&mut browser, &fixture);
    browser.open_name("p3unit.vxl".into(), 0);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.view3d.is_none());
    assert!(browser.error.is_some());
    browser.switch_native3d(true);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert!(browser.displayed.is_some());
    assert!(browser.native3d.enabled);
    browser.switch_native3d(false);
    assert!(browser.error.is_some(), "restore the free-scene diagnostic");
}

#[test]
fn native_uses_committed_dependencies_until_explicit_reload() {
    let fixture = model_fixture();
    write_native_vpl(&fixture);
    let ctx = egui::Context::default();
    let mut browser = browser(&ctx);
    load_model(&mut browser, &ctx, &fixture);
    browser.options3d.hva = "unsubmitted.hva".into();
    browser.options3d.vpl = "unsubmitted.vpl".into();
    browser.frame(1);
    browser.switch_native3d(true);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    assert_eq!(browser.displayed.as_ref().unwrap().metadata.count, 2);
    browser.switch_native3d(false);
    browser.submit_selection(browser.selection.clone().unwrap(), false);
    finish_preview_request(&mut browser, &ctx);
    assert!(browser.error.is_some());
    browser.switch_native3d(true);
    finish_preview_request(&mut browser, &ctx);
    assert!(
        browser
            .error
            .as_ref()
            .is_some_and(|e| e.contains("unsubmitted"))
    );
    assert!(browser.displayed.is_none());
}

#[path = "model3d_tests.rs"]
mod model3d_tests;
