//! Real Backend GLB+ART fixtures; no GPU or hand-assembled scene metadata.
use super::*;
use crate::{
    map_resources::{AresMode, MapResources},
    preview::{PreviewLimits, PreviewSource, backend::Backend, model3d::GameModelSelection3d},
    test_support::Fixture,
};
use serde_json::{Value, json};
use std::{cell::Cell, fs, sync::Arc};
use vera20k_core::{
    assets::model_file::test_glb::GlbBuilder, rules::locomotor_type::LocomotorKind,
};

fn wrap(mut doc: Value, bin: &[u8]) -> Vec<u8> {
    doc["buffers"] = json!([{ "byteLength": bin.len() }]);
    let mut text = serde_json::to_vec(&doc).unwrap();
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let mut out = Vec::new();
    for word in [
        0x4654_6c67u32,
        2,
        (28 + text.len() + bin.len()) as u32,
        text.len() as u32,
        0x4e4f_534a,
    ] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(&text);
    out.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    out.extend_from_slice(&0x004e_4942u32.to_le_bytes());
    out.extend_from_slice(bin);
    out
}

// Named parts live outside the raw default scene. Real uint indices exclude an
// extreme fourth vertex; an explicitly empty index accessor tests precedence.
fn glb(shadow: Option<bool>, degenerate: bool, parent_offset: bool) -> Vec<u8> {
    let mut b = GlbBuilder::default();
    let positions = if degenerate {
        [
            0.25, 0.375, 0.5, 0.25, 0.375, 0.5, 0.25, 0.375, 0.5, 8., -12., 2.,
        ]
    } else {
        [-2., -1., -2., 2., 2., 2., -1., 3., 2., 8., -12., 0.]
    };
    let pos = b.floats(&positions, "VEC3", 3);
    let idx = b.floats(
        &[f32::from_bits(0), f32::from_bits(1), f32::from_bits(2)],
        "SCALAR",
        1,
    );
    let empty = b.floats(&[], "SCALAR", 1);
    let times = b.floats(&[0., 0.7], "SCALAR", 1);
    let body_keys = b.floats(&[2., 1., -3., 14., -2., 9.], "VEC3", 3);
    let turret_keys = b.floats(&[7., 5., 3., -4., 9., 3.], "VEC3", 3);
    let barrel_keys = b.floats(&[-3., 2., 4., 4., 2., -5.], "VEC3", 3);
    let shadow_keys = b.floats(&[1., -4., 2., 10., 9., -2.], "VEC3", 3);
    let mut nodes = vec![
        json!({"name":"RawOnly", "mesh":0}),
        json!({"name":"OffsetParent", "translation":if parent_offset {[30,-8,11]} else {[0,0,0]},
            "rotation":[0.,0.,(0.37f32 / 2.).sin(),(0.37f32 / 2.).cos()],"children":[2]}),
        json!({"name":"body", "mesh":0, "translation":[2,1,-3],"children":[3,4]}),
        json!({"name":"turret", "mesh":0,"translation":[7,5,3]}),
        json!({"name":"barrel", "mesh":0,"translation":[-3,2,4]}),
    ];
    if let Some(empty_shadow) = shadow {
        nodes.push(json!({"name":"shadow", "mesh":if empty_shadow {1} else {0},
            "translation":[1,-4,2]}));
    }
    let mut animations = vec![
        json!({"name":"body","samplers":[{"input":times,"output":body_keys}],
            "channels":[{"sampler":0,"target":{"node":2,"path":"translation"}}]}),
        json!({"name":"turret","samplers":[{"input":times,"output":turret_keys}],
            "channels":[{"sampler":0,"target":{"node":3,"path":"translation"}}]}),
        json!({"name":"barrel","samplers":[{"input":times,"output":barrel_keys}],
            "channels":[{"sampler":0,"target":{"node":4,"path":"translation"}}]}),
    ];
    if shadow.is_some() {
        animations.push(
            json!({"name":"shadow","samplers":[{"input":times,"output":shadow_keys}],
            "channels":[{"sampler":0,"target":{"node":5,"path":"translation"}}]}),
        );
    }
    let bytes = b.build(json!({
        "scene":0,"scenes":[{"nodes":[0]}], "nodes":nodes,
        "meshes":[{"primitives":[{"attributes":{"POSITION":pos},"indices":idx}]},
            {"primitives":[{"attributes":{"POSITION":pos},"indices":empty}]}],
        "animations":animations,
    }));
    let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + json_len]).unwrap();
    for accessor in [idx, empty] {
        doc["accessors"][accessor]["componentType"] = json!(5125);
    }
    wrap(doc, &bytes[28 + json_len..])
}

