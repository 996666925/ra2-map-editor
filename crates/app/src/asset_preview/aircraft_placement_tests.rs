use super::*;
use egui_kittest::{
    Harness,
    kittest::{NodeT as _, Queryable as _},
};
use ra2_map_assets::test_support::Fixture;
use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};
use ra2_map_render::asset_preview3d::Style3d;

pub(crate) fn fixture() -> (
    Fixture,
    Arc<ra2_map_scene::map::MapScene>,
    PreviewSource,
    u64,
) {
    fixture_with_parts(&[])
}
fn fixture_with_parts(
    parts: &[&str],
) -> (
    Fixture,
    Arc<ra2_map_scene::map::MapScene>,
    PreviewSource,
    u64,
) {
    fixture_with_parts_and_slope(parts, 0)
}
pub(crate) fn fixture_with_parts_and_slope(
    parts: &[&str],
    slope: u8,
) -> (
    Fixture,
    Arc<ra2_map_scene::map::MapScene>,
    PreviewSource,
    u64,
) {
    let fixture = Fixture::with_startup_archives();
    let path = fixture.0.join("clear01.tem");
    let mut tmp = std::fs::read(&path).unwrap();
    let offset = u32::from_le_bytes(tmp[16..20].try_into().unwrap()) as usize;
    tmp[offset + 42] = slope;
    std::fs::write(path, tmp).unwrap();
    std::fs::write(fixture.0.join("rulesmd.ini"), "[AircraftTypes]\n0=TESTAIR\n[TESTAIR]\nImage=TESTAIR\nVoxel=yes\nLocomotor=Fly\nConsideredAircraft=yes\n").unwrap();
    std::fs::write(
        fixture.0.join("artmd.ini"),
        "[TESTAIR]\nModel=aircraft.glb\nModelSize=32\nVoxel=yes\n",
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("aircraft.glb"),
        vera20k_core::assets::model_file::test_glb::box_model(2., 2., 4., parts),
    )
    .unwrap();
    let (source, _) = SourceMap::parse(
        "placement.map".into(),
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
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "placement.map",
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
    let deadline = Instant::now() + Duration::from_secs(15);
    while browser.request_id.is_some() {
        browser.poll(ctx);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(browser.error.is_none(), "{:?}", browser.error);
}
pub(crate) fn browser(
    scene: Arc<ra2_map_scene::map::MapScene>,
    source: PreviewSource,
    owner: u64,
) -> Browser {
    let ctx = egui::Context::default();
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.source = Some(source.clone());
    browser.followed_map = Some(source.clone());
    browser.set_applied_objects(Some((source.clone(), scene.catalog.clone())));
    browser.set_applied_scene(Some((
        source,
        scene.as_ref(),
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    browser.select_aircraft("TESTAIR");
    finish(&mut browser, &ctx);
    browser.view3d.as_mut().unwrap().style = Style3d::Game;
    browser.aircraft_view.as_mut().unwrap().placement = Some(AircraftPlacement {
        owner,
        height: 0,
        on_bridge: false,
    });
    browser
}
#[test]
fn map_record_anchor_uses_published_terrain_and_clears_on_new_snapshot() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene.clone(), source.clone(), owner);
    b.set_applied_scene(Some((
        source.clone(),
        scene.as_ref(),
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    assert!(
        b.aircraft_view.as_ref().unwrap().placement.is_some(),
        "unchanged published snapshot must retain placement"
    );
    let zero = b.aircraft_placement_sample().unwrap().unwrap();
    assert_eq!(zero.xyz[0..2], [20 * 256 + 128, 20 * 256 + 128]);
    assert_eq!(zero.relative_anchor, [0., 0.]);
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .height = 512;
    let high = b.aircraft_placement_sample().unwrap().unwrap();
    assert_eq!(high.xyz[2] - zero.xyz[2], 512);
    assert_eq!(high.shadow_anchor, zero.shadow_anchor);
    assert_ne!(high.body_anchor, zero.body_anchor);
    assert!(high.relative_anchor[1] > 0.);
    let (pose, shadows) = b.aircraft_frame_state();
    assert!(shadows);
    assert_eq!(pose.unwrap().ground_anchor, high.relative_anchor);
    let mut replacement = scene.as_ref().clone();
    replacement.visual = Arc::new(scene.visual.as_ref().clone());
    b.set_applied_scene(Some((
        source,
        &replacement,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    assert!(b.aircraft_view.as_ref().unwrap().placement.is_none());
}
#[test]
fn frame_bounds_contain_actual_shadow_and_no_shadow_does_not_expand_fit() {
    use glam::{Mat4, Vec3};
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .height = 1024;
    let pose = b.aircraft_frame_state().0.unwrap();
    let view = b.view3d.as_ref().unwrap();
    let body = view.bounds_with_aircraft(Some(pose)).unwrap();
    assert_eq!(
        view.frame_bounds_with_aircraft(Some(pose), false),
        Some(body)
    );
    let all = view.frame_bounds_with_aircraft(Some(pose), true).unwrap();
    assert_ne!(all, body, "distant ground shadow must affect fit");
    let model = view.scene.model.as_ref().unwrap();
    let game = model.game.as_ref().unwrap();
    let mut bottom = f32::INFINITY;
    for (i, instance) in game.instances.iter().enumerate() {
        let local =
            Mat4::from_cols_array(&model.game_instance_pose(i, Some(0)).unwrap().local_to_voxel);
        let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
        for v in &primitive.positions {
            bottom = bottom.min(local.transform_point3(Vec3::from_array(*v)).z);
        }
    }
    let base = ra2_map_voxel::vxl_raster::body_draw_matrix(&Default::default());
    let mut screen = Mat4::from_scale(Vec3::new(0.5, 0.5, 0.));
    screen.w_axis.x = f32::from_bits(0x403ffff1);
    let mut flat = Mat4::from_scale(Vec3::new(1., 1., 0.));
    flat.w_axis.z = bottom;
    let expected = base.inverse()
        * Mat4::from_translation(Vec3::new(pose.ground_anchor[0], -pose.ground_anchor[1], 0.))
        * screen
        * base
        * flat;
    for (i, instance) in game.instances.iter().enumerate() {
        let local =
            Mat4::from_cols_array(&model.game_instance_pose(i, Some(0)).unwrap().local_to_voxel);
        let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
        for index in &primitive.indices {
            let v = (expected * local)
                .transform_point3(Vec3::from_array(primitive.positions[*index as usize]));
            for axis in 0..3 {
                assert!(
                    v[axis] >= all.min[axis] - 0.001 && v[axis] <= all.max[axis] + 0.001,
                    "{v:?} outside {all:?}"
                );
            }
        }
    }
}
#[test]
fn invalid_map_bridge_and_missing_record_fail_closed() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .on_bridge = true;
    assert!(b.aircraft_placement_sample().unwrap().is_err());
    assert_eq!(b.aircraft_frame_state(), (None, false));
    assert!(b.active_aircraft_placement_error().is_some());
    b.view3d.as_mut().unwrap().style = Style3d::Studio;
    assert!(
        b.active_aircraft_placement_error().is_none(),
        "Studio must not apply invalid Game-only context"
    );
    assert!(
        b.view3d
            .as_ref()
            .unwrap()
            .frame_bounds_with_aircraft(None, true)
            .is_some()
    );
    b.aircraft_view
        .as_mut()
        .unwrap()
        .placement
        .as_mut()
        .unwrap()
        .owner = u64::MAX;
    assert!(b.aircraft_placement_sample().unwrap().is_err());
}
#[test]
fn placement_inspector_changes_height_without_unbinding_record() {
    let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
    let (_fixture, scene, source, owner) = fixture();
    let b = browser(scene, source.clone(), owner);
    let mut h = Harness::builder()
        .with_size([900., 700.])
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, b| {
                b.aircraft_placement_inspector(ui);
            },
            b,
        );
    h.run();
    let field = h.get_by_role_and_label(
        egui::accesskit::Role::SpinButton,
        tr!(object_preview.height_above_surface_leptons),
    );
    field.focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("512".into()));
    h.key_press(egui::Key::Enter);
    h.run();
    let p = h.state().aircraft_view.as_ref().unwrap().placement.unwrap();
    assert_eq!(p.owner, owner);
    assert_eq!(p.height, 512);
    assert!(
        h.state()
            .aircraft_placement_sample()
            .unwrap()
            .unwrap()
            .relative_anchor[1]
            > 0.
    );
}

#[test]
fn shadow_only_frame_is_visible_and_no_shadow_or_studio_is_empty() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let (pose, shadows) = b.aircraft_frame_state();
    assert!(shadows);
    let view = b.view3d.as_mut().unwrap();
    view.game.as_mut().unwrap().visible.fill(false);
    assert!(view.bounds_with_aircraft(pose).is_none());
    assert_eq!(
        view.frame_bounds_with_aircraft(pose, true),
        view.game_aircraft_shadow_bounds(pose.unwrap()).unwrap()
    );
    assert!(view.frame_bounds_with_aircraft(pose, true).is_some());
    assert!(view.frame_bounds_with_aircraft(pose, false).is_none());
    view.style = Style3d::Studio;
    assert!(view.frame_bounds_with_aircraft(None, true).is_none());
}

#[test]
fn locomotor_without_shadow_still_inspects_body_and_map_facing() {
    use vera20k_core::rules::locomotor_type::LocomotorKind;
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    for locomotor in [LocomotorKind::Drive, LocomotorKind::Jumpjet] {
        for no_shadow in [false, true] {
            let catalog = &mut b.applied_objects.as_mut().unwrap().catalog;
            let appearance = Arc::make_mut(catalog)
                .aircraft_appearances
                .get_mut("TESTAIR")
                .unwrap();
            appearance.locomotor = locomotor;
            appearance.no_shadow = no_shadow;
            let sample = b.aircraft_placement_sample().unwrap().unwrap();
            assert!(sample.shadow_anchor.is_none());
            assert!(b.active_aircraft_placement_error().is_none());
            let (pose, shadows) = b.aircraft_frame_state();
            assert!(!shadows);
            assert_eq!(pose.unwrap().primary_facing, sample.facing);
            assert!(
                b.view3d
                    .as_ref()
                    .unwrap()
                    .frame_bounds_with_aircraft(pose, shadows)
                    .is_some()
            );
        }
    }
}

#[test]
fn map_placement_panel_reserves_canvas_in_compact_and_hidpi_windows() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let (_fixture, scene, source, owner) = fixture();
        for size in [[800., 600.], [1100., 800.]] {
            for ppp in [1., 2.] {
                let mut b = browser(scene.clone(), source.clone(), owner);
                b.preferences.map_source = true;
                let show_source = source.clone();
                let mut h = Harness::builder()
                    .with_size(size)
                    .with_pixels_per_point(ppp)
                    .with_max_steps(64)
                    .with_accessibility_check(false)
                    .with_context_setup(|ctx| {
                        theme::install(ctx);
                        ctx.add_font_provider(Arc::new(
                            egui_system_font_provider::SystemFontProvider::new(),
                        ));
                    })
                    .build_ui_state(
                        move |ui, b| {
                            egui::Panel::top("placement-editor-header")
                                .exact_size(50.)
                                .show(ui, |ui| {
                                    ui.label("Editor");
                                });
                            egui::CentralPanel::default().show(ui, |ui| {
                                b.show(ui, &mut String::new(), Some(show_source.clone()));
                            });
                        },
                        b,
                    );
                h.run();
                if h.query_by_label(tr!(model.game_lighting)).is_none() {
                    h.get_by_label(tr!(common.preview_settings)).click();
                    h.run();
                }
                let canvas = h.state().canvas_rect.unwrap();
                let top = h.get_by_label(tr!(common.preview_settings)).rect().top();
                assert!(h.ctx.content_rect().contains_rect(canvas));
                assert!(
                    canvas.height() >= (canvas.bottom() - top) * 0.5,
                    "{language:?} {size:?} {ppp}: {canvas:?}"
                );
                let field = h.get_by_role_and_label(
                    egui::accesskit::Role::SpinButton,
                    tr!(object_preview.height_above_surface_leptons),
                );
                field.scroll_to_me();
                h.run();
                let field = h.get_by_role_and_label(
                    egui::accesskit::Role::SpinButton,
                    tr!(object_preview.height_above_surface_leptons),
                );
                assert!(!field.accesskit_node().is_disabled());
                assert!(field.rect().left() >= h.state().canvas_rect.unwrap().right());
                let sample = h.state().aircraft_placement_sample().unwrap().unwrap();
                // Height controls are near the top; verify the lower, wrapped
                // diagnostics themselves can be brought into the bounded view.
                for label in [
                    tr!(
                        object_preview.height_reference_z_surface_ground_z,
                        surface = sample.surface_z,
                        ground = sample.ground_z
                    ),
                    tr!(
                        object_preview.shadow_reference_z_shadow_terrain_slope,
                        shadow = sample.shadow_z.unwrap(),
                        terrain = sample.terrain_slope,
                        slope = sample.slope
                    ),
                    tr!(object_preview.map_facing_locked_body_stays_canvas).to_owned(),
                ] {
                    h.get_by_label(&label).scroll_to_me();
                    h.run();
                    let rect = h.get_by_label(&label).rect();
                    let canvas = h.state().canvas_rect.unwrap();
                    let inspector_top = h.get_by_label(tr!(model.game_lighting)).rect().bottom();
                    assert!(
                        rect.top() >= inspector_top && rect.bottom() <= canvas.bottom(),
                        "diagnostic must be fully visible above canvas: {language:?} {size:?} {ppp}: {label}: {rect:?}, canvas={canvas:?}"
                    );
                    assert!(
                        rect.left() >= canvas.right()
                            && rect.right() <= h.ctx.content_rect().right(),
                        "diagnostic must wrap inside preview width: {label}: {rect:?}, canvas={canvas:?}"
                    );
                    assert!(canvas.height() >= (canvas.bottom() - top) * 0.5);
                }
                assert!(
                    h.state()
                        .aircraft_view
                        .as_ref()
                        .unwrap()
                        .placement
                        .is_some()
                );
            }
        }
    }
}

#[test]
fn aircraft_game_camera_faces_native_shadow_plane_and_reset_preserves_projection() {
    use glam::Vec3;
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let view = b.view3d.as_mut().unwrap();
    let basis = ra2_map_voxel::vxl_raster::body_draw_matrix(&Default::default());
    let expected = Vec3::new(basis.x_axis.z, basis.y_axis.z, basis.z_axis.z).normalize();
    let actual = |view: &view3d::View3d| {
        Vec3::new(
            view.camera.yaw.cos() * view.camera.pitch.cos(),
            view.camera.yaw.sin() * view.camera.pitch.cos(),
            view.camera.pitch.sin(),
        )
    };
    assert!(
        actual(view).dot(expected) > 0.9999,
        "first ART publication must face the native plane"
    );
    view.camera.yaw += 0.5;
    view.camera
        .set_projection(ra2_map_scene::preview_camera::Projection::Orthographic);
    view.aircraft_game_camera();
    assert!(actual(view).dot(expected) > 0.9999);
    assert_eq!(
        view.camera.projection(),
        ra2_map_scene::preview_camera::Projection::Orthographic
    );
}

#[test]
fn aircraft_publication_preserves_refresh_camera_but_reframes_changed_raw_tables() {
    use ra2_map_scene::preview_camera::Projection;
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene.clone(), source.clone(), owner);
    let original = b.view3d.as_ref().unwrap().scene.clone();
    let view = b.view3d.as_mut().unwrap();
    view.camera.yaw = 0.12;
    view.camera.pitch = -0.34;
    view.camera.set_projection(Projection::Orthographic);
    let camera = view.camera.clone();
    b.publish_game_model(original);
    assert_eq!(
        b.view3d.as_ref().unwrap().camera,
        camera,
        "same-table ART refresh must not discard the user's orbit or projection"
    );
    // Decode another published snapshot through an independent worker, not
    // a fabricated Scene3d. Its additional shadow node changes the raw tables.
    let (_next_fixture, next_scene, next_source, next_owner) = fixture_with_parts(&["shadow"]);
    let replacement = browser(next_scene, next_source, next_owner);
    let next = replacement.view3d.as_ref().unwrap().scene.clone();
    assert_ne!(
        b.view3d
            .as_ref()
            .unwrap()
            .scene
            .model
            .as_ref()
            .unwrap()
            .instances
            .len(),
        next.model.as_ref().unwrap().instances.len()
    );
    b.publish_game_model(next);
    let view = b.view3d.as_ref().unwrap();
    let basis = ra2_map_voxel::vxl_raster::body_draw_matrix(&Default::default());
    let expected = glam::Vec3::new(basis.x_axis.z, basis.y_axis.z, basis.z_axis.z).normalize();
    let actual = glam::Vec3::new(
        view.camera.yaw.cos() * view.camera.pitch.cos(),
        view.camera.yaw.sin() * view.camera.pitch.cos(),
        view.camera.pitch.sin(),
    );
    assert!(
        actual.dot(expected) > 0.9999,
        "a new View3d created for changed raw tables must use the Aircraft camera"
    );
    assert!(view.game.is_some());
}

#[test]
fn published_high_tmp_ramps_preserve_height_and_keep_glb_drawable() {
    for slope in 17..=20 {
        let (_fixture, scene, source, owner) = fixture_with_parts_and_slope(&[], slope);
        let b = browser(scene, source, owner);
        let sample = b.aircraft_placement_sample().unwrap().unwrap();
        assert_eq!(sample.terrain_slope, slope);
        assert_eq!(sample.slope, slope);
        let expected = ra2_map_voxel::util::lepton::ground_height_leptons(
            0,
            slope,
            sample.xyz[0],
            sample.xyz[1],
        )
        .unwrap();
        assert_eq!(sample.ground_z, expected);
        assert_eq!(sample.surface_z, expected);
        assert_eq!(sample.shadow_z, Some(expected));
        assert_eq!(sample.deck_z, None);
        let (pose, shadows) = b.aircraft_frame_state();
        let pose = pose.unwrap();
        assert_eq!(pose.ground_slope, slope);
        assert!(
            pose.matrices().is_ok(),
            "valid published slope{slope} must not blank the model"
        );
        assert!(
            b.view3d
                .as_ref()
                .unwrap()
                .frame_bounds_with_aircraft(Some(pose), shadows)
                .is_some()
        );
    }
}

#[test]
#[cfg(feature = "smoke-test")]
fn terrain_native_smoke_requires_real_matching_terrain_instead_of_relabeling_flat_data() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    assert!(
        b.smoke_aircraft_placement_configure("terrain-flat")
            .unwrap()
    );
    for stage in [
        "terrain-ramp",
        "terrain-ramp-high",
        "terrain-bridge-under",
        "terrain-bridge-over",
    ] {
        assert!(
            b.smoke_aircraft_placement_configure(stage).is_err(),
            "{stage} must not fabricate a matching map cell"
        );
    }
    let (_fixture, scene, source, owner) = fixture_with_parts_and_slope(&[], 17);
    let mut b = browser(scene, source, owner);
    assert!(
        b.smoke_aircraft_placement_configure("terrain-ramp-high")
            .unwrap()
    );
    assert_eq!(
        b.aircraft_placement_sample()
            .unwrap()
            .unwrap()
            .terrain_slope,
        17
    );
    assert!(
        b.smoke_aircraft_placement_configure("terrain-ramp")
            .is_err()
    );
}

#[test]
#[ignore = "requires generated installed-TMP terrain maps in RA2_EDITOR_TERRAIN_FIXTURES"]
#[cfg(feature = "smoke-test")]
fn aircraft_installed_terrain_bridge_thresholds_and_high_ramps() {
    use ra2_map_assets::{assets::Install, map_resources::MapResources};
    let directory = std::path::PathBuf::from(
        std::env::var_os("RA2_EDITOR_GAME_DIR").expect("set RA2_EDITOR_GAME_DIR"),
    );
    let paths =
        std::env::var_os("RA2_EDITOR_TERRAIN_FIXTURES").expect("set RA2_EDITOR_TERRAIN_FIXTURES");
    let mut count = 0;
    for path in std::env::split_paths(&paths) {
        count += 1;
        let resources = MapResources::read(&path).unwrap();
        let mut install =
            Install::open_with_resources(&directory, resources.clone(), &|| false).unwrap();
        let scene = ra2_map_scene::map::load_scene(&mut install, path.to_str().unwrap()).unwrap();
        let source = PreviewSource {
            directory: directory.clone(),
            resources,
            theater: scene.source.header.theater.clone(),
            bundled_ice: false,
            revision: scene.revision.id(),
        };
        let ctx = egui::Context::default();
        let mut b = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
        b.source = Some(source.clone());
        b.followed_map = Some(source.clone());
        b.set_applied_objects(Some((source.clone(), scene.catalog.clone())));
        b.set_applied_scene(Some((
            source,
            &scene,
            scene.source.edit_base.as_ref().unwrap().clone(),
        )));
        b.select_aircraft("FITDRONE");
        finish(&mut b, &ctx);
        let mut bridge_owner = None;
        for stage in [
            "terrain-flat",
            "terrain-ramp",
            "terrain-ramp-high",
            "terrain-bridge-under",
            "terrain-bridge-below",
            "terrain-bridge-at",
            "terrain-bridge-above",
            "terrain-bridge-over",
            "terrain-bridge-airborne",
            "terrain-bridge-studio",
        ] {
            assert!(b.smoke_aircraft_placement_configure(stage).unwrap());
            let sample = b.aircraft_placement_sample().unwrap().unwrap();
            let selection = b.aircraft_view.as_ref().unwrap().placement.unwrap();
            if stage.starts_with("terrain-bridge-") {
                assert_eq!(
                    *bridge_owner.get_or_insert(selection.owner),
                    selection.owner,
                    "all threshold stages must use the same eligible bridge record"
                );
                let deck = sample.deck_z.unwrap();
                assert_ne!(
                    deck - sample.ground_z,
                    416,
                    "fixture must distinguish retained anchor deck from local floor+416"
                );
                let expected_body = match stage {
                    "terrain-bridge-under" => sample.ground_z,
                    "terrain-bridge-below" => deck - 1,
                    "terrain-bridge-at" | "terrain-bridge-over" => deck,
                    "terrain-bridge-above" => deck + 1,
                    _ => deck + 512,
                };
                assert_eq!(sample.xyz[2], expected_body, "{stage}");
                let below = matches!(stage, "terrain-bridge-under" | "terrain-bridge-below");
                assert_eq!(
                    sample.shadow_z,
                    Some(if below { sample.ground_z } else { deck }),
                    "{stage}"
                );
            } else {
                let expected_slope = match stage {
                    "terrain-ramp" => 1..=4,
                    "terrain-ramp-high" => 17..=20,
                    _ => 0..=0,
                };
                assert!(expected_slope.contains(&sample.terrain_slope));
                assert_eq!(sample.slope, sample.terrain_slope);
            }
            let (pose, shadows) = b.aircraft_frame_state();
            if stage.ends_with("studio") {
                assert!(pose.is_none());
            } else {
                assert!(shadows);
                let pose = pose.unwrap();
                assert!(pose.matrices().is_ok());
                assert!(
                    b.view3d
                        .as_ref()
                        .unwrap()
                        .frame_bounds_with_aircraft(Some(pose), true)
                        .is_some()
                );
            }
        }
    }
    assert!(count > 0, "no installed terrain fixtures supplied");
}

#[test]
fn native_context_identity_tracks_pose_visibility_remap_and_map_publication() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene.clone(), source.clone(), owner);
    let key = b.native_context_key().expect("valid map aircraft");
    b.view3d.as_mut().unwrap().camera.yaw += 0.5;
    assert_eq!(
        b.native_context_key().unwrap(),
        key,
        "orbit is not native projection state"
    );
    b.aircraft_view.as_mut().unwrap().pose.pitch_degrees = 12.;
    assert_ne!(b.native_context_key().unwrap(), key);
    b.aircraft_view.as_mut().unwrap().pose.pitch_degrees = 0.;
    assert_eq!(b.native_context_key().unwrap(), key);
    b.view3d.as_mut().unwrap().game.as_mut().unwrap().visible[0] = false;
    assert_ne!(b.native_context_key().unwrap(), key);
    b.view3d.as_mut().unwrap().game.as_mut().unwrap().visible[0] = true;
    b.view3d.as_mut().unwrap().remap_enabled = true;
    assert_ne!(b.native_context_key().unwrap(), key);
    b.view3d.as_mut().unwrap().style = Style3d::Studio;
    assert!(
        b.native_context_key().is_none(),
        "Studio has no native map capture"
    );
    b.view3d.as_mut().unwrap().style = Style3d::Game;
    let mut replacement = scene.as_ref().clone();
    replacement.visual = Arc::new(scene.visual.as_ref().clone());
    b.set_applied_scene(Some((
        source,
        &replacement,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    assert!(
        b.native_context_key().is_none(),
        "map publication revokes placement and capture"
    );
}
