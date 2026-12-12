//! Rules identity regressions use actual encoded GLB/ART and the preview worker.
use super::*;
use ra2_map_assets::preview::model3d::ModelPart;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use serde_json::json;
use vera20k_core::assets::model_file::test_glb::GlbBuilder;

fn fixture() -> Fixture {
    let fixture = Fixture::with_startup_archives();
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[VehicleTypes]\n0=SMALL\n1=LARGE\n2=MISSING\n[SMALL]\nImage=SMALLART\nVoxel=yes\n[LARGE]\nImage=LARGEART\nVoxel=yes\nNoShadow=yes\n[MISSING]\nVoxel=yes\n").unwrap();
    let art=b"[SMALLART]\nVoxel=yes\nModel=shared.glb\nModelSize=256\nModelVoxels=4,8\nTurretOffset=4\n[LARGEART]\nVoxel=yes\nModel=shared.glb\nModelSize=512\nModelVoxels=8,16\nTurretOffset=12\n";
    for name in ["art.ini", "artmd.ini"] {
        std::fs::write(fixture.0.join(name), art).unwrap();
    }
    let mut glb = GlbBuilder::default();
    let positions = glb.floats(&[0., 0., 0., 1., 0., 2., 0., 1., 0.], "VEC3", 3);
    let body_times = glb.floats(&[1., 3.], "SCALAR", 1);
    let body_motion = glb.floats(&[4., 0., 0., 8., 0., 0.], "VEC3", 3);
    let turret_times = glb.floats(&[0.25, 0.5, 2.], "SCALAR", 1);
    let turret_motion = glb.floats(&[0., 2., 0., 0., 4., 0., 0., 6., 0.], "VEC3", 3);
    let bytes=glb.build(json!({"scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{"name":"raw-only","mesh":0,"translation":[10,0,0]},
          {"name":"body","mesh":0},{"name":"turret1","mesh":0},{"name":"barrel1","mesh":0},{"name":"shadow","mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":positions}}]}],
        "animations":[{"name":"body","samplers":[{"input":body_times,"output":body_motion}],"channels":[{"sampler":0,"target":{"node":1,"path":"translation"}}]},
          {"name":"turret1","samplers":[{"input":turret_times,"output":turret_motion}],"channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}]}]}));
    std::fs::write(fixture.0.join("shared.glb"), bytes).unwrap();
    fixture
}

fn browser(fixture: &Fixture, ctx: &egui::Context) -> Browser {
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    assert_eq!(catalog.vehicle_appearances.len(), 2);
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: install.map_resources().cloned(),
        theater: install.theater_name.clone(),
        bundled_ice: false,
        revision: install.revision.id(),
    };
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.preferences.map_source = true;
    browser.source = Some(source.clone());
    browser.set_applied_objects(Some((source, catalog)));
    browser
}

fn finish(browser: &mut Browser, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while browser.request_id.is_some() {
        browser.poll(ctx);
        assert!(Instant::now() < deadline, "vehicle worker timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(browser.error.is_none(), "{:?}", browser.error);
}

#[test]
fn vehicle_rules_shared_glb_reloads_exact_art_size_and_rejects_cross_binding() {
    let fixture = fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&fixture, &ctx);
    browser.select_vehicle("SMALL");
    finish(&mut browser, &ctx);
    assert!(browser.aircraft_view.is_none());
    let old = browser.view3d.as_ref().unwrap().scene.clone();
    let small = old.model.as_ref().unwrap().game.as_ref().unwrap();
    assert_eq!(small.art_section, "SMALLART");
    assert_eq!(small.declaration.size, 256);
    assert_eq!(small.declaration.voxels, Some([4, 8]));
    assert_eq!(small.turret_offset[0], 4);
    assert!(browser.vehicle_model_binding_matches("smallart", "shared.glb"));
    assert!(!browser.vehicle_model_binding_matches("LARGEART", "shared.glb"));
    browser.select_vehicle("LARGE");
    assert!(
        browser.view3d.is_none(),
        "old identity must revoke geometry immediately"
    );
    finish(&mut browser, &ctx);
    let model = browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .model
        .as_ref()
        .unwrap();
    let large = model.game.as_ref().unwrap();
    assert_eq!(large.art_section, "LARGEART");
    assert_eq!(large.declaration.size, 512);
    assert_eq!(large.declaration.voxels, Some([8, 16]));
    assert_eq!(large.turret_offset[0], 12);
    assert_ne!(small.gltf_to_voxels, large.gltf_to_voxels);
    assert!(
        !browser.aircraft_frame_state().1,
        "Rules NoShadow owns only the Game shadow"
    );
    browser.publish_game_model(old);
    assert!(
        browser.error.is_some(),
        "late same-file wrong-ART response must be rejected"
    );
    assert_eq!(
        browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .art_section,
        "LARGEART"
    );
    browser.select_vehicle("SMALL");
    browser.select_vehicle("LARGE");
    finish(&mut browser, &ctx);
    assert_eq!(browser.vehicle_view.as_ref().unwrap().id, "LARGE");
}

#[test]
fn vehicle_parts_raw_return_and_catalog_revocation_are_independent() {
    let fixture = fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&fixture, &ctx);
    browser.select_vehicle("SMALL");
    finish(&mut browser, &ctx);
    let view = browser.view3d.as_mut().unwrap();
    let model = view.scene.model.as_ref().unwrap().clone();
    let game = model.game.as_ref().unwrap();
    let body = game
        .parts
        .iter()
        .position(|p| p.part == ModelPart::Body)
        .unwrap();
    let turret = game
        .parts
        .iter()
        .position(|p| p.part == ModelPart::Turret(1))
        .unwrap();
    assert!(view.active_game().unwrap().ground_enabled);
    assert_eq!(
        (game.parts[body].frame_count, game.parts[turret].frame_count),
        (2, 3)
    );
    let body_instance = game.parts[body].instances.start;
    let body_pose = model
        .game_instance_pose(body_instance, Some(1))
        .unwrap()
        .local_to_voxel;
    let state = view.game.as_mut().unwrap();
    state.frames[body] = Some(1);
    state.frames[turret] = Some(2);
    state.visible[game.parts[turret].instances.start] = false;
    let frames = state.frames.clone();
    let visible = state.visible.clone();
    assert_eq!(
        model
            .game_instance_pose(body_instance, state.frames[body])
            .unwrap()
            .local_to_voxel,
        body_pose
    );
    browser.set_game_model_mode(false);
    assert!(browser.view3d.as_ref().unwrap().active_game().is_none());
    assert_eq!(
        browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .model
            .as_ref()
            .unwrap()
            .instances
            .len(),
        1
    );
    assert!(browser.aircraft_frame_state().0.is_none());
    browser.set_game_model_mode(true);
    let state = browser.view3d.as_ref().unwrap().active_game().unwrap();
    assert_eq!(state.frames, frames);
    assert_eq!(state.visible, visible);
    assert_eq!(browser.vehicle_view.as_ref().unwrap().id, "SMALL");
    browser.options3d.art_section = "LARGEART".into();
    browser.request_game_model();
    assert!(browser.error.is_some());
    assert!(browser.request_id.is_none());
    browser.select_vehicle("SMALL");
    browser.set_applied_objects(None);
    assert!(browser.vehicle_view.is_none());
    assert!(browser.view3d.is_none());
    assert!(browser.request_id.is_none());
    browser.poll(&ctx);
    assert!(browser.view3d.is_none());
}