fn load(bytes: Vec<u8>) -> Arc<ModelScene3d> {
    let fixture = Fixture::with_startup_archives();
    fs::write(
        fixture.0.join("capture-art.ini"),
        b"[Plane]\nModel=plane.glb\nModelSize=256\n",
    )
    .unwrap();
    fs::write(fixture.0.join("plane.glb"), bytes).unwrap();
    let mut backend = Backend::open(
        &PreviewSource {
            directory: fixture.0.clone(),
            resources: Some(MapResources {
                ini: [("art".into(), "capture-art.ini".into())].into(),
                ares: AresMode::Off,
                ..MapResources::default()
            }),
            theater: "TEMPERATE".into(),
            revision: String::new(),
            bundled_ice: false,
        },
        PreviewLimits::default(),
        &|| false,
    )
    .unwrap();
    backend
        .decode_game_model_scene3d(
            &GameModelSelection3d {
                art_section: "Plane".into(),
                expected_model: Some("plane.glb".into()),
                load_sidecars: false,
            },
            &|| false,
        )
        .unwrap()
        .model
        .as_ref()
        .unwrap()
        .clone()
}

fn pose() -> ModelAircraftPose3d {
    ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x1200,
        secondary_facing: 0x6700,
        pitch: 0.31,
        roll: -0.28,
        considered_aircraft: true,
        ground_slope: 6,
        ground_anchor: [1700.25, -830.5],
        shadow_bottom: 777.,
    }
}
fn arrays(scene: &ModelScene3d) -> (Vec<Option<u32>>, Vec<bool>) {
    let game = scene.game.as_ref().unwrap();
    (
        vec![Some(1); game.parts.len()],
        vec![true; game.instances.len()],
    )
}
fn basis() -> Mat4 {
    body_draw_matrix(&VxlRenderParams::default())
}
fn native(point: Vec3) -> Vec3 {
    let camera = basis().transform_point3(point);
    Vec3::new(camera.x, -camera.y, camera.z)
}
fn points(
    scene: &ModelScene3d,
    pose: ModelAircraftPose3d,
    frames: &[Option<u32>],
    visible: &[bool],
) -> Vec<Vec3> {
    let game = scene.game.as_ref().unwrap();
    let matrices = pose.matrices().unwrap();
    let mut points = Vec::new();
    for (slot, part) in game.parts.iter().enumerate() {
        for index in part.instances.clone().filter(|&i| visible[i]) {
            let p = primitive(scene, index).unwrap();
            let sample = scene.game_instance_pose(index, frames[slot]).unwrap();
            let model = matrices.viewport
                [super::super::model3d::ModelGroundMatrices3d::slot(part.part)]
                * Mat4::from_cols_array(&sample.local_to_voxel);
            points.extend(
                p.indices
                    .iter()
                    .map(|&i| model.transform_point3(Vec3::from_array(p.positions[i as usize]))),
            );
        }
    }
    points
}
fn assert_projection(crop: &ModelNativeCrop3d, points: &[Vec3]) {
    assert!(!points.is_empty());
    let camera = Mat4::from_cols_array_2d(&crop.view_projection);
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for &world in points {
        let screen = native(world);
        lo = lo.min(screen);
        hi = hi.max(screen);
        let clip = camera * world.extend(1.);
        assert_eq!(clip.w, 1.);
        assert!(clip.x >= -1.0001 && clip.x <= 1.0001, "{clip:?}");
        assert!(clip.y >= -1.0001 && clip.y <= 1.0001, "{clip:?}");
        assert!((0.0..=1.0).contains(&clip.z), "WebGPU depth {clip:?}");
        let pixel = [
            (clip.x + 1.) * 0.5 * crop.size[0] as f32 + crop.rect[0] as f32,
            (1. - clip.y) * 0.5 * crop.size[1] as f32 + crop.rect[1] as f32,
        ];
        assert!((pixel[0] - screen.x).abs() < 0.001);
        assert!((pixel[1] - screen.y).abs() < 0.001);
    }
    assert_eq!(
        crop.rect,
        [
            lo.x.floor() as i32,
            lo.y.floor() as i32,
            hi.x.ceil() as i32 - lo.x.floor() as i32,
            hi.y.ceil() as i32 - lo.y.floor() as i32
        ]
    );
    assert_eq!(crop.size, [crop.rect[2] as u32, crop.rect[3] as u32]);
    assert_eq!(crop.native_z, [lo.z, hi.z]);
    // The native camera's positive Z axis approaches the viewer. Check depth
    // direction independently of where a particular fixture's vertices lie.
    let toward_viewer = basis().inverse().transform_vector3(Vec3::Z);
    let a = camera * points[0].extend(1.);
    let b = camera * (points[0] + toward_viewer).extend(1.);
    assert!(b.z < a.z);
}

