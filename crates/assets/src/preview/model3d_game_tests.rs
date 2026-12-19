//! Pure-helper tests against the pinned core; no filesystem/backend/UI route.
use super::*;
use serde_json::{Value, json};
use std::cell::Cell;
use vera20k_core::assets::model_file::test_glb::GlbBuilder;

fn positions(builder: &mut GlbBuilder) -> usize {
    builder.floats(&[-1., 0., -2., 1., 2., 2., 0., 1., 0.], "VEC3", 3)
}
fn static_model(nodes: Value) -> Model {
    let mut builder = GlbBuilder::default();
    let p = positions(&mut builder);
    Model::from_glb(&builder.build(json!({
        "nodes":nodes,
        "meshes":[{"primitives":[{"attributes":{"POSITION":p}}]}]
    })))
    .unwrap()
}
fn animated_model() -> Model {
    let mut builder = GlbBuilder::default();
    let p = positions(&mut builder);
    let times = builder.floats(&[0., 0.1, 0.1, 2.], "SCALAR", 1);
    let translations = builder.floats(
        &[10., 0., 0., 20., 0., 0., 30., 0., 0., 40., 0., 0.],
        "VEC3",
        3,
    );
    let other_times = builder.floats(&[0., 0.4, 1., 3.], "SCALAR", 1);
    let scales = builder.floats(&[1., 1., 1., 2., 2., 2., 3., 3., 3., 4., 4., 4.], "VEC3", 3);
    Model::from_glb(&builder.build(json!({
        "nodes":[{"translation":[7,8,9],"children":[1]}, {"name":"body","mesh":0}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":p}}]}],
        "animations":[{"name":"BoDy",
            "samplers":[{"input":times,"output":translations}, {"input":other_times,"output":scales}],
            "channels":[{"sampler":0,"target":{"node":0,"path":"translation"}},
                        {"sampler":1,"target":{"node":1,"path":"scale"}}]}]
    }))).unwrap()
}
fn assert_core_sample(layout: &GameModelLayout3d<'_>, part: ModelPart, frame: Option<u32>) {
    let sample = layout.sample_part(part, frame, &|| false).unwrap().unwrap();
    let expected_pose = layout
        .model()
        .part_clip(part)
        .zip(frame)
        .map(|(clip, frame)| (clip, layout.model().animations[clip].frame_time(frame)));
    assert_eq!(sample.pose.map(|p| (p.animation, p.seconds)), expected_pose);
    for draw in &sample.primitives {
        let expected = layout.model().world_matrix_at(draw.node, expected_pose);
        assert_eq!(draw.raw_world, expected);
        assert_eq!(
            draw.local_to_voxel,
            model_file::mul_matrix(&layout.gltf_to_voxels(), &expected)
        );
        for point in &layout.model().meshes[draw.mesh].primitives[draw.primitive].positions {
            let raw = model_file::transform_point(&expected, *point);
            let voxel = model_file::transform_point(&draw.local_to_voxel, *point);
            let root = model_file::transform_point(&layout.gltf_to_voxels(), raw);
            for axis in 0..3 {
                assert!((voxel[axis] - root[axis]).abs() < 1.0e-3);
            }
        }
    }
}

#[test]
fn game_layout_uses_named_parts_outside_default_scene_and_all_ancestors() {
    let mut builder = GlbBuilder::default();
    let p = positions(&mut builder);
    let model = Model::from_glb(&builder.build(json!({
        "scene":0,"scenes":[{"nodes":[0]}],
        "nodes":[{}, {"translation":[10,20,30],"children":[2]},
                 {"name":"body","mesh":0,"translation":[1,2,3]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":p}}]}]
    })))
    .unwrap();
    assert_eq!(model.roots, [0]);
    let layout = build_game_model_layout(&model, 256, &|| false).unwrap();
    assert_eq!(layout.part(ModelPart::Body).unwrap().root_node, 2);
    assert_eq!(layout.body_rest_bounds(), model.body_bounds().unwrap());
    let sample = layout
        .sample_part(ModelPart::Body, None, &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(&sample.primitives[0].raw_world[12..15], &[11., 22., 33.]);
    assert_core_sample(&layout, ModelPart::Body, None);
}

#[test]
fn game_shadow_prefers_named_shadow_and_falls_back_to_body_at_frame_zero() {
    let with_shadow = static_model(json!([
        {"name":"body","mesh":0}, {"name":"shadow","mesh":0,"translation":[0,0,5]}
    ]));
    let layout = build_game_model_layout(&with_shadow, 120, &|| false).unwrap();
    assert_eq!(layout.shadow_part(), Some(ModelPart::Shadow));
    let sample = layout.sample_shadow(&|| false).unwrap().unwrap();
    assert_eq!(sample.part, ModelPart::Shadow);
    assert_eq!(sample.requested_frame, Some(0));
    assert_eq!(sample.primitives[0].node, 1);
    assert_eq!(
        sample.pose, None,
        "a static shadow remains in literal rest pose"
    );

    let body_only = static_model(json!([{"name":"body","mesh":0,"translation":[0,0,3]}]));
    let layout = build_game_model_layout(&body_only, 120, &|| false).unwrap();
    assert_eq!(layout.shadow_part(), Some(ModelPart::Body));
    let sample = layout.sample_shadow(&|| false).unwrap().unwrap();
    assert_eq!(sample.part, ModelPart::Body);
    assert_eq!(sample.requested_frame, Some(0));
    assert_eq!(sample.primitives[0].node, 0);
}

#[test]
fn game_layout_first_alias_match_wins_and_other_named_subtrees_are_cut() {
    let model = static_model(json!([
        {"name":"body","children":[1,2,5,6]}, {"mesh":0},
        {"name":"TURRET","mesh":0,"children":[3,4]}, {"mesh":0},
        {"name":"barrel0","mesh":0}, {"name":"shadow","mesh":0},
        {"name":"BODY","mesh":0,"translation":[0,0,999]},
        {"name":"turret0","mesh":0,"translation":[0,0,999]}
    ]));
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(layout.parts().len(), 4);
    for part in layout.parts() {
        assert_eq!(Some(part.root_node), model.part(part.part));
        assert_eq!(part.rest_bounds, model.part_bounds(part.root_node));
    }
    let nodes = |part| {
        layout
            .part(part)
            .unwrap()
            .instances()
            .iter()
            .map(|p| p.node)
            .collect::<Vec<_>>()
    };
    assert_eq!(nodes(ModelPart::Body), [1]);
    assert_eq!(nodes(ModelPart::Turret(0)), [2, 3]);
    assert_eq!(nodes(ModelPart::Barrel(0)), [4]);
    assert_eq!(nodes(ModelPart::Shadow), [5]);
    assert!(
        layout
            .sample_part(ModelPart::Turret(1), Some(42), &|| false)
            .unwrap()
            .is_none()
    );
}

#[test]
fn game_layout_exposes_all_primitives_with_raw_and_voxel_matrices() {
    let mut builder = GlbBuilder::default();
    let p = positions(&mut builder);
    let model = Model::from_glb(&builder.build(json!({
        "nodes":[{"name":"body","mesh":0,"translation":[3,4,5]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":p}}, {"attributes":{"POSITION":p}}]}]
    })))
    .unwrap();
    let original = model.clone();
    let layout = build_game_model_layout(&model, 64, &|| false).unwrap();
    let refs = layout.part(ModelPart::Body).unwrap().instances();
    assert_eq!(refs.len(), 2);
    assert_eq!(
        refs[0],
        GamePrimitiveRef3d {
            node: 0,
            mesh: 0,
            primitive: 0
        }
    );
    assert_eq!(
        refs[1],
        GamePrimitiveRef3d {
            node: 0,
            mesh: 0,
            primitive: 1
        }
    );
    assert_core_sample(&layout, ModelPart::Body, None);
    assert_core_sample(&layout, ModelPart::Body, Some(123)); // no clip -> rest
    assert_eq!(model, original);
}

#[test]
fn game_size_uses_actual_body_world_vertices_not_transformed_local_box() {
    let mut builder = GlbBuilder::default();
    let p = builder.floats(&[0., 0., 0., 1., 0., 1., 0., 1., 1.], "VEC3", 3);
    let model = Model::from_glb(&builder.build(json!({
        "nodes":[{"name":"body","mesh":0,
            "matrix":[1,0,1,0, 0,1,-1,0, 0,0,1,0, 10,20,30,1]}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":p}}]}]
    })))
    .unwrap();
    let layout = build_game_model_layout(&model, 256, &|| false).unwrap();
    // Actual transformed z values: 30,32,30. Transforming an AABB instead
    // would include z=29 and incorrectly use length=3 rather than 2.
    assert_eq!(layout.body_rest_bounds().min[2], 30.);
    assert_eq!(layout.body_rest_bounds().max[2], 32.);
    let units = f64::from_bits(MODEL_UNITS_PER_LEPTON_BITS) as f32;
    assert_eq!(layout.scale(), 256.0 * units / 2.);
    assert_core_sample(&layout, ModelPart::Body, None);
}

#[test]
fn game_size_applies_zxy_once_and_never_recenters_origin() {
    let model = static_model(json!([
        {"translation":[10,20,30],"children":[1]},
        {"name":"body","mesh":0,"translation":[4,5,6],"scale":[2,3,4]},
        {"name":"turret","mesh":0,"scale":[1,1,200]}
    ]));
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    let bounds = model.body_bounds().unwrap();
    assert_eq!(bounds.max[2] - bounds.min[2], 16.);
    let units = f64::from_bits(MODEL_UNITS_PER_LEPTON_BITS) as f32;
    let scale = 120.0 * units / 16.;
    assert_eq!(layout.scale(), scale);
    assert_eq!(
        model_file::transform_point(&layout.gltf_to_voxels(), [1., 2., 3.]),
        [3. * scale, scale, 2. * scale]
    );
    let sample = layout
        .sample_part(ModelPart::Body, None, &|| false)
        .unwrap()
        .unwrap();
    let origin = model_file::transform_point(&sample.primitives[0].local_to_voxel, [0.; 3]);
    assert_eq!(origin, [36. * scale, 14. * scale, 25. * scale]);
    assert_core_sample(&layout, ModelPart::Body, None);
}

#[test]
fn game_frames_use_real_repeated_keys_first_longest_channel_and_modulo() {
    let model = animated_model();
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(model.animations[0].frame_count(), 4);
    for frame in [0, 1, 2, 3, 4, 5, u32::MAX] {
        assert_core_sample(&layout, ModelPart::Body, Some(frame));
    }
    let pose = layout
        .sample_part(ModelPart::Body, Some(2), &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(pose.pose.unwrap().seconds, 0.1); // NOT the second channel's 1.0
    assert_eq!(pose.primitives[0].raw_world[12], 30.); // last equal-time key
    let wrapped = layout
        .sample_part(ModelPart::Body, Some(5), &|| false)
        .unwrap()
        .unwrap();
    assert_eq!(wrapped.pose.unwrap().seconds, 0.1);
}

#[test]
fn game_none_is_literal_rest_not_clip_frame_zero() {
    let model = animated_model();
    let layout = build_game_model_layout(&model, 1, &|| false).unwrap();
    let rest = layout
        .sample_part(ModelPart::Body, None, &|| false)
        .unwrap()
        .unwrap();
    let zero = layout
        .sample_part(ModelPart::Body, Some(0), &|| false)
        .unwrap()
        .unwrap();
    assert!(rest.pose.is_none());
    assert_eq!(zero.pose.unwrap().seconds, 0.);
    assert_eq!(rest.primitives[0].raw_world[12], 7.);
    assert_eq!(zero.primitives[0].raw_world[12], 10.);
    assert_ne!(rest.primitives[0].raw_world, zero.primitives[0].raw_world);
    assert_core_sample(&layout, ModelPart::Body, None);
}

#[test]
fn game_part_clip_uses_exact_name_then_first_nonpart_clip_not_animation_zero() {
    let mut model = animated_model();
    let template = model.animations[0].clone();
    model.animations = vec![
        template.clone(),
        template.clone(),
        template.clone(),
        template,
    ];
    model.animations[0].name = Some("turret1".into());
    model.animations[1].name = Some("shared".into());
    model.animations[2].name = Some("body".into());
    model.animations[3].name = Some("fallback".into());
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(layout.part(ModelPart::Body).unwrap().clip, Some(2));
    assert_core_sample(&layout, ModelPart::Body, Some(3));
    drop(layout);
    model.animations[2].name = Some("barrel".into());
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(layout.part(ModelPart::Body).unwrap().clip, Some(1));
    drop(layout);
    model.animations.retain(|clip| {
        clip.name
            .as_deref()
            .and_then(ModelPart::from_name)
            .is_some()
    });
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(layout.part(ModelPart::Body).unwrap().clip, None);
    assert_core_sample(&layout, ModelPart::Body, Some(3));
}

#[test]
fn game_parts_are_sampled_independently_without_inferring_runtime_slots() {
    let mut model = animated_model();
    let mut turret = model.nodes[1].clone();
    turret.name = Some("turret".into());
    model.nodes.push(turret);
    model.parents.push(None);
    let mut clip = model.animations[0].clone();
    clip.name = Some("turret".into());
    for channel in &mut clip.channels {
        channel.node = 2;
    }
    model.animations.push(clip);
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_core_sample(&layout, ModelPart::Body, Some(1));
    assert_core_sample(&layout, ModelPart::Turret(0), Some(3));
    assert_eq!(
        layout
            .sample_part(ModelPart::Body, Some(1), &|| false)
            .unwrap()
            .unwrap()
            .pose
            .unwrap()
            .seconds,
        0.1
    );
    assert_eq!(
        layout
            .sample_part(ModelPart::Turret(0), Some(3), &|| false)
            .unwrap()
            .unwrap()
            .pose
            .unwrap()
            .seconds,
        2.
    );
}

#[test]
fn game_invalid_size_missing_body_and_zero_forward_length_are_refused() {
    let model = static_model(json!([{"name":"body","mesh":0}]));
    for size in [i32::MIN, -1, 0, 1537, i32::MAX] {
        assert!(
            format!(
                "{:#}",
                build_game_model_layout(&model, size, &|| false).unwrap_err()
            )
            .contains("ModelSize")
        );
    }
    assert!(build_game_model_layout(&model, 1, &|| false).is_ok());
    assert!(build_game_model_layout(&model, 1536, &|| false).is_ok());
    let unnamed = static_model(json!([{"mesh":0}]));
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&unnamed, 120, &|| false).unwrap_err()
        )
        .contains("named body")
    );
    let empty = static_model(json!([{"name":"body"}]));
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&empty, 120, &|| false).unwrap_err()
        )
        .contains("no vertices")
    );
    let mut flat = model.clone();
    for point in &mut flat.meshes[0].primitives[0].positions {
        point[2] = 7.;
    }
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&flat, 120, &|| false).unwrap_err()
        )
        .contains("positive body raw rest-world Z length")
    );
}