#[test]
fn vehicle_invalid_selection_revokes_pixels_and_file_mode_drops_identity() {
    let fixture = fixture();
    let ctx = egui::Context::default();
    let mut browser = browser(&fixture, &ctx);
    browser.select_vehicle("SMALL");
    finish(&mut browser, &ctx);
    browser.select_vehicle("MISSING");
    assert!(browser.error.is_some());
    assert!(browser.view3d.is_none());
    browser.select_vehicle("LARGE");
    finish(&mut browser, &ctx);
    browser.set_game_model_mode(false);
    assert!(browser.vehicle_model_shadows());
    browser.open_name("shared.glb".into(), 0);
    finish(&mut browser, &ctx);
    assert!(browser.vehicle_view.is_none());
    assert!(browser.view3d.as_ref().unwrap().game.is_none());
}

#[test]
fn vehicle_map_comparison_uses_exact_published_units_identity_and_returns_to_rules() {
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};
    let fixture = fixture();
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("vehicle.map".into(), "test".into(), bytes).unwrap();
    let mut document = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    document
        .add_record("Units", [20, 20], "Neutral", "SMALL")
        .unwrap();
    document
        .add_record("Units", [21, 20], "Neutral", "LARGE")
        .unwrap();
    document.commit("Vehicle identity fixtures");
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "vehicle.map",
        "test".into(),
        document.snapshot().bytes().unwrap(),
        Instant::now(),
    )
    .unwrap();
    let ctx = egui::Context::default();
    let mut browser = browser(&fixture, &ctx);
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: install.map_resources().cloned(),
        theater: install.theater_name.clone(),
        bundled_ice: false,
        revision: scene.revision.id(),
    };
    browser.source = Some(source.clone());
    browser.followed_map = Some(source.clone());
    // Use the final scene Rules projection, not the install-only Catalog.
    assert_eq!(
        scene
            .catalog
            .vehicle_appearance("SMALL")
            .unwrap()
            .art_section,
        "SMALLART"
    );
    assert_eq!(
        scene
            .catalog
            .vehicle_appearance("LARGE")
            .unwrap()
            .model_size,
        512
    );
    browser.set_applied_objects(Some((source.clone(), scene.catalog.clone())));
    let baseline = scene.source.edit_base.as_ref().unwrap().clone();
    browser.set_applied_scene(Some((source, &scene, baseline.clone())));
    browser.select_vehicle("SMALL");
    finish(&mut browser, &ctx);
    let small = browser.vehicle_map_records("small");
    let large = browser.vehicle_map_records("LARGE");
    assert_eq!(small.len(), 1);
    assert_eq!(large.len(), 1);
    assert_ne!(
        small[0].0, large[0].0,
        "same GLB must not merge Rules map records"
    );
    assert_eq!(baseline.records[&small[0].0].type_id(), "SMALL");
    assert!(browser.open_vehicle_map_record(&ctx, large[0].0).is_err());
    assert!(browser.vehicle_view.is_some());
    // The same production snapshot used by the comparison has real model draws.
    let expected = scene
        .visual
        .object_preview_controlled(small[0].0, &|| false)
        .unwrap();
    assert!(!expected.draws().is_empty());
    browser.open_vehicle_map_record(&ctx, small[0].0).unwrap();
    assert!(browser.placed_view.is_some());
    assert!(browser.vehicle_view.is_none());
    assert!(
        browser.view3d.is_none(),
        "map page must not retain raw/Game geometry"
    );
    browser.return_vehicle_model().unwrap();
    finish(&mut browser, &ctx);
    assert!(browser.placed_view.is_none());
    assert_eq!(browser.vehicle_view.as_ref().unwrap().id, "SMALL");
    assert_eq!(
        browser
            .view3d
            .as_ref()
            .unwrap()
            .scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .art_section,
        "SMALLART"
    );
}