fn shadow_points(scene: &ModelScene3d, pose: ModelAircraftPose3d) -> (f32, Vec<Vec3>) {
    let game = scene.game.as_ref().unwrap();
    let source = game
        .parts
        .iter()
        .find(|p| p.part == ModelPart::Shadow)
        .or_else(|| game.parts.iter().find(|p| p.part == ModelPart::Body))
        .unwrap();
    let mut bottom = f32::INFINITY;
    let mut sources = Vec::new();
    for index in source.instances.clone() {
        let p = primitive(scene, index).unwrap();
        if p.indices.is_empty() {
            continue;
        }
        let model = Mat4::from_cols_array(
            &scene
                .game_instance_pose(index, Some(0))
                .unwrap()
                .local_to_voxel,
        );
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for &point in &p.positions {
            lo = lo.min(Vec3::from_array(point));
            hi = hi.max(Vec3::from_array(point));
        }
        for x in [lo.x, hi.x] {
            for y in [lo.y, hi.y] {
                for z in [lo.z, hi.z] {
                    bottom = bottom.min(model.transform_point3(Vec3::new(x, y, z)).z);
                }
            }
        }
        sources.push((index, model));
    }
    let aircraft = ModelAircraftPose3d {
        ground_anchor: [0.; 2],
        shadow_bottom: bottom,
        ..pose
    }
    .matrices()
    .unwrap();
    let mut points = Vec::new();
    for (index, local) in sources {
        let model = aircraft.shadow_model_matrix(local.to_cols_array());
        let p = primitive(scene, index).unwrap();
        points.extend(
            p.indices
                .iter()
                .map(|&i| model.transform_point3(Vec3::from_array(p.positions[i as usize]))),
        );
    }
    (bottom, points)
}

#[test]
fn tilted_fly_named_parts_use_requested_frames_indexed_pixels_and_webgpu_depth() {
    let scene = load(glb(None, false, true));
    let (mut frames, mut visible) = arrays(&scene);
    let game = scene.game.as_ref().unwrap();
    assert_eq!(scene.instances.len(), 1);
    assert_eq!(game.instances.len(), 3);
    for (slot, part) in game.parts.iter().enumerate() {
        frames[slot] = match part.part {
            ModelPart::Body => Some(1),
            ModelPart::Turret(_) => Some(0),
            _ => None,
        };
    }
    for hidden in [None, Some(1)] {
        if let Some(i) = hidden {
            visible[i] = false;
        }
        let plan = plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false)
            .unwrap();
        assert_eq!(plan.pose.ground_anchor, [0.; 2]);
        assert_projection(
            plan.body.as_ref().unwrap(),
            &points(&scene, plan.pose, &frames, &visible),
        );
        let (bottom, shadow) = shadow_points(&scene, pose());
        assert_eq!(plan.pose.shadow_bottom, bottom);
        assert_projection(plan.shadow.as_ref().unwrap(), &shadow);
    }
}