#[test]
fn game_layout_budgets_metadata_vertex_visits_keys_and_work() {
    let model = animated_model();
    for limits in [
        GameModelLimits3d {
            max_bytes: 0,
            ..Default::default()
        },
        GameModelLimits3d {
            max_vertex_visits: 2,
            ..Default::default()
        },
        GameModelLimits3d {
            max_animation_keys: 1,
            ..Default::default()
        },
        GameModelLimits3d {
            max_work: 0,
            ..Default::default()
        },
    ] {
        assert!(
            format!(
                "{:#}",
                build_game_model_layout_with_limits(&model, 120, limits, &|| false).unwrap_err()
            )
            .contains("budget")
        );
    }
    let baseline = build_game_model_layout(&model, 120, &|| false).unwrap();
    let limits = GameModelLimits3d {
        max_bytes: baseline.memory_bytes(),
        ..Default::default()
    };
    let tight = build_game_model_layout_with_limits(&model, 120, limits, &|| false).unwrap();
    assert!(
        format!(
            "{:#}",
            tight
                .sample_part(ModelPart::Body, Some(0), &|| false)
                .unwrap_err()
        )
        .contains("budget")
    );
}

#[test]
fn game_layout_hard_instance_cap_accepts_4096_and_rejects_4097() {
    let mut model = static_model(json!([{"name":"body","mesh":0}]));
    let primitive = model.meshes[0].primitives[0].clone();
    model.meshes[0].primitives = vec![primitive.clone(); GAME_MODEL_INSTANCES_MAX];
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(
        layout.part(ModelPart::Body).unwrap().instances().len(),
        4096
    );
    assert_eq!(
        layout
            .sample_part(ModelPart::Body, None, &|| false)
            .unwrap()
            .unwrap()
            .primitives
            .len(),
        4096
    );
    drop(layout);
    model.meshes[0].primitives.push(primitive);
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&model, 120, &|| false).unwrap_err()
        )
        .contains("instance limit exceeded (4096)")
    );
}

