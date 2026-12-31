//! Synthetic mounted ART/GLB fixtures exercise the Browser worker boundary.
use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};
use ra2_map_assets::test_support::Fixture;
use serde_json::json;
use vera20k_core::assets::model_file::test_glb::GlbBuilder;

fn fixture() -> Fixture {
    let fixture = Fixture::with_startup_archives();
    let mut glb = GlbBuilder::default();
    let positions = glb.floats(&[0., 0., 0., 1., 0., 2., 0., 1., 0.], "VEC3", 3);
    let body_times = glb.floats(&[1., 3.], "SCALAR", 1);
    let body_motion = glb.floats(&[4., 0., 0., 8., 0., 0.], "VEC3", 3);
    let turret_times = glb.floats(&[0.25, 0.5, 2.], "SCALAR", 1);
    let turret_motion = glb.floats(&[0., 2., 0., 0., 4., 0., 0., 6., 0.], "VEC3", 3);
    let bytes = glb.build(json!({
        "scene": 0, "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "raw-only", "mesh": 0, "translation": [10, 0, 0]},
            {"name": "body", "mesh": 0},
            {"name": "turret1", "mesh": 0},
            {"name": "barrel1", "mesh": 0},
            {"name": "shadow", "mesh": 0}
        ],
        "meshes": [{"primitives": [{"attributes": {"POSITION": positions}}]}],
        "animations": [
            {"name": "body", "samplers": [{"input": body_times, "output": body_motion}],
                "channels": [{"sampler": 0, "target": {"node": 1, "path": "translation"}}]},
            {"name": "turret1", "samplers": [{"input": turret_times, "output": turret_motion}],
                "channels": [{"sampler": 0, "target": {"node": 2, "path": "translation"}}]}
        ]
    }));
    let art = b"[Demo]\nModel=vehicle.glb\nModelSize=256\nModelVoxels=4,8\n\
                [Wrong]\nModel=other.glb\nModelSize=256\n";
    std::fs::write(fixture.0.join("vehicle.glb"), &bytes).unwrap();
    std::fs::write(fixture.0.join("other.glb"), bytes).unwrap();
    for name in ["art.ini", "artmd.ini"] {
        std::fs::write(fixture.0.join(name), art).unwrap();
    }
    fixture
}