#[test]
fn offset_parent_is_not_recentered_and_anchor_is_applied_only_by_compositor() {
    let shifted = load(glb(None, false, true));
    let origin = load(glb(None, false, false));
    let (frames, visible) = arrays(&shifted);
    let a =
        plan_aircraft_native_capture(&shifted, pose(), &frames, &visible, true, &|| false).unwrap();
    let b =
        plan_aircraft_native_capture(&origin, pose(), &frames, &visible, true, &|| false).unwrap();
    assert_ne!(
        a.body.as_ref().unwrap().rect[..2],
        b.body.as_ref().unwrap().rect[..2]
    );
    let c = plan_aircraft_native_capture(
        &shifted,
        ModelAircraftPose3d {
            ground_anchor: [-2400., 500.],
            shadow_bottom: -900.,
            ..pose()
        },
        &frames,
        &visible,
        true,
        &|| false,
    )
    .unwrap();
    assert_eq!(a, c);
}

#[test]
fn high_slope_17_keeps_native_level_shadow_and_tilted_body() {
    let scene = load(glb(Some(false), false, true));
    let (frames, visible) = arrays(&scene);
    let a = plan_aircraft_native_capture(
        &scene,
        ModelAircraftPose3d {
            ground_slope: 17,
            ..pose()
        },
        &frames,
        &visible,
        true,
        &|| false,
    )
    .unwrap();
    let b = plan_aircraft_native_capture(
        &scene,
        ModelAircraftPose3d {
            ground_slope: 0,
            ..pose()
        },
        &frames,
        &visible,
        true,
        &|| false,
    )
    .unwrap();
    assert_eq!(a.body, b.body);
    assert_eq!(a.shadow, b.shadow);
    assert_projection(
        a.body.as_ref().unwrap(),
        &points(&scene, a.pose, &frames, &visible),
    );
    assert_projection(a.shadow.as_ref().unwrap(), &shadow_points(&scene, a.pose).1);
}

#[test]
fn shadow_frame_zero_and_floor_include_unindexed_positions_without_body_visibility() {
    for named in [None, Some(false)] {
        let scene = load(glb(named, false, true));
        let (mut frames, visible) = arrays(&scene);
        let first =
            plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false)
                .unwrap();
        frames.fill(Some(0));
        let zero = plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false)
            .unwrap();
        assert_ne!(first.body, zero.body);
        assert_eq!(first.shadow, zero.shadow);
        assert_eq!(first.pose.shadow_bottom, zero.pose.shadow_bottom);
        let shadow_only = plan_aircraft_native_capture(
            &scene,
            pose(),
            &frames,
            &vec![false; visible.len()],
            true,
            &|| false,
        )
        .unwrap();
        assert!(shadow_only.body.is_none());
        assert_eq!(shadow_only.shadow, first.shadow);
        let no_shadow =
            plan_aircraft_native_capture(&scene, pose(), &frames, &visible, false, &|| false)
                .unwrap();
        assert!(no_shadow.shadow.is_none());
        let (bottom, shadow) = shadow_points(&scene, pose());
        assert_eq!(first.pose.shadow_bottom, bottom);
        assert_projection(first.shadow.as_ref().unwrap(), &shadow);
        let game = scene.game.as_ref().unwrap();
        let source = game
            .parts
            .iter()
            .find(|p| p.part == ModelPart::Shadow)
            .or_else(|| game.parts.iter().find(|p| p.part == ModelPart::Body))
            .unwrap();
        let mut indexed_bottom = f32::INFINITY;
        for i in source.instances.clone() {
            let p = primitive(&scene, i).unwrap();
            let m = Mat4::from_cols_array(
                &scene.game_instance_pose(i, Some(0)).unwrap().local_to_voxel,
            );
            for &j in &p.indices {
                indexed_bottom = indexed_bottom.min(
                    m.transform_point3(Vec3::from_array(p.positions[j as usize]))
                        .z,
                );
            }
        }
        assert!(
            bottom < indexed_bottom,
            "unreferenced low vertex must affect floor"
        );
    }
}