#[test]
fn game_layout_instance_cap_is_aggregate_across_named_parts() {
    let mut model = static_model(json!([
        {"name":"body","mesh":0}, {"name":"turret","mesh":0}
    ]));
    let primitive = model.meshes[0].primitives[0].clone();
    model.meshes[0].primitives = vec![primitive; GAME_MODEL_INSTANCES_MAX / 2];
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    assert_eq!(
        layout
            .parts()
            .iter()
            .map(|part| part.instances().len())
            .sum::<usize>(),
        GAME_MODEL_INSTANCES_MAX
    );
    drop(layout);
    // Add a named instance of the SAME shared mesh: geometry sharing does
    // not reset or bypass the aggregate primitive-instance limit.
    let mut barrel = model.nodes[1].clone();
    barrel.name = Some("barrel".into());
    model.nodes.push(barrel);
    model.parents.push(None);
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&model, 120, &|| false).unwrap_err()
        )
        .contains("instance limit exceeded (4096)")
    );
}

#[test]
fn game_layout_and_sample_cancellation_publish_nothing_and_allow_retry() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let model = animated_model();
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&model, 120, &|| true).unwrap_err()
        )
        .contains("cancelled")
    );
    let calls = Cell::new(0usize);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() >= 5
    };
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&model, 120, &cancelled).unwrap_err()
        )
        .contains("cancelled")
    );
    assert!(calls.get() >= 5);
    let layout = build_game_model_layout(&model, 120, &|| false).unwrap();
    let calls = Cell::new(0usize);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() >= 3
    };
    assert!(
        format!(
            "{:#}",
            layout
                .sample_part(ModelPart::Body, Some(0), &cancelled)
                .unwrap_err()
        )
        .contains("cancelled")
    );
    assert_core_sample(&layout, ModelPart::Body, Some(0));
}

