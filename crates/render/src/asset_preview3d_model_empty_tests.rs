//! Empty primitives are retained in the DTO, but never become GPU draws.
use super::{tests::*, *};
use ra2_map_assets::preview::model3d::{
    GameModelInstance3d, GameModelMetadata3d, GameModelPart3d, ModelClip3d, ModelInstance3d,
    ModelPart,
};
use serde_json::json;
use vera20k_core::{
    assets::model_file::{
        AnimationChannel, AnimationPath, Interpolation, ModelAnimation, NodeTransform,
    },
    rules::art_data::ModelDecl,
};

/// Decode an actual GLB with [zero vertices, triangle, zero indices, zero vertices].
/// The second node is offscreen, distinguishing source index 5 from index 1.
fn mixed_scene() -> ModelScene3d {
    let bin: Vec<u8> = [-0.8f32, 0.4, -0.8, -0.8, 0.4, 0.8, 0.8, 0.4, 0.0]
        .into_iter()
        .flat_map(f32::to_le_bytes)
        .collect();
    let mut json = serde_json::to_vec(&json!({
        "asset": {"version": "2.0"},
        "buffers": [{"byteLength": bin.len()}],
        "bufferViews": [
            {"buffer": 0, "byteOffset": 0, "byteLength": bin.len()},
            {"buffer": 0, "byteOffset": bin.len(), "byteLength": 0}
        ],
        "accessors": [
            {"bufferView": 1, "componentType": 5126, "count": 0, "type": "VEC3"},
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5125, "count": 0, "type": "SCALAR"}
        ],
        "meshes": [{"primitives": [
            {"attributes": {"POSITION": 0}},
            {"attributes": {"POSITION": 1}},
            {"attributes": {"POSITION": 1}, "indices": 2},
            {"attributes": {"POSITION": 0}, "indices": 2}
        ]}],
        "nodes": [
            {"name": "body", "mesh": 0},
            {"name": "shadow", "mesh": 0, "translation": [0, 0, 2]}
        ],
        "scenes": [{"nodes": [0, 1]}], "scene": 0
    }))
    .unwrap();
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let mut glb = Vec::new();
    for word in [
        0x4654_6c67u32,
        2,
        (28 + json.len() + bin.len()) as u32,
        json.len() as u32,
        0x4e4f_534a,
    ] {
        glb.extend_from_slice(&word.to_le_bytes());
    }
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004e_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    let model = Model::from_glb(&glb).expect("locked core accepts empty primitive accessors");
    let mut source = scene();
    source.instances = (0..2)
        .flat_map(|node| {
            let model = &model;
            (0..4).map(move |primitive| ModelInstance3d {
                node,
                mesh: 0,
                primitive,
                rest_world: model.world_matrix_at(node, None),
                animation_bounds: Vec::new(),
            })
        })
        .collect();
    source.model = Arc::new(model);
    source
}

fn art_scene() -> ModelScene3d {
    let mut source = mixed_scene();
    let model = &source.model;
    source.game = Some(GameModelMetadata3d {
        art_root: "empty-test-art.ini".into(),
        art_section: "EMPTY_TEST".into(),
        declaration: ModelDecl {
            file: source.name.clone(),
            size: 1,
            voxels: None,
        },
        turret_offset: [0; 3],
        tilt_half_sizes: [1.0; 2],
        page_brightness: [0.5; 32],
        gltf_to_voxels: Mat4::from_cols_array_2d(&model_to_preview_matrix()).to_cols_array(),
        body_rest_bounds: model.part_bounds(0).unwrap(),
        parts: [ModelPart::Body, ModelPart::Shadow]
            .into_iter()
            .enumerate()
            .map(|(node, part)| GameModelPart3d {
                part,
                root_node: node,
                clip: None,
                frame_count: 0,
                rest_bounds: model.part_bounds(node),
                instances: node * 4..node * 4 + 4,
            })
            .collect(),
        instances: source
            .instances
            .iter()
            .map(|i| GameModelInstance3d {
                part: if i.node == 0 {
                    ModelPart::Body
                } else {
                    ModelPart::Shadow
                },
                node: i.node,
                mesh: i.mesh,
                primitive: i.primitive,
                rest_world: i.rest_world,
                animation_bounds: None,
            })
            .collect(),
        animation_bounds: None,
    });
    source
}