#[test]
fn named_empty_shadow_keeps_precedence_and_degenerate_indexed_pass_is_none() {
    let scene = load(glb(Some(true), false, true));
    let (frames, visible) = arrays(&scene);
    let plan =
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false).unwrap();
    assert!(plan.body.is_some());
    assert!(plan.shadow.is_none());
    let scene = load(glb(None, true, true));
    let (frames, mut visible) = arrays(&scene);
    visible.fill(false);
    visible[0] = true;
    let plan =
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false).unwrap();
    assert!(plan.body.is_none());
    assert!(plan.shadow.is_none());
}

#[test]
fn invalid_arrays_pose_metadata_indices_and_cooperative_cancellation_are_errors() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let mut scene = load(glb(None, false, true));
    let (frames, visible) = arrays(&scene);
    assert!(
        plan_aircraft_native_capture(
            &scene,
            pose(),
            &frames[..frames.len() - 1],
            &visible,
            true,
            &|| false
        )
        .is_err()
    );
    assert!(
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible[..1], true, &|| false)
            .is_err()
    );
    for bad in [
        ModelAircraftPose3d {
            pitch: f32::NAN,
            ..pose()
        },
        ModelAircraftPose3d {
            ground_slope: 21,
            ..pose()
        },
        ModelAircraftPose3d {
            ground_anchor: [f32::INFINITY, 0.],
            ..pose()
        },
    ] {
        assert!(
            plan_aircraft_native_capture(&scene, bad, &frames, &visible, true, &|| false).is_err()
        );
    }
    assert!(
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| true)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    let calls = Cell::new(0usize);
    let cancel = || {
        calls.set(calls.get() + 1);
        calls.get() >= 18
    };
    assert!(
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &cancel)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    let original = Arc::get_mut(&mut scene)
        .unwrap()
        .game
        .as_mut()
        .unwrap()
        .parts[0]
        .instances
        .clone();
    Arc::get_mut(&mut scene)
        .unwrap()
        .game
        .as_mut()
        .unwrap()
        .parts[0]
        .instances
        .end = usize::MAX;
    assert!(
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false).is_err()
    );
    Arc::get_mut(&mut scene)
        .unwrap()
        .game
        .as_mut()
        .unwrap()
        .parts[0]
        .instances = original;
    let model = Arc::get_mut(&mut Arc::get_mut(&mut scene).unwrap().model).unwrap();
    model.meshes[0].primitives[0].indices[0] = u32::MAX;
    assert!(
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false).is_err()
    );
}

