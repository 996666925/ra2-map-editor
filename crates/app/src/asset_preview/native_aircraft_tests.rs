use super::*;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};
use vera20k_core::assets::{hva_file::minimal_test_hva, vxl_file::minimal_test_vxl};

fn fixture() -> (
    Fixture,
    Arc<ra2_map_scene::map::MapScene>,
    PreviewSource,
    u64,
) {
    fixture_with_rocket_no_shadow(false)
}
fn fixture_with_rocket_no_shadow(
    no_shadow: bool,
) -> (
    Fixture,
    Arc<ra2_map_scene::map::MapScene>,
    PreviewSource,
    u64,
) {
    let fixture = Fixture::with_startup_archives();
    let mut vxl = minimal_test_vxl();
    let ends = 32 + 770 + 28 + 16;
    for (i, value) in [6i32, -1, -1, 11].into_iter().enumerate() {
        vxl[ends + i * 4..ends + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    std::fs::write(fixture.0.join("testair.vxl"), vxl).unwrap();
    std::fs::write(fixture.0.join("testair.hva"), minimal_test_hva()).unwrap();
    let mut vpl = Vec::new();
    for n in [16u32, 31, 1, 0] {
        vpl.extend(n.to_le_bytes());
    }
    vpl.resize(784, 0);
    vpl.extend(0..=255u8);
    std::fs::write(fixture.0.join("voxels.vpl"), vpl).unwrap();
    let locomotor = if no_shadow { "Rocket" } else { "Fly" };
    std::fs::write(fixture.0.join("rulesmd.ini"), format!("[AircraftTypes]\n0=TESTAIR\n1=ROCKET\n[TESTAIR]\nImage=TESTAIR\nVoxel=yes\nLocomotor={locomotor}\nNoShadow={no_shadow}\n[ROCKET]\nImage=TESTAIR\nVoxel=yes\nLocomotor=Rocket\n")).unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        "[TESTAIR]\nVoxel=yes\nUseBuffer=yes\nShadowIndex=0\n",
    )
    .unwrap();
    let (source, _) = SourceMap::parse(
        "vxl-aircraft.map".into(),
        "test".into(),
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    )
    .unwrap();
    let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    doc.add_record("Aircraft", [20, 20], "Neutral", "TESTAIR")
        .unwrap();
    doc.commit("aircraft");
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "vxl-aircraft.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    let owner = *scene
        .source
        .edit_base
        .as_ref()
        .unwrap()
        .records
        .iter()
        .find(|(_, r)| r.section == "Aircraft")
        .unwrap()
        .0;
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: scene.revision.id(),
    };
    (fixture, Arc::new(scene), source, owner)
}
fn finish(browser: &mut Browser, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while browser.request_id.is_some() {
        browser.poll(ctx);
        assert!(Instant::now() < deadline, "native worker timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}
fn browser(
    scene: &Arc<ra2_map_scene::map::MapScene>,
    source: &PreviewSource,
    ctx: &egui::Context,
) -> Browser {
    let mut b = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    b.source = Some(source.clone());
    b.followed_map = Some(source.clone());
    b.set_applied_objects(Some((source.clone(), scene.catalog.clone())));
    b.set_applied_scene(Some((
        source.clone(),
        scene,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    b.select_aircraft("TESTAIR");
    finish(&mut b, ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    b
}
#[test]
fn rules_aircraft_native_request_retains_binding_pose_and_engine_options() {
    let (_fixture, scene, source, _) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    {
        let v = b.aircraft_view.as_mut().unwrap();
        v.pose.primary_facing = 0x1000;
        v.pose.secondary_facing = 0xa000;
        v.pose.pitch_degrees = 20.;
        v.pose.roll_degrees = -15.;
    }
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    let key = b.native_aircraft_request().unwrap();
    let pose = key.request.aircraft.unwrap();
    assert_eq!(pose.kind, AircraftRasterKind3d::Fly);
    assert_eq!(pose.primary_facing, 0x1000);
    assert_eq!(pose.secondary_facing, 0xa000);
    assert_eq!(pose.pitch_radians, 20f32.to_radians());
    assert!(key.request.use_buffer);
    assert!(key.request.selection.bound_voxels.is_some());
    assert!(!key.request.selection.attach_companions);
    assert!(
        b.displayed
            .as_ref()
            .unwrap()
            .metadata
            .view_note
            .contains("飞机静态姿态")
    );
    b.native3d.shadow = true;
    b.request_native3d();
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(
        b.native_aircraft_request()
            .unwrap()
            .request
            .aircraft
            .unwrap()
            .shadow_only
    );
}
#[test]
fn native_aircraft_map_changes_revoke_pages_and_raw_mode_restores_independence() {
    let (_fixture, scene, source, owner) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    b.aircraft_view.as_mut().unwrap().placement = Some(AircraftPlacement {
        owner,
        height: 512,
        on_bridge: false,
    });
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    let old = b.native3d.aircraft_key.clone().unwrap();
    let image = Arc::downgrade(&b.displayed.as_ref().unwrap().image);
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .height = 1024;
    b.sync_native_aircraft_request();
    assert!(b.request_id.is_some());
    assert!(b.displayed.is_none());
    assert!(image.upgrade().is_none());
    assert_ne!(b.native3d.aircraft_key.as_ref(), Some(&old));
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    b.native3d.aircraft = false;
    b.request_native3d();
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(b.native3d.aircraft_key.is_none());
    assert!(
        b.displayed
            .as_ref()
            .unwrap()
            .metadata
            .view_note
            .contains("仅显示主部件")
    );
    b.switch_native3d(false);
    assert!(b.displayed.is_none());
    assert!(b.view3d.is_some());
}
#[test]
fn native_aircraft_rules_switch_and_invalid_pose_do_not_keep_old_pixels() {
    let (_fixture, scene, source, _) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    b.aircraft_view.as_mut().unwrap().pose.pitch_degrees = f32::NAN;
    b.sync_native_aircraft_request();
    assert!(b.displayed.is_none());
    assert!(b.request_id.is_none());
    assert!(b.error.is_some());
    b.aircraft_view.as_mut().unwrap().pose.pitch_degrees = 10.;
    b.request_native3d();
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    b.select_aircraft("ROCKET");
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    let key = b.native_aircraft_request().unwrap();
    assert_eq!(
        key.request.aircraft.unwrap().kind,
        AircraftRasterKind3d::Rocket
    );
    assert!(
        !key.request.use_buffer,
        "Rocket shares Image=TESTAIR but has no exact UseBuffer entry"
    );
}

#[test]
fn native_aircraft_cancel_stays_cancelled_and_explicit_retry_recovers() {
    let (_fixture, scene, source, _) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    b.switch_native3d(true);
    assert!(b.request_id.is_some());
    b.cancel_native3d();
    assert!(b.request_id.is_none());
    assert!(b.displayed.is_none());
    assert!(b.native3d.aircraft_key.is_none());
    b.aircraft_view.as_mut().unwrap().pose.secondary_facing = 12345;
    b.poll(&ctx);
    b.sync_native_aircraft_request();
    assert!(
        b.request_id.is_none(),
        "poll must not restart a cancelled page"
    );
    assert!(
        b.displayed.is_none(),
        "obsolete response must not restore old pixels"
    );
    b.request_native3d();
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(b.displayed.is_some());
    assert_eq!(
        b.native_aircraft_request()
            .unwrap()
            .request
            .aircraft
            .unwrap()
            .secondary_facing,
        12345
    );
}

#[test]
fn native_aircraft_unsupported_shadow_slope_is_empty_and_body_recovers() {
    let (_fixture, scene, source, _) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    b.native3d.shadow = true;
    b.aircraft_view.as_mut().unwrap().pose.ground_slope = 17;
    b.request_native3d();
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(b.displayed.as_ref().unwrap().metadata.empty);
    b.native3d.shadow = false;
    b.request_native3d();
    finish(&mut b, &ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(!b.displayed.as_ref().unwrap().metadata.empty);
}

#[test]
fn native_aircraft_controls_scroll_without_consuming_canvas_at_both_dpis() {
    use egui_kittest::{
        Harness,
        kittest::{NodeT as _, Queryable as _},
    };
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (_fixture, scene, source, _) = fixture();
        for size in [[420., 360.], [760., 600.]] {
            for ppp in [1., 2.] {
                let mut h = Harness::builder()
                    .with_size(size)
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
                        |ui, b: &mut Browser| {
                            if b.native3d.enabled {
                                b.native3d(ui);
                            }
                        },
                        Browser::new(egui::Context::default(), None, &AssetSelection::default())
                            .unwrap(),
                    );
                let ctx = h.ctx.clone();
                *h.state_mut() = browser(&scene, &source, &ctx);
                h.state_mut().switch_native3d(true);
                finish(h.state_mut(), &ctx);
                h.run();
                if h.query_by_label(tr!(common.primary_facing)).is_none() {
                    h.get_by_label(tr!(common.preview_settings)).click();
                    h.run();
                }
                for label in [
                    tr!(common.primary_facing),
                    tr!(common.secondary_facing),
                    tr!(common.body_pitch_degrees),
                    tr!(common.body_roll_degrees),
                    tr!(model.shadow_ground_slope),
                    tr!(model.hva_frame),
                ] {
                    let control = h.get_by_role_and_label(egui::accesskit::Role::SpinButton, label);
                    assert!(
                        control.accesskit_node().labelled_by().next().is_some(),
                        "{label}"
                    );
                    control.scroll_to_me();
                    h.run();
                    let rect = h
                        .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                        .rect();
                    let canvas = h.state().canvas_rect.unwrap();
                    assert!(
                        h.ctx.content_rect().contains_rect(rect),
                        "{size:?}/{ppp}: {label} {rect:?}"
                    );
                    assert!(rect.left() >= canvas.right(), "{label} overlaps canvas");
                    assert!(
                        canvas.height() >= size[1] * 0.50,
                        "canvas too small: {canvas:?}"
                    );
                }
                h.get_by_label(tr!(model.native_shadow_page)).scroll_to_me();
                h.run();
                h.get_by_label(tr!(model.native_shadow_page)).click();
                h.run_steps(2);
                finish(h.state_mut(), &ctx);
                h.run();
                assert!(h.state().native3d.shadow);
                assert!(h.state().error.is_none(), "{:?}", h.state().error);
                assert!(h.state().canvas_rect.unwrap().height() >= size[1] * 0.50);
            }
        }
    }
}

#[test]
fn native_aircraft_missing_dependency_snapshot_revokes_displayed_pixels() {
    let (_fixture, scene, source, _) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    let old = Arc::downgrade(&b.displayed.as_ref().unwrap().image);
    b.selection3d = None;
    b.sync_native_aircraft_request();
    assert!(b.error.is_some());
    assert!(b.displayed.is_none());
    assert!(b.request_id.is_none());
    assert!(b.native3d.aircraft_key.is_none());
    assert!(old.upgrade().is_none());
}

fn bind_context(b: &mut Browser, ctx: &egui::Context, owner: u64) {
    b.switch_native3d(true);
    b.aircraft_view.as_mut().unwrap().placement = Some(AircraftPlacement {
        owner,
        height: 160,
        on_bridge: false,
    });
    b.request_native3d();
    finish(b, ctx);
    assert!(b.error.is_none(), "{:?}", b.error);
    assert!(b.native_context_key().is_some());
}

fn finish_context(b: &mut Browser, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while b.native_context_pixels().is_none() {
        b.poll_native_context(ctx);
        assert!(
            Instant::now() < deadline,
            "VXL context timed out: {:?}",
            b.native_context_key()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn native_aircraft_vxl_context_uses_cpu_pages_and_published_map_without_gpu() {
    let (_fixture, scene, source, owner) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    bind_context(&mut b, &ctx, owner);
    assert!(b.renderer3d.is_none() && b.context_gpu.is_none());
    b.start_native_context(&ctx);
    finish_context(&mut b, &ctx);
    let image = b.native_context_pixels().unwrap();
    assert_eq!([image.info.width, image.info.height], [640, 400]);
    let sample = b.aircraft_placement_sample().unwrap().unwrap();
    let bounds = egui::Rect::from_center_size(
        egui::pos2(sample.body_anchor[0], sample.body_anchor[1]),
        egui::vec2(640., 400.),
    );
    let bounds = egui::Rect::from_min_max(bounds.min.floor(), bounds.max.ceil());
    let background = scene
        .visual
        .aircraft_context_controlled(owner, bounds, &|| false)
        .unwrap()
        .raster_controlled(None, None, Default::default(), &|| false)
        .unwrap();
    assert_eq!(background.size, [image.info.width, image.info.height]);
    assert_ne!(
        background.rgba, image.rgba,
        "native VXL body/shadow was not inserted"
    );
}

#[test]
fn native_aircraft_vxl_context_key_tracks_inputs_but_not_the_page_tab() {
    let (_fixture, scene, source, owner) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    bind_context(&mut b, &ctx, owner);
    let original = b.native_context_key().unwrap();
    b.native3d.shadow = true;
    assert_eq!(b.native_context_key().unwrap(), original);
    b.native3d.remap_enabled = true;
    assert_ne!(b.native_context_key().unwrap(), original);
    b.native3d.remap_enabled = false;
    b.aircraft_view.as_mut().unwrap().pose.pitch_degrees = 10.;
    assert_ne!(b.native_context_key().unwrap(), original);
    b.aircraft_view.as_mut().unwrap().pose.pitch_degrees = 0.;
    b.native3d.frame = 1;
    assert_ne!(b.native_context_key().unwrap(), original);
    b.native3d.frame = 0;
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .height += 1;
    assert_ne!(b.native_context_key().unwrap(), original);
    b.aircraft_view.as_mut().unwrap().placement = None;
    assert!(b.native_context_key().is_none());
}

#[test]
fn native_aircraft_vxl_context_revokes_changed_map_input_and_cancel_does_not_retry() {
    let (_fixture, scene, source, owner) = fixture();
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    bind_context(&mut b, &ctx, owner);
    b.start_native_context(&ctx);
    finish_context(&mut b, &ctx);
    let old = Arc::downgrade(b.native_context_pixels().unwrap());
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .height += 50;
    b.poll_native_context(&ctx);
    assert!(b.native_context_pixels().is_none());
    assert!(old.upgrade().is_none());
    b.start_native_context(&ctx);
    b.clear_native_context();
    for _ in 0..4 {
        b.poll_native_context(&ctx);
    }
    assert!(b.native_context_pixels().is_none());
    b.start_native_context(&ctx);
    finish_context(&mut b, &ctx);
    assert!(b.native_context_pixels().is_some());
    b.aircraft_view.as_mut().unwrap().placement = None;
    b.poll_native_context(&ctx);
    assert!(b.native_context_pixels().is_none());
}

#[test]
fn native_aircraft_context_mode_navigation_is_unique_in_the_complete_3d_page() {
    use egui_kittest::{Harness, kittest::Queryable as _};
    let (_fixture, scene, source, owner) = fixture();
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for ppp in [1., 2.] {
            let mut h = Harness::builder()
                .with_size([760., 600.])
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
                    |ui, b: &mut Browser| b.preview3d(ui),
                    Browser::new(egui::Context::default(), None, &AssetSelection::default())
                        .unwrap(),
                );
            let ctx = h.ctx.clone();
            *h.state_mut() = browser(&scene, &source, &ctx);
            bind_context(h.state_mut(), &ctx, owner);
            h.run();
            for label in [
                tr!(model.native_body_shadow_pages),
                tr!(model.map_occlusion_snapshot),
            ] {
                assert_eq!(
                    h.get_all_by_label(label).count(),
                    1,
                    "duplicate navigation: {label}"
                );
                assert!(
                    h.ctx
                        .content_rect()
                        .contains_rect(h.get_by_label(label).rect())
                );
            }
            h.get_by_label(tr!(model.map_occlusion_snapshot)).click();
            h.run_steps(2);
            finish_context(h.state_mut(), &ctx);
            h.run();
            assert!(h.state().native_context.enabled);
            assert_eq!(
                h.get_all_by_label(tr!(model.map_occlusion_snapshot))
                    .count(),
                1
            );
            assert!(h.state().native_context_pixels().is_some());
            h.get_by_label(tr!(model.native_body_shadow_pages)).click();
            h.run();
            assert!(!h.state().native_context.enabled);
            assert!(h.state().displayed.is_some());
            assert!(h.state().canvas_rect.unwrap().height() >= 250.);
        }
    }
}

#[test]
fn rocket_no_shadow_pages_compose_into_map_context_without_gpu_at_multiple_heights() {
    let (_fixture, scene, source, owner) = fixture_with_rocket_no_shadow(true);
    let ctx = egui::Context::default();
    let mut b = browser(&scene, &source, &ctx);
    b.switch_native3d(true);
    finish(&mut b, &ctx);
    assert!(b.context_gpu.is_none() && b.renderer3d.is_none());
    let mut previous_top = f32::INFINITY;
    for height in [0, 416, 928] {
        b.aircraft_view.as_mut().unwrap().placement = Some(AircraftPlacement {
            owner,
            height,
            on_bridge: false,
        });
        b.request_native3d();
        finish(&mut b, &ctx);
        assert!(b.error.is_none(), "{:?}", b.error);
        let request = b.native_aircraft_request().unwrap().request;
        let pose = request.aircraft.unwrap();
        assert_eq!(
            pose.kind,
            ra2_map_assets::preview::scene3d::AircraftRasterKind3d::Rocket
        );
        assert!(pose.no_shadow);
        let pages = ra2_map_assets::preview::scene3d::load_aircraft_raster_pages(
            &source,
            &request,
            ra2_map_assets::preview::PreviewLimits::default(),
            &|| false,
        )
        .unwrap();
        assert!(!pages.body.metadata.empty);
        assert!(pages.shadow.metadata.empty);
        assert_eq!(pages.shadow.canvas, [1, 1]);
        assert!(
            pages
                .shadow
                .image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[3] == 0)
        );
        b.native_context.enabled = true;
        b.start_native_context(&ctx);
        let deadline = Instant::now() + Duration::from_secs(10);
        while b.native_context_pixels().is_none() {
            b.poll_native_context(&ctx);
            assert!(Instant::now() < deadline, "NoShadow context timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        let image = b.native_context_pixels().unwrap();
        assert!(image.rgba.as_chunks::<4>().0.iter().any(|p| p[3] != 0));
        let top = b.aircraft_placement_sample().unwrap().unwrap().body_anchor[1];
        assert!(top < previous_top);
        previous_top = top;
        assert!(b.context_gpu.is_none() && b.renderer3d.is_none());
    }
}