fn assert_no_drawable(source: &ModelScene3d) {
    let error = ModelPipeline::preflight(source, &wgpu::Limits::default()).unwrap_err();
    assert_eq!(error.to_string(), "GLB has no drawable triangles");
}

#[test]
fn model_empty_core_glb_planning_and_original_instance_budget() {
    let source = mixed_scene();
    let primitives = &source.model.meshes[0].primitives;
    assert!(primitives[0].positions.is_empty());
    assert_eq!(primitives[1].indices, [0, 1, 2]);
    assert_eq!(primitives[2].positions.len(), 3);
    assert!(primitives[2].indices.is_empty());
    assert!(primitives[3].indices.is_empty());
    let limits = wgpu::Limits::default();
    let p = plan(&source, &limits).unwrap();
    assert_eq!(p.primitives, BTreeMap::from([((0, 1), 0)]));
    assert_eq!(p.budget.primitives, 1);
    assert_eq!(p.budget.instances, 8);
    assert_eq!(p.budget.geometry_bytes, 3 * VERTEX_BYTES + 12);
    assert_eq!(p.budget.upload_scratch_bytes, 3 * (VERTEX_BYTES + 12));
    assert_eq!(
        p.budget.frame_bytes,
        8 * uniform_stride(&limits).unwrap() + MATERIAL_FRAME_BYTES
    );
    assert_eq!(
        p.budget.bytes,
        p.budget.geometry_bytes
            + p.budget.material_bytes
            + p.budget.texture_bytes
            + p.budget.frame_bytes * MAX_PREPARED_DRAWS as u64
    );
    for (index, primitive) in primitives.iter().enumerate() {
        assert_eq!(drawable_bounds(primitive).is_some(), index == 1);
    }
    let (raw, game) = plan_instances(&source, &p.primitives);
    assert!(game.is_empty());
    assert_eq!(raw.len(), 8);
    for (index, instance) in raw.iter().enumerate() {
        assert_eq!(instance.source_instance, index);
        assert_eq!(instance.node, index / 4);
        assert_eq!(instance.mesh, (index % 4 == 1).then_some(0));
    }
    let source = art_scene();
    let p = plan(&source, &limits).unwrap();
    let (_, game) = plan_instances(&source, &p.primitives);
    assert_eq!(game.len(), 8);
    for (index, instance) in game.iter().enumerate() {
        assert_eq!(instance.source_instance, index);
        assert_eq!(instance.part_slot, index / 4);
        assert_eq!(instance.mesh, (index % 4 == 1).then_some(0));
    }
    assert_eq!(
        p.budget.frame_bytes,
        16 * uniform_stride(&limits).unwrap() + MATERIAL_FRAME_BYTES
    );
}

#[test]
fn model_empty_all_empty_is_controlled_before_gpu_allocation() {
    let mut source = mixed_scene();
    for primitive in &mut Arc::make_mut(&mut source.model).meshes[0].primitives {
        primitive.indices.clear();
    }
    // Nonzero positions with no triangles is just as empty as zero vertices.
    assert_no_drawable(&source);
    source.instances.clear();
    assert_no_drawable(&source);
    let mut source = art_scene();
    for primitive in &mut Arc::make_mut(&mut source.model).meshes[0].primitives {
        primitive.indices.clear();
    }
    assert_no_drawable(&source);
    source.instances.clear();
    assert_no_drawable(&source); // ART-only table must not sneak through either.
}