#[test]
fn exact_integer_crop_limits_finite_domain_and_chunk_cancellation() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let scene = load(glb(None, false, true));
    let (frames, visible) = arrays(&scene);
    // Exercise the same limit helper with exact boundaries rather than an
    // approximate rotated fixture whose ceil edges can differ by one pixel.
    for (width, height, ok) in [
        (4096., 3906., true),
        (4096., 4096., false),
        (4097., 1., false),
    ] {
        let mut bounds = Bounds::default();
        bounds.add(Vec3::new(-0.25, 0.25, 4.)).unwrap();
        bounds.add(Vec3::new(width - 1., height, 4.)).unwrap();
        assert_eq!(bounds.crop(Mat4::IDENTITY).is_ok(), ok);
    }
    let mut flat = Bounds::default();
    flat.add(Vec3::new(0.25, 0.25, 0.)).unwrap();
    flat.add(Vec3::new(0.25, 10., 1.)).unwrap();
    assert!(flat.crop(Mat4::IDENTITY).unwrap().is_none());
    assert!(Bounds::default().crop(Mat4::IDENTITY).unwrap().is_none());
    assert!(Bounds::default().add(Vec3::splat(f32::NAN)).is_err());
    assert!(
        Bounds::default()
            .add(Vec3::splat(COORDINATE_MAX * 2.))
            .is_err()
    );
    let mut large = load(glb(None, false, true));
    let model = Arc::get_mut(&mut Arc::get_mut(&mut large).unwrap().model).unwrap();
    model.meshes[0].primitives[0].indices = vec![0; MODEL_INDICES_MAX + 3];
    let error = plan_aircraft_native_capture(&large, pose(), &frames, &visible, true, &|| false)
        .unwrap_err();
    assert!(error.to_string().contains("budget"));
    // A valid Backend-loaded large indexed primitive exercises cancellation
    // inside the chunked index pass, with checks before doing more work.
    let mut large = load(glb(None, false, true));
    let model = Arc::get_mut(&mut Arc::get_mut(&mut large).unwrap().model).unwrap();
    model.meshes[0].primitives[0].indices = vec![0; CHUNK * 12];
    let calls = Cell::new(0usize);
    let error = plan_aircraft_native_capture(&large, pose(), &frames, &visible, true, &|| {
        calls.set(calls.get() + 1);
        calls.get() >= 8
    })
    .unwrap_err();
    assert!(error.to_string().contains("cancelled"));
}

// Independent native reference: core part_bounds/mesh_bounds, not the planner's
// scanned Bounds helper. Multiply camera * raw world before projecting corners,
// exactly as pinned model_draw::Extents::add does.
fn reference_seed(
    scene: &ModelScene3d,
    pose: ModelAircraftPose3d,
    frames: &[Option<u32>],
    visible: &[bool],
    shadow: bool,
    force_local: bool,
) -> [i32; 4] {
    let game = scene.game.as_ref().unwrap();
    let aircraft = pose.matrices().unwrap();
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    let mut add = |matrix: Mat4, bounds: vera20k_core::assets::model_file::ModelBounds| {
        for corner in 0..8 {
            let point = Vec3::from_array(std::array::from_fn(|axis| {
                if corner & (1 << axis) == 0 {
                    bounds.min[axis]
                } else {
                    bounds.max[axis]
                }
            }));
            let point = matrix.transform_point3(point);
            for (axis, value) in [point.x, -point.y].into_iter().enumerate() {
                lo[axis] = lo[axis].min(value);
                hi[axis] = hi[axis].max(value);
            }
        }
    };
    let shadow_part = game
        .parts
        .iter()
        .find(|p| p.part == ModelPart::Shadow)
        .or_else(|| game.parts.iter().find(|p| p.part == ModelPart::Body))
        .unwrap()
        .part;
    for (slot, part) in game.parts.iter().enumerate() {
        if shadow && part.part != shadow_part {
            continue;
        }
        if !shadow
            && !part
                .instances
                .clone()
                .any(|i| visible[i] && !primitive(scene, i).unwrap().indices.is_empty())
        {
            continue;
        }
        let to_voxels = Mat4::from_cols_array(&game.gltf_to_voxels);
        let camera = if shadow {
            aircraft.shadow_projection_native
        } else {
            aircraft.native[super::super::model3d::ModelGroundMatrices3d::slot(part.part)]
        };
        if !shadow && !force_local && (part.clip.is_none() || frames[slot].is_none()) {
            if let Some(bounds) = scene.model.part_bounds(part.root_node) {
                add(camera * to_voxels, bounds);
            }
        } else {
            let mut nodes = HashSet::new();
            for index in part.instances.clone() {
                let instance = &game.instances[index];
                if nodes.insert(instance.node)
                    && let Some(bounds) = scene.model.mesh_bounds(instance.mesh)
                {
                    let frame = if shadow { Some(0) } else { frames[slot] };
                    let raw = Mat4::from_cols_array(
                        &scene.game_instance_pose(index, frame).unwrap().raw_world,
                    );
                    let model = if shadow {
                        camera * (to_voxels * raw)
                    } else {
                        (camera * to_voxels) * raw
                    };
                    add(model, bounds);
                }
            }
        }
    }
    native_draw_bounds_from_extents(lo, hi).unwrap()
}