fn finish(browser: &mut Browser, ctx: &egui::Context) {
    let until = Instant::now() + Duration::from_secs(15);
    while browser.request_id.is_some() {
        browser.poll(ctx);
        assert!(Instant::now() < until, "preview worker timed out");
        if browser.request_id.is_some() {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn open_raw(fixture: &Fixture, ctx: &egui::Context) -> Browser {
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.preferences.map_source = false;
    browser.source = Some(PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    });
    browser.open_name("vehicle.glb".into(), 0);
    finish(&mut browser, ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    browser
}

fn click_control(harness: &mut Harness<'_, Browser>, label: &str) {
    harness.get_by_label(label).scroll_to_me();
    harness.run();
    harness.get_by_label(label).click();
    harness.run_steps(1);
    let ctx = harness.ctx.clone();
    finish(harness.state_mut(), &ctx);
    harness.run();
}

#[test]
fn ground_slope_controls_choose_native_transition_ticks_and_settle() {
    let mut harness = Harness::builder()
        .with_size([520., 260.])
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(slope_ui, ModelGroundSlope3d::Stable(4));
    let combo = egui::accesskit::Role::ComboBox;
    harness
        .get_by_role_and_label(combo, tr!(model.slope_phase))
        .click();
    harness.run();
    harness.get_by_label("1/3").click();
    harness.run();
    assert_eq!(
        *harness.state(),
        ModelGroundSlope3d::Transition {
            from: 0,
            to: 4,
            tick: 1
        }
    );
    harness
        .get_by_role_and_label(combo, tr!(model.slope_phase))
        .click();
    harness.run();
    harness.get_by_label(tr!(model.settled)).click();
    harness.run();
    assert_eq!(*harness.state(), ModelGroundSlope3d::Stable(4));
}

#[test]
fn art_switch_uses_independent_parts_and_preserves_raw_visibility_and_seconds() {
    let fixture = fixture();
    let mut harness = Harness::builder()
        .with_size([1200., 1000.])
        .with_accessibility_check(false)
        .with_max_steps(24)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, browser| {
                egui::CentralPanel::default()
                    .show(ui, |ui| browser.show(ui, &mut String::new(), None));
            },
            open_raw(&fixture, &egui::Context::default()),
        );
    let ctx = harness.ctx.clone();
    let view = harness.state_mut().view3d.as_mut().unwrap();
    let raw_bounds = view.bounds().unwrap();
    assert_eq!(raw_bounds.min, [0., 10., 0.]);
    view.visible[0] = false;
    view.model_clip = Some(0);
    view.model_seconds = 1.234_567;
    let raw_seconds = view.model_seconds.to_bits();
    harness.run();
    click_control(&mut harness, tr!(model.model_dependencies));
    let text_input = egui::accesskit::Role::TextInput;
    harness
        .get_by_role_and_label(text_input, tr!(model.art_section))
        .scroll_to_me();
    harness.run();
    harness
        .get_by_role_and_label(text_input, tr!(model.art_section))
        .click();
    harness.run();
    harness.event(egui::Event::Text(" Demo ".into()));
    harness.run();
    assert_eq!(harness.state().options3d.art_section, " Demo ");
    click_control(&mut harness, tr!(model.inspect_art_declaration));
    finish(harness.state_mut(), &ctx);
    assert!(
        harness.state().error.is_none(),
        "{:?}",
        harness.state().error
    );

    let view = harness.state_mut().view3d.as_mut().unwrap();
    let model = Arc::clone(view.scene.model.as_ref().unwrap());
    let game = model.game.as_ref().unwrap();
    assert_eq!(game.art_section, "Demo");
    assert_eq!(model.instances.len(), 1);
    assert_eq!(game.instances.len(), 4);
    assert!(game.instances.iter().all(|entry| entry.node != 0));
    assert_eq!(game.declaration.size, 256);
    assert_eq!(game.declaration.voxels, Some([4, 8]));
    let body = game
        .parts
        .iter()
        .position(|part| part.part == ModelPart::Body)
        .unwrap();
    let turret = game
        .parts
        .iter()
        .position(|part| part.part == ModelPart::Turret(1))
        .unwrap();
    let body_instance = game.parts[body].instances.start;
    assert_eq!(game.parts[body].frame_count, 2);
    assert_eq!(game.parts[turret].frame_count, 3);
    assert_eq!(view.active_game().unwrap().frames, vec![None; 4]);
    assert_eq!(
        view.active_game().unwrap().visible,
        game.instances
            .iter()
            .map(|instance| instance.part != ModelPart::Shadow)
            .collect::<Vec<_>>()
    );
    assert!(view.model_has_swept_bounds());

    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    state.visible[body_instance] = true;
    let rest = view.bounds().unwrap();
    let pose = model.game_instance_pose(body_instance, None).unwrap();
    assert_eq!(
        rest,
        Bounds3::new([0.; 3], [1., 1., 2.])
            .unwrap()
            .transformed(columns(pose.local_to_voxel))
            .unwrap()
    );
    view.game.as_mut().unwrap().frames[body] = Some(0);
    assert_ne!(view.bounds().unwrap(), rest);
    assert!(view.game_fit_envelope().is_some());
    assert!(view.model_has_swept_bounds());
    view.game.as_mut().unwrap().frames[turret] = Some(0);
    view.game_advance(2);
    assert_eq!(view.active_game().unwrap().frames[body], Some(0));
    assert_eq!(view.active_game().unwrap().frames[turret], Some(2));
    assert_eq!(
        view.active_game()
            .unwrap()
            .frames
            .iter()
            .filter(|frame| frame.is_none())
            .count(),
        2
    );

    view.style = Style3d::Game;
    harness.run();
    click_control(&mut harness, tr!(model.parts_inspection_lighting));
    harness
        .get_by_label(tr!(model.shadow_node_toggle_controls_visible_mesh))
        .scroll_to_me();
    harness.run();
    click_control(&mut harness, tr!(model.ground_unit_pose));
    let view = harness.state_mut().view3d.as_mut().unwrap();
    let state = view.game.as_mut().unwrap();
    assert!(state.ground_enabled);
    state.ground_pose.body_facing = 64;
    let ground = state
        .ground_pose
        .matrices(game.turret_offset, game.tilt_half_sizes)
        .unwrap();
    let pose = model
        .game_instance_pose(body_instance, state.frames[body])
        .unwrap();
    let mounted = ground.mount(ModelPart::Body, pose.local_to_voxel);
    let body_local = Bounds3::new([0.; 3], [1., 1., 2.]).unwrap();
    assert_eq!(
        view.bounds().unwrap(),
        body_local.transformed(columns(mounted)).unwrap()
    );
    assert_ne!(
        view.bounds().unwrap(),
        body_local
            .transformed(columns(pose.local_to_voxel))
            .unwrap()
    );
    harness.run();
    click_control(&mut harness, tr!(model.raw_glb));
    let view = harness.state().view3d.as_ref().unwrap();
    assert!(view.active_game().is_none());
    assert_eq!(view.style, Style3d::Studio);
    assert_eq!(view.visible, [false]);
    assert!(view.bounds().is_none());
    assert_eq!(view.model_clip, Some(0));
    assert_eq!(view.model_seconds.to_bits(), raw_seconds);
    click_control(&mut harness, tr!(model.art_declaration_inspection));
    assert_eq!(
        harness
            .state()
            .view3d
            .as_ref()
            .unwrap()
            .active_game()
            .unwrap()
            .frames[turret],
        Some(2)
    );
    let state = harness
        .state()
        .view3d
        .as_ref()
        .unwrap()
        .active_game()
        .unwrap();
    assert!(state.ground_enabled);
    assert_eq!(state.ground_pose.body_facing, 64);
    assert!(harness.state().request_id.is_none());
    click_control(&mut harness, tr!(model.model_sources_diagnostics));
    harness
        .get_by_label(tr!(model.inspects_art_declaration_named_parts_does))
        .scroll_to_me();
    harness.run();
}

#[test]
fn art_mismatch_keeps_committed_raw_view_and_source_switch_revokes_pending_game() {
    let fixture = fixture();
    let ctx = egui::Context::default();
    let mut browser = open_raw(&fixture, &ctx);
    let raw = browser.view3d.as_ref().unwrap().scene.clone();
    assert!(
        browser
            .catalog
            .as_ref()
            .unwrap()
            .entries
            .iter()
            .any(|entry| {
                entry.kind == AssetKind::Model && entry.name.eq_ignore_ascii_case("other.glb")
            })
    );
    browser.options3d.art_section = "Wrong".into();
    browser.request_game_model();
    finish(&mut browser, &ctx);
    assert!(
        browser.error.as_deref().is_some_and(|error| {
            error.contains("Model=other.glb does not match selected GLB vehicle.glb")
        }),
        "expected a mounted-model mismatch, got {:?}",
        browser.error
    );
    assert!(Arc::ptr_eq(&raw, &browser.view3d.as_ref().unwrap().scene));
    assert!(browser.view3d.as_ref().unwrap().active_game().is_none());
    assert!(!browser.game_model_pending());

    browser.options3d.art_section = "Demo".into();
    browser.request_game_model();
    assert!(browser.game_model_pending());
    browser.unmount();
    assert!(!browser.game_model_pending());
    assert!(browser.options3d.art_section.is_empty());
    browser.poll(&ctx);
    assert!(browser.view3d.is_none());
    assert!(browser.request_id.is_none());
}

// Give these fit-only tests exclusive metadata ownership without depending on
// worker/cache Arc lifetimes. Geometry stays shared and immutable; raw-mode
// tables/textures are intentionally absent because these views only use ART.
fn game_fit_test_view() -> View3d {
    use ra2_map_assets::preview::model3d::{GameModelMetadata3d, GameModelPart3d, ModelSidecars3d};

    let fixture = fixture();
    let ctx = egui::Context::default();
    let mut browser = open_raw(&fixture, &ctx);
    browser.options3d.art_section = "Demo".into();
    browser.request_game_model();
    finish(&mut browser, &ctx);
    assert!(browser.error.is_none(), "{:?}", browser.error);
    let source = browser
        .view3d
        .as_ref()
        .unwrap()
        .scene
        .model
        .as_ref()
        .unwrap();
    let game = source.game.as_ref().unwrap();
    let model = Arc::new(ModelScene3d {
        game: Some(GameModelMetadata3d {
            art_root: game.art_root.clone(),
            art_section: game.art_section.clone(),
            declaration: game.declaration.clone(),
            turret_offset: game.turret_offset,
            tilt_half_sizes: game.tilt_half_sizes,
            page_brightness: game.page_brightness,
            gltf_to_voxels: game.gltf_to_voxels,
            body_rest_bounds: game.body_rest_bounds,
            parts: game
                .parts
                .iter()
                .map(|part| GameModelPart3d {
                    part: part.part,
                    root_node: part.root_node,
                    clip: part.clip,
                    frame_count: part.frame_count,
                    rest_bounds: part.rest_bounds,
                    instances: part.instances.clone(),
                })
                .collect(),
            instances: game.instances.clone(),
            animation_bounds: game.animation_bounds,
        }),
        name: source.name.clone(),
        source: source.source.clone(),
        model: Arc::clone(&source.model),
        instances: Vec::new(),
        clips: Vec::new(),
        rest_bounds: None,
        animation_bounds: None,
        sidecars: ModelSidecars3d::default(),
        dependencies: Vec::new(),
        warnings: Vec::new(),
        memory_bytes: 0,
    });
    let state = GameView3d::new(&model).unwrap();
    let mut view = View3d::new(Arc::new(Scene3d {
        name: model.name.clone(),
        source: model.source.clone(),
        model: Some(model),
        palette_name: String::new(),
        palette_source: String::new(),
        palette: [[0; 4]; 256],
        vpl: Vec::new(),
        parts: Vec::new(),
        frame_count: 1,
        voxel_count: 0,
        geometry_bytes: 0,
        dependencies: Vec::new(),
        warnings: Vec::new(),
    }));
    view.game = Some(state);
    view.style = Style3d::Game;
    view
}

fn game_fit_test_metadata_mut(
    view: &mut View3d,
) -> &mut ra2_map_assets::preview::model3d::GameModelMetadata3d {
    Arc::get_mut(
        Arc::get_mut(&mut view.scene)
            .unwrap()
            .model
            .as_mut()
            .unwrap(),
    )
    .unwrap()
    .game
    .as_mut()
    .unwrap()
}

fn game_fit_test_part(view: &View3d, wanted: ModelPart) -> (usize, usize) {
    let game = view.scene.model.as_ref().unwrap().game.as_ref().unwrap();
    let slot = game
        .parts
        .iter()
        .position(|part| part.part == wanted)
        .unwrap();
    assert_eq!(game.parts[slot].instances.len(), 1);
    (slot, game.parts[slot].instances.start)
}

// Independent composition oracle: read the published primitive/envelope and
// multiply core matrices directly, rather than calling game_fit_envelope or
// ModelGroundMatrices3d::mount to derive its expected answer.
fn game_fit_test_expected_instance(view: &View3d, index: usize, animated: bool) -> Bounds3 {
    use ra2_map_assets::preview::model3d::ModelGroundMatrices3d;
    use vera20k_core::assets::model_file::mul_matrix;

    let model = view.scene.model.as_ref().unwrap();
    let game = model.game.as_ref().unwrap();
    let instance = &game.instances[index];
    let (bounds, raw_matrix) = if animated {
        let raw = instance.animation_bounds.unwrap();
        (Bounds3::new(raw.min, raw.max).unwrap(), game.gltf_to_voxels)
    } else {
        // The fixture's actual primitive local box, not a part/world box.
        (
            Bounds3::new([0.; 3], [1., 1., 2.]).unwrap(),
            mul_matrix(&game.gltf_to_voxels, &instance.rest_world),
        )
    };
    let state = view.active_game().unwrap();
    let matrix = if state.ground_enabled {
        let ground = state
            .ground_pose
            .matrices(game.turret_offset, game.tilt_half_sizes)
            .unwrap();
        let slot = ModelGroundMatrices3d::slot(instance.part);
        mul_matrix(&ground.viewport[slot].to_cols_array(), &raw_matrix)
    } else {
        raw_matrix
    };
    bounds.transformed(columns(matrix)).unwrap()
}

fn game_fit_test_assert_close(actual: Bounds3, expected: Bounds3) {
    for (a, b) in actual
        .min
        .into_iter()
        .chain(actual.max)
        .zip(expected.min.into_iter().chain(expected.max))
    {
        let tolerance = 1.0e-4 * b.abs().max(1.);
        assert!(
            (a - b).abs() <= tolerance,
            "bounds mismatch: {actual:?} != {expected:?}"
        );
    }
}

fn game_fit_test_assert_contains(envelope: Bounds3, pose: Bounds3) {
    for axis in 0..3 {
        let tolerance = 1.0e-4
            * envelope.min[axis]
                .abs()
                .max(envelope.max[axis].abs())
                .max(1.);
        assert!(
            pose.min[axis] >= envelope.min[axis] - tolerance,
            "{pose:?} escapes {envelope:?}"
        );
        assert!(
            pose.max[axis] <= envelope.max[axis] + tolerance,
            "{pose:?} escapes {envelope:?}"
        );
    }
}

#[test]
fn game_fit_envelope_is_stable_across_independent_part_frame_cycles() {
    let mut view = game_fit_test_view();
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    state.visible[body_instance] = true;
    state.visible[turret_instance] = true;
    state.frames[body] = Some(0);
    state.frames[turret] = Some(0);
    let envelope = view.game_fit_envelope().unwrap();
    let expected = game_fit_test_expected_instance(&view, body_instance, true)
        .union(game_fit_test_expected_instance(
            &view,
            turret_instance,
            true,
        ))
        .unwrap();
    game_fit_test_assert_close(envelope, expected);
    let first_pose = view.game_bounds().unwrap();
    // The 2-frame body and 3-frame turret visit all six independent pairs.
    let mut pairs = std::collections::BTreeSet::new();
    let mut moved = false;
    for _ in 0..6 {
        let state = view.active_game().unwrap();
        pairs.insert((state.frames[body].unwrap(), state.frames[turret].unwrap()));
        assert_eq!(view.game_fit_envelope(), Some(envelope));
        assert!(view.model_has_swept_bounds());
        let pose = view.game_bounds().unwrap();
        moved |= pose != first_pose;
        game_fit_test_assert_contains(envelope, pose);
        view.game_advance(1);
    }
    assert_eq!(pairs.len(), 6);
    assert!(
        moved,
        "a static fixture cannot prove stable animated framing"
    );
    assert_eq!(view.active_game().unwrap().frames[body], Some(0));
    assert_eq!(view.active_game().unwrap().frames[turret], Some(0));
}

#[test]
fn game_fit_envelope_keeps_body_literal_rest_while_turret_animates() {
    let mut view = game_fit_test_view();
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    state.visible[body_instance] = true;
    state.visible[turret_instance] = true;
    state.frames[turret] = Some(0);
    let rest = game_fit_test_expected_instance(&view, body_instance, false);
    let expected = rest
        .union(game_fit_test_expected_instance(
            &view,
            turret_instance,
            true,
        ))
        .unwrap();
    let envelope = view.game_fit_envelope().unwrap();
    game_fit_test_assert_close(envelope, expected);
    for _ in 0..3 {
        assert_eq!(view.game_fit_envelope(), Some(envelope));
        assert_eq!(view.active_game().unwrap().frames[body], None);
        game_fit_test_assert_contains(envelope, view.game_bounds().unwrap());
        view.game_advance(1);
    }
    // The body clip starts away from rest and has a larger envelope. Including
    // that inactive clip must change fit, so this detects accidental all-part fit.
    view.game.as_mut().unwrap().frames[body] = Some(0);
    assert_ne!(view.game_fit_envelope(), Some(envelope));
    view.game.as_mut().unwrap().frames[body] = None;
    assert_eq!(view.game_fit_envelope(), Some(envelope));
}

#[test]
fn game_fit_envelope_excludes_hidden_large_animated_instances() {
    use ra2_map_assets::preview::model3d::ModelBounds;

    let mut view = game_fit_test_view();
    let (_, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    game_fit_test_metadata_mut(&mut view).instances[turret_instance].animation_bounds =
        Some(ModelBounds {
            min: [-2000.; 3],
            max: [3000.; 3],
        });
    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    state.visible[body_instance] = true;
    state.visible[turret_instance] = true;
    state.frames[turret] = Some(0);
    let large = view.game_fit_envelope().unwrap();
    view.game.as_mut().unwrap().visible[turret_instance] = false;
    let body_only = view.game_fit_envelope().unwrap();
    assert_ne!(body_only, large);
    game_fit_test_assert_close(
        body_only,
        game_fit_test_expected_instance(&view, body_instance, false),
    );
    assert!(view.model_has_swept_bounds());
    view.game_advance(1);
    assert_eq!(view.game_fit_envelope(), Some(body_only));
    view.game.as_mut().unwrap().visible[turret_instance] = true;
    assert_eq!(view.game_fit_envelope(), Some(large));
    view.game.as_mut().unwrap().visible.fill(false);
    assert!(view.game_fit_envelope().is_none());
    assert!(!view.model_has_swept_bounds());
}

#[test]
fn game_fit_envelope_applies_size_axis_and_ground_mount_once_per_visible_part() {
    let mut view = game_fit_test_view();
    game_fit_test_metadata_mut(&mut view).turret_offset = [32, 16, -24];
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let (barrel, barrel_instance) = game_fit_test_part(&view, ModelPart::Barrel(1));
    let state = view.game.as_mut().unwrap();
    state.ground_enabled = true;
    state.ground_pose = ModelGroundPose3d {
        body_facing: 64,
        turret_facing: 112,
        barrel_pitch: 5,
        three_axis_offset: true,
        slope: ModelGroundSlope3d::Stable(4),
    };
    state.frames[body] = None;
    state.frames[turret] = Some(1);
    state.frames[barrel] = None;
    let mut combined: Option<Bounds3> = None;
    for (instance, animated) in [
        (body_instance, false),
        (turret_instance, true),
        (barrel_instance, false),
    ] {
        let state = view.game.as_mut().unwrap();
        state.visible.fill(false);
        state.visible[instance] = true;
        let expected = game_fit_test_expected_instance(&view, instance, animated);
        let actual = view.game_fit_envelope().unwrap();
        game_fit_test_assert_close(actual, expected);
        game_fit_test_assert_contains(actual, view.game_bounds().unwrap());
        combined = Some(combined.map_or(expected, |old| old.union(expected).unwrap()));
        // A second ModelSize/axis pass must be observably wrong, not merely
        // numerically equivalent for this fixture.
        let conversion = view
            .scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .gltf_to_voxels;
        assert_ne!(actual, expected.transformed(columns(conversion)).unwrap());
        view.game.as_mut().unwrap().ground_enabled = false;
        assert_ne!(view.game_fit_envelope(), Some(actual));
        view.game.as_mut().unwrap().ground_enabled = true;
    }
    let pitched = view.game_fit_envelope().unwrap(); // barrel alone
    view.game.as_mut().unwrap().ground_pose.barrel_pitch = 0;
    assert_ne!(view.game_fit_envelope(), Some(pitched));
    view.game.as_mut().unwrap().ground_pose.barrel_pitch = 5;
    {
        let state = view.game.as_mut().unwrap();
        state.visible.fill(false);
        state.visible[turret_instance] = true;
    }
    let with_offset = view.game_fit_envelope().unwrap();
    game_fit_test_metadata_mut(&mut view).turret_offset = [0; 3];
    assert_ne!(view.game_fit_envelope(), Some(with_offset));
    game_fit_test_metadata_mut(&mut view).turret_offset = [32, 16, -24];
    let state = view.game.as_mut().unwrap();
    state.visible[body_instance] = true;
    // combined includes all three parts; do not rely on a loose turret
    // envelope accidentally containing the hidden barrel's contribution.
    state.visible[barrel_instance] = true;
    game_fit_test_assert_close(view.game_fit_envelope().unwrap(), combined.unwrap());
    view.game_advance(1);
    game_fit_test_assert_close(view.game_fit_envelope().unwrap(), combined.unwrap());
}

#[test]
fn game_fit_envelope_fails_closed_for_one_missing_visible_animated_instance() {
    let mut view = game_fit_test_view();
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    state.visible[body_instance] = true;
    state.visible[turret_instance] = true;
    state.frames[body] = Some(0);
    state.frames[turret] = Some(0);
    assert!(view.model_has_swept_bounds());
    let metadata = game_fit_test_metadata_mut(&mut view);
    assert!(
        metadata.animation_bounds.is_some(),
        "aggregate must not mask an incomplete instance"
    );
    metadata.instances[turret_instance].animation_bounds = None;
    assert!(view.game_bounds().is_some(), "current pose is still valid");
    assert!(view.game_fit_envelope().is_none());
    assert!(!view.model_has_swept_bounds());
    // Hidden animated geometry does not require an envelope.
    view.game.as_mut().unwrap().visible[turret_instance] = false;
    assert!(view.game_fit_envelope().is_some());
    assert!(view.model_has_swept_bounds());
    // Visible literal rest does not require an animation envelope either.
    let state = view.game.as_mut().unwrap();
    state.visible[turret_instance] = true;
    state.frames[turret] = None;
    assert!(view.game_fit_envelope().is_some());
    assert!(view.model_has_swept_bounds());
    view.game.as_mut().unwrap().frames[turret] = Some(1);
    assert!(view.game_fit_envelope().is_none());
    assert!(!view.model_has_swept_bounds());
}

use ra2_map_assets::preview::model3d::{ModelAircraftPose3d, ModelBounds};
use vera20k_core::rules::locomotor_type::LocomotorKind;

// Derive the aircraft cases from the existing mounted fixture without changing
// its old tests. Each named part gets two real ancestors: a shared, translated
// affine parent and a distinct offset parent. Both the core poses and published
// RAW envelopes follow those ancestors; the original ModelSize/axis stays put.
fn game_aircraft_fit_test_view() -> View3d {
    use vera20k_core::assets::model_file::{ModelNode, NodeTransform, Trs};

    let mut view = game_fit_test_view();
    let selected = [
        (ModelPart::Body, [7., -3., 2.]),
        (ModelPart::Turret(1), [-11., 17., 5.]),
        (ModelPart::Barrel(1), [4., 8., -13.]),
    ]
    .map(|(part, offset)| {
        let (slot, instance) = game_fit_test_part(&view, part);
        (slot, instance, offset)
    });
    let source = Arc::get_mut(
        Arc::get_mut(&mut view.scene)
            .unwrap()
            .model
            .as_mut()
            .unwrap(),
    )
    .unwrap();
    let core = Arc::make_mut(&mut source.model);
    let ancestor = core.nodes.len();
    core.nodes.push(ModelNode {
        name: Some("aircraft-fit-affine-ancestor".into()),
        transform: NodeTransform::Matrix([
            1.25, 0.2, 0., 0., 0.3, 0.75, 0.1, 0., 0., 0.4, 1.5, 0., 13., -9., 21., 1.,
        ]),
        children: Vec::new(),
        mesh: None,
    });
    core.parents.push(None);
    core.roots.push(ancestor);
    let game = source.game.as_mut().unwrap();
    for (slot, index, offset) in selected {
        let instance = &mut game.instances[index];
        assert!(core.parents[instance.node].is_none());
        let parent = core.nodes.len();
        core.nodes.push(ModelNode {
            name: Some(format!("aircraft-fit-offset-{slot}")),
            transform: NodeTransform::Trs(Trs {
                translation: offset,
                ..Trs::default()
            }),
            children: vec![instance.node],
            mesh: None,
        });
        core.parents.push(Some(ancestor));
        core.nodes[ancestor].children.push(parent);
        core.parents[instance.node] = Some(parent);
        core.roots.retain(|node| *node != instance.node);
        let parent_world = core.rest_world_matrix(parent);
        let move_bounds = |bounds: ModelBounds| {
            let bounds = Bounds3::new(bounds.min, bounds.max)
                .unwrap()
                .transformed(columns(parent_world))
                .unwrap();
            ModelBounds {
                min: bounds.min,
                max: bounds.max,
            }
        };
        instance.rest_world = core.rest_world_matrix(instance.node);
        instance.animation_bounds = instance.animation_bounds.map(move_bounds);
        game.parts[slot].rest_bounds = game.parts[slot].rest_bounds.map(move_bounds);
        if instance.part == ModelPart::Body {
            game.body_rest_bounds = move_bounds(game.body_rest_bounds);
        }
    }
    let aggregate = game
        .instances
        .iter()
        .filter_map(|instance| {
            instance
                .animation_bounds
                .map(|bounds| Bounds3::new(bounds.min, bounds.max).unwrap())
        })
        .reduce(|a, b| a.union(b).unwrap());
    game.animation_bounds = aggregate.map(|bounds| ModelBounds {
        min: bounds.min,
        max: bounds.max,
    });
    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    for (_, index, _) in selected {
        state.visible[index] = true;
    }
    state.frames.fill(None);
    view
}

fn game_aircraft_fit_test_pose(locomotor: LocomotorKind) -> ModelAircraftPose3d {
    ModelAircraftPose3d {
        locomotor,
        primary_facing: 8192,
        secondary_facing: 16384,
        pitch: 25.0_f32.to_radians(),
        roll: if locomotor == LocomotorKind::Fly {
            -20.0_f32.to_radians()
        } else {
            0.
        },
        considered_aircraft: true,
        ground_slope: 4,
        ground_anchor: [5., -7.],
        shadow_bottom: -2.,
    }
}

// No game_instance_pose, new bounds API or production mount is used here.
// Rest/current: aircraft * ModelSize/axis * core sampled world, then local box.
// Swept: aircraft * ModelSize/axis, then the published RAW world envelope.
fn game_aircraft_fit_test_expected_instance(
    view: &View3d,
    index: usize,
    aircraft: ModelAircraftPose3d,
    swept: bool,
) -> Bounds3 {
    use vera20k_core::assets::model_file::mul_matrix;

    let model = view.scene.model.as_ref().unwrap();
    let game = model.game.as_ref().unwrap();
    let instance = &game.instances[index];
    let slot = game
        .parts
        .iter()
        .position(|part| part.part == instance.part && part.instances.contains(&index))
        .unwrap();
    let part = &game.parts[slot];
    let frame = view.active_game().unwrap().frames[slot];
    let (bounds, raw_matrix) = if swept && part.clip.is_some() && frame.is_some() {
        let raw = instance.animation_bounds.unwrap();
        (Bounds3::new(raw.min, raw.max).unwrap(), game.gltf_to_voxels)
    } else {
        let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
        let first = *primitive.positions.first().unwrap();
        let (mut min, mut max) = (first, first);
        for position in &primitive.positions {
            for axis in 0..3 {
                min[axis] = min[axis].min(position[axis]);
                max[axis] = max[axis].max(position[axis]);
            }
        }
        let core_pose = part
            .clip
            .zip(frame)
            .map(|(clip, frame)| (clip, model.model.animations[clip].frame_time(frame)));
        let world = model.model.world_matrix_at(instance.node, core_pose);
        (
            Bounds3::new(min, max).unwrap(),
            mul_matrix(&game.gltf_to_voxels, &world),
        )
    };
    let body_slot = match instance.part {
        ModelPart::Body | ModelPart::Shadow => 0,
        ModelPart::Turret(_) => 1,
        ModelPart::Barrel(_) => 2,
    };
    let pose_matrix = aircraft.matrices().unwrap().viewport[body_slot].to_cols_array();
    let matrix = mul_matrix(&pose_matrix, &raw_matrix);
    bounds.transformed(columns(matrix)).unwrap()
}

fn game_aircraft_fit_test_expected(
    view: &View3d,
    aircraft: ModelAircraftPose3d,
    swept: bool,
) -> Option<Bounds3> {
    let state = view.active_game().unwrap();
    let game = view.scene.model.as_ref().unwrap().game.as_ref().unwrap();
    game.instances
        .iter()
        .enumerate()
        .filter(|(index, _)| state.visible[*index])
        .map(|(index, _)| game_aircraft_fit_test_expected_instance(view, index, aircraft, swept))
        .reduce(|a, b| a.union(b).unwrap())
}

#[test]
fn game_aircraft_static_bounds_match_core_matrix_oracle_for_fly_and_rocket() {
    let mut view = game_aircraft_fit_test_view();
    let instances = [ModelPart::Body, ModelPart::Turret(1), ModelPart::Barrel(1)]
        .map(|part| game_fit_test_part(&view, part).1);
    for locomotor in [LocomotorKind::Fly, LocomotorKind::Rocket] {
        let pose = game_aircraft_fit_test_pose(locomotor);
        let opposite_tilt = ModelAircraftPose3d {
            pitch: -37.0_f32.to_radians(),
            roll: if locomotor == LocomotorKind::Fly {
                31.0_f32.to_radians()
            } else {
                0.
            },
            ..pose
        };
        for aircraft in [pose, opposite_tilt] {
            for index in instances {
                let state = view.game.as_mut().unwrap();
                state.visible.fill(false);
                state.visible[index] = true;
                let expected =
                    game_aircraft_fit_test_expected_instance(&view, index, aircraft, false);
                let actual = view.game_bounds_with_aircraft(Some(aircraft)).unwrap();
                game_fit_test_assert_close(actual, expected);
                game_fit_test_assert_close(
                    view.game_fit_envelope_with_aircraft(Some(aircraft))
                        .unwrap(),
                    expected,
                );
                assert_ne!(
                    view.game_bounds(),
                    Some(actual),
                    "unposed bounds must expose this regression"
                );

                let mut unused_facing = aircraft;
                let mut active_facing = aircraft;
                if locomotor == LocomotorKind::Fly {
                    unused_facing.primary_facing = aircraft.primary_facing.wrapping_add(16384);
                    active_facing.secondary_facing = aircraft.secondary_facing.wrapping_add(16384);
                } else {
                    unused_facing.secondary_facing = aircraft.secondary_facing.wrapping_add(16384);
                    active_facing.primary_facing = aircraft.primary_facing.wrapping_add(16384);
                }
                assert_eq!(
                    view.game_bounds_with_aircraft(Some(unused_facing)),
                    Some(actual)
                );
                let changed = view.game_bounds_with_aircraft(Some(active_facing)).unwrap();
                assert_ne!(changed, actual, "the owning facing must affect fit");
                game_fit_test_assert_close(
                    changed,
                    game_aircraft_fit_test_expected_instance(&view, index, active_facing, false),
                );
                let level = ModelAircraftPose3d {
                    pitch: 0.,
                    roll: 0.,
                    ..aircraft
                };
                assert_ne!(view.game_bounds_with_aircraft(Some(level)), Some(actual));
                if locomotor == LocomotorKind::Fly {
                    let unbanked = ModelAircraftPose3d {
                        roll: 0.,
                        ..aircraft
                    };
                    assert_ne!(view.game_bounds_with_aircraft(Some(unbanked)), Some(actual));
                }
            }
        }
    }
}

#[test]
fn game_aircraft_envelope_is_stable_across_independent_frames_and_literal_rest() {
    let mut view = game_aircraft_fit_test_view();
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let (_, barrel_instance) = game_fit_test_part(&view, ModelPart::Barrel(1));
    for locomotor in [LocomotorKind::Fly, LocomotorKind::Rocket] {
        let aircraft = game_aircraft_fit_test_pose(locomotor);
        let state = view.game.as_mut().unwrap();
        state.visible.fill(false);
        for index in [body_instance, turret_instance, barrel_instance] {
            state.visible[index] = true;
        }
        state.frames.fill(None);
        state.frames[body] = Some(0);
        state.frames[turret] = Some(0);
        let expected = game_aircraft_fit_test_expected(&view, aircraft, true).unwrap();
        let envelope = view
            .game_fit_envelope_with_aircraft(Some(aircraft))
            .unwrap();
        game_fit_test_assert_close(envelope, expected);
        let first = view.game_bounds_with_aircraft(Some(aircraft)).unwrap();
        let mut pairs = std::collections::BTreeSet::new();
        let mut moved = false;
        for _ in 0..6 {
            let state = view.active_game().unwrap();
            pairs.insert((state.frames[body].unwrap(), state.frames[turret].unwrap()));
            let current = view.game_bounds_with_aircraft(Some(aircraft)).unwrap();
            game_fit_test_assert_close(
                current,
                game_aircraft_fit_test_expected(&view, aircraft, false).unwrap(),
            );
            assert_eq!(
                view.game_fit_envelope_with_aircraft(Some(aircraft)),
                Some(envelope)
            );
            game_fit_test_assert_contains(envelope, current);
            moved |= current != first;
            view.game_advance(1);
        }
        assert_eq!(pairs.len(), 6);
        assert!(
            moved,
            "independent frame sampling must not collapse to rest"
        );
        let state = view.game.as_mut().unwrap();
        state.visible.fill(false);
        state.visible[body_instance] = true;
        state.frames[body] = None;
        let rest = game_aircraft_fit_test_expected_instance(&view, body_instance, aircraft, false);
        game_fit_test_assert_close(
            view.game_bounds_with_aircraft(Some(aircraft)).unwrap(),
            rest,
        );
        game_fit_test_assert_close(
            view.game_fit_envelope_with_aircraft(Some(aircraft))
                .unwrap(),
            rest,
        );
        view.game.as_mut().unwrap().frames[body] = Some(0);
        assert_ne!(
            view.game_bounds_with_aircraft(Some(aircraft)),
            Some(rest),
            "literal rest must not be interpreted as frame zero"
        );
    }
}

#[test]
fn game_aircraft_fit_respects_visibility_and_missing_envelopes_fail_closed() {
    let mut view = game_aircraft_fit_test_view();
    let aircraft = game_aircraft_fit_test_pose(LocomotorKind::Fly);
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let state = view.game.as_mut().unwrap();
    state.visible.fill(false);
    state.visible[body_instance] = true;
    state.visible[turret_instance] = true;
    state.frames[body] = Some(0);
    state.frames[turret] = Some(1);
    game_fit_test_metadata_mut(&mut view).instances[turret_instance].animation_bounds =
        Some(ModelBounds {
            min: [-2000.; 3],
            max: [3000.; 3],
        });
    let large = view
        .game_fit_envelope_with_aircraft(Some(aircraft))
        .unwrap();
    game_fit_test_assert_close(
        large,
        game_aircraft_fit_test_expected(&view, aircraft, true).unwrap(),
    );
    view.game.as_mut().unwrap().visible[turret_instance] = false;
    let body_only = view
        .game_fit_envelope_with_aircraft(Some(aircraft))
        .unwrap();
    assert_ne!(large, body_only);
    game_fit_test_assert_close(
        body_only,
        game_aircraft_fit_test_expected_instance(&view, body_instance, aircraft, true),
    );
    game_fit_test_metadata_mut(&mut view).instances[turret_instance].animation_bounds = None;
    assert_eq!(
        view.game_fit_envelope_with_aircraft(Some(aircraft)),
        Some(body_only)
    );
    view.game.as_mut().unwrap().visible[turret_instance] = true;
    assert!(
        view.scene
            .model
            .as_ref()
            .unwrap()
            .game
            .as_ref()
            .unwrap()
            .animation_bounds
            .is_some(),
        "a published aggregate must not hide the missing visible instance envelope"
    );
    let current = view.game_bounds_with_aircraft(Some(aircraft)).unwrap();
    game_fit_test_assert_close(
        current,
        game_aircraft_fit_test_expected(&view, aircraft, false).unwrap(),
    );
    assert!(
        view.game_fit_envelope_with_aircraft(Some(aircraft))
            .is_none()
    );
    view.game.as_mut().unwrap().frames[turret] = None;
    game_fit_test_assert_close(
        view.game_fit_envelope_with_aircraft(Some(aircraft))
            .unwrap(),
        game_aircraft_fit_test_expected(&view, aircraft, true).unwrap(),
    );
    view.game.as_mut().unwrap().frames[turret] = Some(2);
    assert!(
        view.game_fit_envelope_with_aircraft(Some(aircraft))
            .is_none()
    );
    view.game.as_mut().unwrap().visible.fill(false);
    assert!(view.game_bounds_with_aircraft(Some(aircraft)).is_none());
    assert!(
        view.game_fit_envelope_with_aircraft(Some(aircraft))
            .is_none()
    );
}

#[test]
fn game_aircraft_fit_precedes_ground_and_applies_size_axis_once_per_part() {
    let mut view = game_aircraft_fit_test_view();
    game_fit_test_metadata_mut(&mut view).turret_offset = [320, 160, -240];
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, turret_instance) = game_fit_test_part(&view, ModelPart::Turret(1));
    let (_, barrel_instance) = game_fit_test_part(&view, ModelPart::Barrel(1));
    let ground = ModelGroundPose3d {
        body_facing: 64,
        turret_facing: 112,
        barrel_pitch: 5,
        three_axis_offset: true,
        slope: ModelGroundSlope3d::Stable(4),
    };
    for locomotor in [LocomotorKind::Fly, LocomotorKind::Rocket] {
        let aircraft = game_aircraft_fit_test_pose(locomotor);
        for index in [body_instance, turret_instance, barrel_instance] {
            let state = view.game.as_mut().unwrap();
            state.visible.fill(false);
            state.visible[index] = true;
            state.frames.fill(None);
            state.frames[body] = Some(1);
            state.frames[turret] = Some(2);
            state.ground_enabled = true;
            state.ground_pose = ground;
            let current = view.game_bounds_with_aircraft(Some(aircraft)).unwrap();
            let envelope = view
                .game_fit_envelope_with_aircraft(Some(aircraft))
                .unwrap();
            game_fit_test_assert_close(
                current,
                game_aircraft_fit_test_expected_instance(&view, index, aircraft, false),
            );
            game_fit_test_assert_close(
                envelope,
                game_aircraft_fit_test_expected_instance(&view, index, aircraft, true),
            );
            assert_ne!(
                view.game_bounds(),
                Some(current),
                "aircraft must not inherit a ground mount"
            );
            assert_ne!(view.game_fit_envelope(), Some(envelope));
            let conversion = view
                .scene
                .model
                .as_ref()
                .unwrap()
                .game
                .as_ref()
                .unwrap()
                .gltf_to_voxels;
            assert_ne!(current, current.transformed(columns(conversion)).unwrap());
            assert_ne!(envelope, envelope.transformed(columns(conversion)).unwrap());
            view.game.as_mut().unwrap().ground_enabled = false;
            assert_eq!(
                view.game_bounds_with_aircraft(Some(aircraft)),
                Some(current)
            );
            assert_eq!(
                view.game_fit_envelope_with_aircraft(Some(aircraft)),
                Some(envelope)
            );
            let state = view.game.as_mut().unwrap();
            state.ground_enabled = true;
            state.ground_pose.slope = ModelGroundSlope3d::Stable(17);
            let metadata = view.scene.model.as_ref().unwrap().game.as_ref().unwrap();
            assert!(
                view.active_game()
                    .unwrap()
                    .ground_pose
                    .matrices(metadata.turret_offset, metadata.tilt_half_sizes)
                    .is_err()
            );
            assert_eq!(
                view.game_bounds_with_aircraft(Some(aircraft)),
                Some(current),
                "unrelated invalid ground must not reject valid aircraft input"
            );
            assert_eq!(
                view.game_fit_envelope_with_aircraft(Some(aircraft)),
                Some(envelope)
            );
        }
    }
}

#[test]
fn game_aircraft_invalid_pose_never_falls_back_to_valid_ground() {
    let mut view = game_aircraft_fit_test_view();
    let (body, _) = game_fit_test_part(&view, ModelPart::Body);
    view.game.as_mut().unwrap().frames[body] = Some(0);
    let valid = game_aircraft_fit_test_pose(LocomotorKind::Fly);
    let cases = [
        (
            "NaN pitch",
            ModelAircraftPose3d {
                pitch: f32::NAN,
                ..valid
            },
        ),
        (
            "infinite roll",
            ModelAircraftPose3d {
                roll: f32::INFINITY,
                ..valid
            },
        ),
        (
            "out-of-domain pitch",
            ModelAircraftPose3d {
                pitch: std::f32::consts::TAU * 2.,
                ..valid
            },
        ),
        (
            "invalid slope",
            ModelAircraftPose3d {
                ground_slope: 21,
                ..valid
            },
        ),
        (
            "invalid anchor",
            ModelAircraftPose3d {
                ground_anchor: [f32::NAN, 0.],
                ..valid
            },
        ),
        (
            "invalid shadow bottom",
            ModelAircraftPose3d {
                shadow_bottom: f32::INFINITY,
                ..valid
            },
        ),
        (
            "Rocket roll",
            ModelAircraftPose3d {
                locomotor: LocomotorKind::Rocket,
                roll: 0.1,
                ..valid
            },
        ),
    ];
    for enabled in [false, true] {
        view.game.as_mut().unwrap().ground_enabled = enabled;
        assert!(view.game_bounds().is_some());
        assert!(view.game_fit_envelope().is_some());
        assert!(view.game_bounds_with_aircraft(Some(valid)).is_some());
        for (name, aircraft) in cases {
            assert!(aircraft.matrices().is_err(), "invalid fixture: {name}");
            assert!(
                view.game_bounds_with_aircraft(Some(aircraft)).is_none(),
                "{name}"
            );
            assert!(
                view.game_fit_envelope_with_aircraft(Some(aircraft))
                    .is_none(),
                "{name}"
            );
        }
    }
}

#[test]
fn game_aircraft_none_retains_legacy_ground_bounds_and_envelope() {
    let mut view = game_aircraft_fit_test_view();
    let (body, body_instance) = game_fit_test_part(&view, ModelPart::Body);
    let (turret, _) = game_fit_test_part(&view, ModelPart::Turret(1));
    view.game.as_mut().unwrap().frames[body] = Some(1);
    view.game.as_mut().unwrap().frames[turret] = Some(2);
    for enabled in [false, true] {
        view.game.as_mut().unwrap().ground_enabled = enabled;
        assert_eq!(view.game_bounds_with_aircraft(None), view.game_bounds());
        assert_eq!(
            view.game_fit_envelope_with_aircraft(None),
            view.game_fit_envelope()
        );
    }
    game_fit_test_metadata_mut(&mut view).instances[body_instance].animation_bounds = None;
    assert_eq!(view.game_bounds_with_aircraft(None), view.game_bounds());
    assert_eq!(
        view.game_fit_envelope_with_aircraft(None),
        view.game_fit_envelope()
    );
    assert!(view.game_fit_envelope_with_aircraft(None).is_none());
    view.game.as_mut().unwrap().visible.fill(false);
    assert!(view.game_bounds_with_aircraft(None).is_none());
    assert!(view.game_fit_envelope_with_aircraft(None).is_none());
    view.game.as_mut().unwrap().active = false;
    assert_eq!(view.game_bounds_with_aircraft(None), view.game_bounds());
    assert_eq!(
        view.game_fit_envelope_with_aircraft(None),
        view.game_fit_envelope()
    );
}

// Exercise the production group under the same bounded, clipped inspector
// conditions, including a horizontal parent that must not leak its layout.
struct GroundPoseUi {
    view: View3d,
    inspector: egui::Rect,
    clip: egui::Rect,
    following: egui::Rect,
    canvas: egui::Rect,
    edits: usize,
}

fn ground_pose_control_rects(h: &Harness<'_, GroundPoseUi>) -> Vec<egui::Rect> {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{By, NodeT as _};

    let mut rects = Vec::new();
    for label in [
        tr!(model.body_facing),
        tr!(model.turret_facing),
        tr!(model.barrel_pitch_step),
    ] {
        for role in [Role::Slider, Role::SpinButton] {
            let node = h.get_by_role_and_label(role, label);
            assert!(!node.accesskit_node().is_disabled(), "{label}");
            assert!(
                node.accesskit_node().labelled_by().any(|node| {
                    node.label().as_deref() == Some(label) || node.value().as_deref() == Some(label)
                }),
                "missing labelled_by: {label}"
            );
            rects.push(node.rect());
        }
        let label_rect = h.get(By::new().role(Role::Label).value(label)).rect();
        assert!(
            label_rect.height()
                <= h.ctx.global_style().text_styles[&egui::TextStyle::Body].size * 1.8,
            "label wrapped: {label}: {label_rect:?}"
        );
        rects.push(label_rect);
    }
    let tolerance = 0.5 / h.ctx.pixels_per_point();
    for rect in &rects {
        assert!(
            h.state().clip.expand(tolerance).contains_rect(*rect),
            "control clipped: {rect:?}, actual clip {:?}",
            h.state().clip
        );
        assert!(
            h.state().inspector.expand(tolerance).contains_rect(*rect),
            "control escaped inspector: {rect:?}"
        );
    }
    for rows in rects.as_chunks::<3>().0.windows(2) {
        assert!(
            rows[0][0].bottom() < rows[1][0].top(),
            "sliders share a row"
        );
    }
    rects.push(h.state().following);
    rects.push(h.state().canvas);
    rects
}

fn assert_ground_pose_layout(h: &Harness<'_, GroundPoseUi>, expected: &[egui::Rect]) {
    let actual = ground_pose_control_rects(h);
    let tolerance = 0.5 / h.ctx.pixels_per_point();
    for (actual, expected) in actual.iter().zip(expected) {
        for (actual, expected) in [
            (actual.left(), expected.left()),
            (actual.right(), expected.right()),
            (actual.top(), expected.top()),
            (actual.bottom(), expected.bottom()),
        ] {
            assert!(
                (actual - expected).abs() <= tolerance,
                "ground pose edit moved layout: {actual} != {expected}"
            );
        }
    }
}

#[test]
fn ground_pose_sliders_fit_actual_clip_and_stay_fixed_while_editing() {
    use egui::accesskit::Role;

    // Decode the legitimate Backend fixture once; each UI gets fresh view state.
    let scene = game_fit_test_view().scene;
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for width in [240.0, 280.0] {
            for ppp in [1.0, 2.0] {
                let mut view = View3d::new(Arc::clone(&scene));
                view.game = GameView3d::new(scene.model.as_ref().unwrap());
                view.style = Style3d::Game;
                let mut h = Harness::builder()
                    .with_size([width + 360.0, 540.0])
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
                        move |ui, state: &mut GroundPoseUi| {
                            egui::Panel::right("ground-pose-test-inspector")
                                .exact_size(width)
                                .resizable(false)
                                .frame(egui::Frame::new().inner_margin(8.0))
                                .show(ui, |ui| {
                                    state.inspector = ui.max_rect();
                                    egui::ScrollArea::vertical().show(ui, |ui| {
                                        // Test the real clip, not the window: the
                                        // composite slider may otherwise appear
                                        // accessible while its end is invisible.
                                        state.clip = ui.clip_rect();
                                        ui.horizontal_wrapped(|ui| {
                                            if state.view.game_ground_ui(ui) {
                                                state.edits += 1;
                                            }
                                        });
                                        state.following = ui.label("following controls").rect;
                                    });
                                });
                            egui::CentralPanel::default().show(ui, |ui| {
                                state.canvas = ui.max_rect();
                            });
                        },
                        GroundPoseUi {
                            view,
                            inspector: egui::Rect::NOTHING,
                            clip: egui::Rect::NOTHING,
                            following: egui::Rect::NOTHING,
                            canvas: egui::Rect::NOTHING,
                            edits: 0,
                        },
                    );
                h.get_by_label(tr!(model.ground_unit_pose)).click();
                h.run();
                assert!(h.state().view.game.as_ref().unwrap().ground_enabled);
                assert_eq!(h.state().edits, 1);
                assert!((h.ctx.pixels_per_point() - ppp).abs() < 0.001);
                let baseline = ground_pose_control_rects(&h);
                assert!(baseline[0].width() >= 24.0);
                for (slot, label) in [
                    tr!(model.body_facing),
                    tr!(model.turret_facing),
                    tr!(model.barrel_pitch_step),
                ]
                .into_iter()
                .enumerate()
                {
                    // Real pointer input reaches every track, then real text
                    // input covers single/multiple digits, sign, and limits.
                    h.get_by_role_and_label(Role::Slider, label).click();
                    h.run();
                    assert_ground_pose_layout(&h, &baseline);
                    let values: &[i16] = if slot == 2 {
                        &[-8, -1, 0, 8, -8, 0]
                    } else {
                        &[0, 9, 99, 255, 9, 0]
                    };
                    for &value in values {
                        let mut expected = h.state().view.game.as_ref().unwrap().ground_pose;
                        let before = expected;
                        let edits = h.state().edits;
                        match slot {
                            0 => expected.body_facing = value as u8,
                            1 => expected.turret_facing = value as u8,
                            _ => expected.barrel_pitch = value as i8,
                        }
                        h.get_by_role_and_label(Role::SpinButton, label).focus();
                        h.run();
                        assert!(
                            h.get_by_role_and_label(Role::SpinButton, label)
                                .is_focused()
                        );
                        assert_ground_pose_layout(&h, &baseline);
                        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                        h.event(egui::Event::Text(value.to_string()));
                        h.key_press(egui::Key::Enter);
                        h.run();
                        assert_eq!(h.state().view.game.as_ref().unwrap().ground_pose, expected);
                        if before != expected {
                            assert!(h.state().edits > edits, "pose change not reported");
                        }
                        assert_ground_pose_layout(&h, &baseline);
                    }
                }
            }
        }
    }
}