#[test]
fn model_empty_does_not_weaken_attribute_index_or_reference_validation() {
    let limits = wgpu::Limits::default();
    let zero = mixed_scene().model.meshes[0].primitives[0].clone();
    let no_indices = mixed_scene().model.meshes[0].primitives[2].clone();
    // Both omitted and present-but-empty attributes are legal at POSITION count zero.
    let mut valid = zero.clone();
    valid.normals = Some(vec![]);
    valid.uvs = Some(vec![]);
    valid.colors = Some(vec![]);
    validate_primitive(&valid).unwrap();
    validate_primitive(&no_indices).unwrap();
    let mut bad_cases = Vec::new();
    let mut p = zero.clone();
    p.indices = vec![0, 0, 0];
    bad_cases.push(p);
    let mut p = zero.clone();
    p.indices = vec![0];
    bad_cases.push(p);
    let mut p = zero.clone();
    p.normals = Some(vec![[0.0; 3]]);
    bad_cases.push(p);
    let mut p = zero.clone();
    p.uvs = Some(vec![[0.0; 2]]);
    bad_cases.push(p);
    let mut p = zero;
    p.colors = Some(vec![[1.0; 4]]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.positions[0][0] = f32::NAN;
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.normals = Some(vec![[f32::INFINITY; 3]; 3]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.normals = Some(vec![[0.0; 3]; 2]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.uvs = Some(vec![[0.0; 2]; 2]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.uvs = Some(vec![[f32::NAN; 2]; 3]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.colors = Some(vec![[1.0; 4]; 2]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.colors = Some(vec![[f32::INFINITY; 4]; 3]);
    bad_cases.push(p);
    let mut p = no_indices.clone();
    p.colors = Some(vec![[1.1; 4]; 3]);
    bad_cases.push(p);
    let mut p = no_indices;
    p.indices = vec![0, 1, 3];
    bad_cases.push(p);
    let mut p = mixed_scene().model.meshes[0].primitives[2].clone();
    p.indices = vec![0]; // In-range index, but not a complete triangle.
    bad_cases.push(p);
    for (case, invalid) in bad_cases.into_iter().enumerate() {
        let mut source = mixed_scene();
        Arc::make_mut(&mut source.model).meshes[0].primitives[0] = invalid;
        let error = ModelPipeline::preflight(&source, &limits).unwrap_err();
        assert!(
            error.to_string().contains("invalid attributes"),
            "case {case}: {error}"
        );
    }
    for case in 0..7 {
        let mut source = mixed_scene();
        match case {
            0 => Arc::make_mut(&mut source.model).meshes[0].primitives[0].material = Some(999),
            1 | 2 => {
                let model = Arc::make_mut(&mut source.model);
                model.materials = scene().model.materials.clone();
                model.meshes[0].primitives[0].material = Some(0);
                if case == 1 {
                    model.materials[0].base_color_factor[0] = f32::NAN;
                } else {
                    model.materials[0].base_color_texture = Some(TextureRef { image: 999 });
                }
            }
            3 => source.instances[0].node = 999,
            4 => source.instances[0].mesh = 999,
            5 => source.instances[0].primitive = 999,
            6 => source.instances[0].rest_world[0] = f32::NAN,
            _ => unreachable!(),
        }
        assert!(
            ModelPipeline::preflight(&source, &limits).is_err(),
            "case {case}"
        );
    }
    let mut source = art_scene();
    source.game.as_mut().unwrap().parts[1].instances.start = 3;
    assert!(ModelPipeline::preflight(&source, &limits).is_err());
    let mut source = art_scene();
    source.game.as_mut().unwrap().instances[4].primitive = 999;
    assert!(ModelPipeline::preflight(&source, &limits).is_err());
}

#[test]
fn model_empty_instances_still_count_toward_bounded_work() {
    let limits = wgpu::Limits::default();
    let mut source = mixed_scene();
    let empty = source.instances[0].clone();
    let triangle = source.instances[1].clone();
    source.instances = vec![empty.clone(); MAX_INSTANCES];
    source.instances[MAX_INSTANCES - 1] = triangle;
    assert_eq!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap()
            .instances,
        MAX_INSTANCES
    );
    source.instances.push(empty);
    assert!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap_err()
            .to_string()
            .contains("instance count")
    );

    // The raw and ART tables can each be within their cap while their union
    // references too many unique primitives. Empty primitives count here too.
    let mut source = art_scene();
    let model = Arc::make_mut(&mut source.model);
    let empty = model.meshes[0].primitives[0].clone();
    let triangle = model.meshes[0].primitives[1].clone();
    model.meshes[0].primitives = vec![empty; MAX_PRIMITIVES + 1];
    model.meshes[0].primitives[0] = triangle;
    let mut instance = source.instances[0].clone();
    instance.primitive = 0;
    source.instances = (0..MAX_PRIMITIVES)
        .map(|primitive| ModelInstance3d {
            primitive,
            ..instance.clone()
        })
        .collect();
    let game = source.game.as_mut().unwrap();
    game.parts.truncate(1);
    game.parts[0].instances = 0..1;
    game.instances.truncate(1);
    game.instances[0].primitive = MAX_PRIMITIVES;
    assert!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap_err()
            .to_string()
            .contains("unique primitive")
    );
}

fn capture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
    gpu: &GpuModel,
    frame: &ModelFrame<'_>,
    options: &ModelMaterialOptions,
) -> (Vec<u8>, Vec<(usize, u32)>, usize) {
    let (draws, shadows) = {
        let draw = pipeline
            .prepare_with_materials(device, gpu, frame, options)
            .unwrap();
        (draw.instances.clone(), draw.shadow_instances.len())
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    let capture = encode_capture_with_materials(
        device,
        &mut encoder,
        pipeline,
        gpu,
        frame,
        wgpu::Color::TRANSPARENT,
        options,
    );
    let image = finish_captures(device, queue, encoder, vec![capture])
        .pop()
        .unwrap();
    (image, draws, shadows)
}

#[test]
#[ignore = "requires GPU adapter; mixed core GLB, raw/ART visibility identity, empty upload and parent animation"]
fn gpu_model_empty_mixed_raw_and_art_keep_source_indices() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    let options = ModelMaterialOptions::default();
    for art in [false, true] {
        let source = if art { art_scene() } else { mixed_scene() };
        let gpu = pipeline.upload(&device, &queue, Arc::new(source)).unwrap();
        assert_eq!(gpu.meshes.len(), 1);
        assert_eq!(gpu.instances.len(), 8);
        assert_eq!(gpu.game_instances.len(), if art { 8 } else { 0 });
        assert_eq!(gpu.meshes[0].vertices.size(), 3 * VERTEX_BYTES);
        assert_eq!(gpu.meshes[0].indices.size(), 12);
        let stride = gpu.uniform_stride as u32;
        let mut f = frame();
        if art {
            f.game_frames = Some(&[None, None]);
        }
        let (visible, draws, shadows) = capture(&device, &queue, &pipeline, &gpu, &f, &options);
        assert_eq!(draws, [(0, stride), (0, 5 * stride)]);
        assert_eq!(shadows, 0);
        assert_eq!(center(&visible), [255; 4]);
        for mask in [
            &[false, true, false, false, false, false, false, false][..],
            &[false][..], // Missing later entries remain visible at their original index.
        ] {
            f.visible = mask;
            let (image, _, _) = capture(&device, &queue, &pipeline, &gpu, &f, &options);
            assert_eq!(image, visible);
        }
        f.visible = &[true, false, true, true, true, false, true, true];
        let (hidden, draws, _) = capture(&device, &queue, &pipeline, &gpu, &f, &options);
        assert!(draws.is_empty());
        assert!(hidden.iter().all(|&byte| byte == 0));
        // Selecting only source 5 must sample node 1, not compacted source 1.
        f.visible = &[false, false, false, false, false, true, false, false];
        let (offscreen, draws, _) = capture(&device, &queue, &pipeline, &gpu, &f, &options);
        assert_eq!(draws, [(0, 5 * stride)]);
        assert!(offscreen.iter().all(|&byte| byte == 0));
    }
    // One mode may have no drawable instances even when the shared GPU scene
    // has geometry for the other mode. Its uniform slab must still be valid.
    let mut source = art_scene();
    source.instances.retain(|i| i.primitive != 1);
    let gpu = pipeline.upload(&device, &queue, Arc::new(source)).unwrap();
    let (image, draws, _) = capture(&device, &queue, &pipeline, &gpu, &frame(), &options);
    assert!(draws.is_empty());
    assert!(image.iter().all(|&byte| byte == 0));
    let mut source = mixed_scene();
    for p in &mut Arc::make_mut(&mut source.model).meshes[0].primitives {
        p.indices.clear();
    }
    assert_eq!(
        pipeline
            .upload(&device, &queue, Arc::new(source))
            .err()
            .unwrap()
            .to_string(),
        "GLB has no drawable triangles"
    );
    gpu_empty_parent_animation(&device, &queue, &pipeline);
    let error = gpu_wait(validation.pop());
    assert!(error.is_none(), "empty primitive GPU validation: {error:?}");
}

fn gpu_empty_parent_animation(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
) {
    let mut source = art_scene();
    let model = Arc::make_mut(&mut source.model);
    // Parent keeps only no-draw primitives; child keeps a drawable primitive.
    let mut empty_mesh = model.meshes[0].clone();
    empty_mesh.primitives[1].indices.clear();
    model.meshes.push(empty_mesh);
    model.nodes[0].mesh = Some(1);
    model.nodes[0].children = vec![1];
    model.nodes[1].transform = NodeTransform::Trs(Default::default());
    model.parents[1] = Some(0);
    model.roots = vec![0];
    model.animations.push(ModelAnimation {
        name: Some("empty parent".into()),
        duration: 1.0,
        channels: vec![AnimationChannel {
            node: 0,
            path: AnimationPath::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![[0.0; 4], [0.0, 0.0, 4.0, 0.0]],
        }],
    });
    for instance in &mut source.instances {
        if instance.node == 0 {
            instance.mesh = 1;
        }
        instance.rest_world = model.world_matrix_at(instance.node, None);
    }
    let game = source.game.as_mut().unwrap();
    game.parts[1].clip = Some(0);
    game.parts[1].frame_count = 2;
    for instance in &mut game.instances {
        if instance.node == 0 {
            instance.mesh = 1;
        }
        instance.rest_world = model.world_matrix_at(instance.node, None);
    }
    source.clips.push(ModelClip3d {
        animation: 0,
        name: None,
        frame_times: vec![0.0, 1.0],
        time_range: [0.0, 1.0],
        duration: 1.0,
    });
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut f = frame();
    f.clip_index = Some(0);
    f.visible = &[false, false, false, false, false, true, false, false];
    let (rest, draws, _) = capture(device, queue, pipeline, &gpu, &f, &Default::default());
    assert_eq!(draws, [(0, 5 * gpu.uniform_stride as u32)]);
    assert_eq!(center(&rest), [255; 4]);
    f.seconds = 0.5;
    let (moved, _, _) = capture(device, queue, pipeline, &gpu, &f, &Default::default());
    assert!(
        moved.iter().all(|&byte| byte == 0),
        "empty parent still moves the drawable child"
    );
    f.clip_index = None;
    f.game_frames = Some(&[None, Some(1)]);
    let (art_moved, _, _) = capture(device, queue, pipeline, &gpu, &f, &Default::default());
    assert_eq!(
        art_moved, moved,
        "ART sampling also retains empty ancestors"
    );
    f.game_frames = Some(&[None, Some(0)]);
    let (art_rest, _, _) = capture(device, queue, pipeline, &gpu, &f, &Default::default());
    assert_eq!(art_rest, rest);
}

#[test]
#[ignore = "requires GPU adapter; empty Shadow/Body sources, drawable-only bottom and frame-zero source identity"]
fn gpu_model_empty_art_shadow_skips_empty_sources_and_bounds() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    // A tilted native basis makes shadow-bottom pollution observable in XY,
    // unlike an identity basis which discards height without moving coverage.
    let basis = Mat4::from_rotation_y(std::f32::consts::FRAC_PI_4);
    let options = ModelMaterialOptions {
        game_lighting: Some(GameModelLighting {
            native_from_preview: basis.to_cols_array_2d(),
            draw_viewer_native: [0.0, 0.0, 1.0],
            page_brightness: [0.5; 32],
            mode: GameModelLightMode::Unit,
        }),
        ..Default::default()
    };
    let mut source = art_scene();
    let model = Arc::make_mut(&mut source.model);
    model.nodes[0].transform =
        NodeTransform::Matrix(Mat4::from_translation(Vec3::new(0.0, 0.0, 4.0)).to_cols_array());
    model.nodes[1].transform = NodeTransform::Trs(Default::default());
    model.animations.push(ModelAnimation {
        name: Some("shadow0".into()),
        duration: 1.0,
        channels: vec![AnimationChannel {
            node: 1,
            path: AnimationPath::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![[0.0; 4], [0.0, 0.0, 4.0, 0.0]],
        }],
    });
    // A zero-triangle sibling must not drag the visual shadow bottom down.
    model.meshes[0].primitives[2].positions[0][1] = -1000.0;
    assert_eq!(model.mesh_bounds(0).unwrap().min[1], -1000.0); // core semantics unchanged
    let game = source.game.as_mut().unwrap();
    game.parts[1].clip = Some(0);
    game.parts[1].frame_count = 2;
    for instance in &mut game.instances {
        instance.rest_world = model.world_matrix_at(instance.node, None);
    }
    for instance in &mut source.instances {
        instance.rest_world = model.world_matrix_at(instance.node, None);
    }
    let mut f = frame();
    f.style = Style3d::Game;
    let light = basis
        .inverse()
        .transform_vector3(Vec3::new(f32::from_bits(0x403f_fff1), 0.0, 0.0));
    f.view_projection =
        Mat4::from_translation(-light + Vec3::new(-0.2, 0.0, 0.3)).to_cols_array_2d();
    f.game_frames = Some(&[None, Some(1)]);
    f.visible = &[false; 8]; // Shadow remains independent of body visibility.
    let source = Arc::new(source);
    let gpu = pipeline.upload(&device, &queue, source.clone()).unwrap();
    let (shadow, draws, shadows) = capture(&device, &queue, &pipeline, &gpu, &f, &options);
    assert!(draws.is_empty());
    assert_eq!(shadows, 1);
    assert!(
        center(&shadow)[3].abs_diff(128) <= 1,
        "frame-zero shadow: {:?}",
        center(&shadow)
    );
    f.game_frames = Some(&[None, Some(0)]);
    let (frame_zero, _, _) = capture(&device, &queue, &pipeline, &gpu, &f, &options);
    assert_eq!(shadow, frame_zero);

    drop(gpu);
    let mut source = Arc::try_unwrap(source).unwrap();
    // A declared but entirely empty Shadow does NOT fall back to Body or ask
    // for nonexistent mesh bounds. Body still makes the model uploadable.
    let model = Arc::make_mut(&mut source.model);
    let mut empty_mesh = model.meshes[0].clone();
    for p in &mut empty_mesh.primitives {
        p.indices.clear();
    }
    model.meshes.push(empty_mesh);
    model.nodes[1].mesh = Some(1);
    for i in source.instances.iter_mut().filter(|i| i.node == 1) {
        i.mesh = 1;
    }
    for i in source
        .game
        .as_mut()
        .unwrap()
        .instances
        .iter_mut()
        .filter(|i| i.node == 1)
    {
        i.mesh = 1;
    }
    for zero_vertices in [false, true] {
        if zero_vertices {
            for p in &mut Arc::make_mut(&mut source.model).meshes[1].primitives {
                p.positions.clear();
            }
            assert!(source.model.mesh_bounds(1).is_none());
        }
        let shared = Arc::new(source);
        let gpu = pipeline.upload(&device, &queue, shared.clone()).unwrap();
        let (empty_shadow, draws, shadows) =
            capture(&device, &queue, &pipeline, &gpu, &f, &options);
        assert!(draws.is_empty());
        assert_eq!(shadows, 0);
        assert!(empty_shadow.iter().all(|&byte| byte == 0));
        drop(gpu);
        source = Arc::try_unwrap(shared).unwrap();
    }
    let error = gpu_wait(validation.pop());
    assert!(
        error.is_none(),
        "empty ART shadow GPU validation: {error:?}"
    );
}