#[test]
fn native_seed_uses_rest_part_world_box_but_posed_node_local_boxes() {
    let scene = load(glb(None, false, true));
    let (mut frames, visible) = arrays(&scene);
    for frame in [None, Some(0), Some(1)] {
        frames.fill(frame);
        let plan = plan_aircraft_native_capture(&scene, pose(), &frames, &visible, true, &|| false)
            .unwrap();
        let body = plan.body.as_ref().unwrap();
        assert_eq!(
            body.seed_rect,
            reference_seed(&scene, plan.pose, &frames, &visible, false, false)
        );
        assert_ne!(body.rect, body.seed_rect);
        assert_eq!(
            plan.shadow.as_ref().unwrap().seed_rect,
            reference_seed(&scene, plan.pose, &frames, &visible, true, false)
        );
        if frame.is_none() {
            // Offset/rotated parent makes the two box constructions observably
            // different: transforming the raw-world part AABB is not the same
            // as transforming each local mesh AABB at rest.
            assert_ne!(
                body.seed_rect,
                reference_seed(&scene, plan.pose, &frames, &visible, false, true)
            );
        }
    }
    // No selected clip is rest even when the caller supplies Some(frame).
    let bytes = glb(None, false, true);
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
    doc.as_object_mut().unwrap().remove("animations");
    let scene = load(wrap(doc, &bytes[28 + n..]));
    let (frames, visible) = arrays(&scene);
    let plan =
        plan_aircraft_native_capture(&scene, pose(), &frames, &visible, false, &|| false).unwrap();
    assert_eq!(
        plan.body.as_ref().unwrap().seed_rect,
        reference_seed(&scene, plan.pose, &frames, &visible, false, false)
    );
}