#[test]
fn game_layout_refuses_mutated_invalid_parent_tables_and_nonaffine_nodes() {
    let model = static_model(json!([{"name":"body","mesh":0}]));
    let mut invalid = model.clone();
    invalid.parents.clear();
    assert!(build_game_model_layout(&invalid, 120, &|| false).is_err());
    let mut invalid = model.clone();
    invalid.parents[0] = Some(999);
    assert!(build_game_model_layout(&invalid, 120, &|| false).is_err());
    let mut invalid = model.clone();
    invalid.parents[0] = Some(0);
    invalid.nodes[0].children.push(0);
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&invalid, 120, &|| false).unwrap_err()
        )
        .contains("cycle")
    );
    let mut invalid = model.clone();
    let mut matrix = model_file::Trs::default().matrix();
    matrix[3] = 9.0e-6;
    invalid.nodes[0].transform = model_file::NodeTransform::Matrix(matrix);
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&invalid, 120, &|| false).unwrap_err()
        )
        .contains("strictly affine")
    );
    let mut invalid = model.clone();
    invalid.meshes[0].primitives[0].positions[0][0] = f32::NAN;
    assert!(
        format!(
            "{:#}",
            build_game_model_layout(&invalid, 120, &|| false).unwrap_err()
        )
        .contains("position")
    );
}

#[test]
fn game_sample_refuses_nonfinite_pose_instead_of_repairing_core_values() {
    let mut model = animated_model();
    // Finite raw key values can still yield a matrix outside preview range.
    model.animations[0].channels[1].values[3] = [1.0e7, 1.0e7, 1.0e7, 0.];
    let original = model.clone();
    let layout = build_game_model_layout(&model, 1536, &|| false).unwrap();
    let result = layout.sample_part(ModelPart::Body, Some(3), &|| false);
    // At t=2 the scale interpolates toward the last key; the combined
    // ModelSize matrix exceeds the explicit coordinate range.
    assert!(format!("{:#}", result.unwrap_err()).contains("preview range"));
    assert_eq!(model, original);
}