#[test]
fn native_seed_retains_empty_geometry_boxes_without_changing_gpu_crop_or_floor() {
    let bytes = glb(None, false, true);
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let mut doc: Value = serde_json::from_slice(&bytes[20..20 + n]).unwrap();
    // A no-index sibling primitive with a different POSITION accessor. It must
    // contribute to mesh_bounds (seed), not indexed pixels or GPU shadow floor.
    let mut bin = bytes[28 + n..].to_vec();
    let offset = bin.len();
    // Stay inside the original forward-Z range so ModelSize is unchanged.
    for value in [20.0f32, 15., -1., 25., 18., 1.] {
        bin.extend_from_slice(&value.to_le_bytes());
    }
    let view = doc["bufferViews"].as_array().unwrap().len();
    doc["bufferViews"].as_array_mut().unwrap().push(json!({
        "buffer":0, "byteOffset":offset, "byteLength":24
    }));
    let accessor = doc["accessors"].as_array().unwrap().len();
    doc["accessors"].as_array_mut().unwrap().push(json!({
        "bufferView":view, "componentType":5126, "count":2, "type":"VEC3"
    }));
    let mut extra = doc["meshes"][1]["primitives"][0].clone();
    extra["attributes"]["POSITION"] = json!(accessor);
    doc["meshes"][0]["primitives"]
        .as_array_mut()
        .unwrap()
        .push(extra);
    // A whole empty node is still part of core's rest-part and posed-node boxes.
    let node = doc["nodes"].as_array().unwrap().len();
    doc["nodes"].as_array_mut().unwrap().push(json!({
        "name":"EmptyGeometry", "mesh":1, "translation":[40,20,0]
    }));
    doc["nodes"][2]["children"]
        .as_array_mut()
        .unwrap()
        .push(json!(node));
    let augmented = load(wrap(doc, &bin));
    let original = load(glb(None, false, true));
    let (mut frames, mut visible) = arrays(&augmented);
    for frame in [None, Some(1)] {
        frames.fill(frame);
        let (mut base_frames, base_visible) = arrays(&original);
        base_frames.fill(frame);
        let base = plan_aircraft_native_capture(
            &original,
            pose(),
            &base_frames,
            &base_visible,
            true,
            &|| false,
        )
        .unwrap();
        // Empty primitive/node may be invisible; native seed keeps the whole
        // active part's metadata rather than rebuilding bounds from visible tris.
        for (i, instance) in augmented
            .game
            .as_ref()
            .unwrap()
            .instances
            .iter()
            .enumerate()
        {
            if instance.node == node || instance.primitive != 0 {
                visible[i] = false;
            }
        }
        let plan =
            plan_aircraft_native_capture(&augmented, pose(), &frames, &visible, true, &|| false)
                .unwrap();
        assert_eq!(
            plan.body.as_ref().unwrap().rect,
            base.body.as_ref().unwrap().rect
        );
        assert_eq!(
            plan.shadow.as_ref().unwrap().rect,
            base.shadow.as_ref().unwrap().rect
        );
        assert_eq!(plan.pose.shadow_bottom, base.pose.shadow_bottom);
        assert_ne!(
            plan.body.as_ref().unwrap().seed_rect,
            base.body.as_ref().unwrap().seed_rect
        );
        assert_eq!(
            plan.body.as_ref().unwrap().seed_rect,
            reference_seed(&augmented, plan.pose, &frames, &visible, false, false)
        );
        assert_eq!(
            plan.shadow.as_ref().unwrap().seed_rect,
            reference_seed(&augmented, plan.pose, &frames, &visible, true, false)
        );
    }
}

#[test]
fn native_seed_padding_is_not_tight_crop_padding_and_preserves_row_phase() {
    use ra2_map_voxel::native_z::{ZGradient, sprite_row_z};
    // Exact integer extents: native span+8 gives [-9,-9,18,18]. The tight
    // capture remains [-5,-5,10,10]; four rows are skipped when seeding it.
    let mut bounds = Bounds::default();
    bounds.add(Vec3::new(-5., -5., 0.)).unwrap();
    bounds.add(Vec3::new(5., 5., 0.)).unwrap();
    let crop = bounds.crop(Mat4::IDENTITY).unwrap().unwrap();
    assert_eq!(crop.rect, [-5, -5, 10, 10]);
    assert_eq!(crop.seed_rect, [-9, -9, 18, 18]);
    let offset = crop.rect[1] - crop.seed_rect[1];
    assert_eq!(sprite_row_z(ZGradient::Vertical, -9, 18, 0, offset), 32756);
    assert_eq!(sprite_row_z(ZGradient::Vertical, -5, 10, 0, 0), 32760);
    for y in 0..crop.rect[3] {
        assert_eq!(
            sprite_row_z(
                ZGradient::Vertical,
                crop.seed_rect[1],
                crop.seed_rect[3],
                0,
                offset + y
            ),
            sprite_row_z(ZGradient::Vertical, -9, 18, 0, 4 + y)
        );
    }
    // Fractional asymmetric extents exercise center/span truncation, not an
    // invented "expand tight crop by four" rule.
    let mut bounds = Bounds::default();
    bounds.add(Vec3::new(-5.75, -5.75, 0.)).unwrap();
    bounds.add(Vec3::new(5.5, 5.5, 0.)).unwrap();
    let crop = bounds.crop(Mat4::IDENTITY).unwrap().unwrap();
    assert_eq!(crop.rect, [-6, -6, 12, 12]);
    assert_eq!(crop.seed_rect, [-9, -9, 19, 19]);
    assert_ne!(crop.seed_rect, [-10, -10, 20, 20]);
}
