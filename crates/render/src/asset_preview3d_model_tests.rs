use super::*;
use glam::Vec3;
use ra2_map_assets::preview::model3d::{ModelClip3d, ModelInstance3d, ModelSidecars3d};
use vera20k_core::assets::model_file::{
    AnimationChannel, AnimationPath, Interpolation, ModelAnimation, ModelImage, ModelMesh,
    ModelNode, NodeTransform, TextureRef, Trs,
};

fn material() -> ModelMaterial {
    ModelMaterial {
        base_color_factor: [1.0; 4],
        base_color_texture: Some(TextureRef { image: 0 }),
        normal_texture: None,
        emissive_factor: [0.0; 3],
        emissive_texture: None,
        alpha_mode: AlphaMode::Opaque,
        alpha_cutoff: 0.5,
    }
}
fn primitive() -> ModelPrimitive {
    // Inverse of the preview root: preview (x,y,z) -> raw (y,z,x).
    ModelPrimitive {
        positions: vec![[-0.8, 0.4, -0.8], [-0.8, 0.4, 0.8], [0.8, 0.4, 0.0]],
        normals: Some(vec![[0.0, 1.0, 0.0]; 3]),
        uvs: Some(vec![[0.5; 2]; 3]),
        colors: Some(vec![[1.0; 4]; 3]),
        indices: vec![0, 1, 2],
        material: Some(0),
    }
}
pub(super) fn scene() -> ModelScene3d {
    let model = Model {
        nodes: vec![
            ModelNode {
                name: None,
                transform: NodeTransform::Trs(Trs::default()),
                children: vec![],
                mesh: Some(0),
            },
            ModelNode {
                name: None,
                transform: NodeTransform::Trs(Trs::default()),
                children: vec![],
                mesh: Some(0),
            },
        ],
        parents: vec![None, None],
        roots: vec![0, 1],
        meshes: vec![ModelMesh {
            name: None,
            primitives: vec![primitive()],
        }],
        materials: vec![material()],
        images: vec![ModelImage {
            width: 1,
            height: 1,
            rgba: vec![128, 64, 32, 255],
        }],
        animations: vec![],
    };
    ModelScene3d {
        game: None,
        name: "GPU material fixture.glb".into(),
        source: "test fixture".into(),
        instances: (0..2)
            .map(|node| ModelInstance3d {
                node,
                mesh: 0,
                primitive: 0,
                rest_world: model.world_matrix_at(node, None),
                animation_bounds: Vec::new(),
            })
            .collect(),
        model: Arc::new(model),
        clips: vec![],
        rest_bounds: None,
        animation_bounds: None,
        sidecars: ModelSidecars3d::default(),
        dependencies: vec![],
        warnings: vec![],
        memory_bytes: 0,
    }
}
pub(super) fn frame() -> ModelFrame<'static> {
    ModelFrame {
        view_projection: Mat4::IDENTITY.to_cols_array_2d(),
        eye: [0.0, 0.0, 2.0],
        light_direction: [0.0, 0.0, 1.0],
        light_intensity: 1.0,
        ambient: 0.25,
        style: Style3d::Unlit,
        clip_index: None,
        seconds: 0.0,
        game_frames: None,
        visible: &[],
    }
}

#[test]
fn model_schema_and_private_frame_reservation() {
    assert_eq!(VERTEX_BYTES, 48);
    assert_eq!(UNIFORM_BYTES, 240);
    assert_eq!(MATERIAL_BYTES, 64);
    assert_eq!(MATERIAL_FRAME_BYTES, 464);
    let scene = scene();
    let limits = wgpu::Limits::default();
    let budget = ModelPipeline::preflight(&scene, &limits).unwrap();
    assert_eq!(
        (
            budget.primitives,
            budget.materials,
            budget.textures,
            budget.instances
        ),
        (1, 2, 4, 2)
    );
    assert_eq!(budget.geometry_bytes, 3 * 48 + 3 * 4);
    assert_eq!(budget.material_bytes, 2 * 64);
    assert_eq!(budget.texture_bytes, 12 + 4);
    assert_eq!(budget.upload_scratch_bytes, 3 * 48);
    assert_eq!(
        budget.frame_bytes,
        2 * uniform_stride(&limits).unwrap() + MATERIAL_FRAME_BYTES
    );
    assert_eq!(
        budget.bytes,
        budget.geometry_bytes
            + budget.material_bytes
            + budget.texture_bytes
            + budget.frame_bytes * MAX_PREPARED_DRAWS as u64
    );
    let mut one = scene;
    one.instances.truncate(1);
    let single = ModelPipeline::preflight(&one, &limits).unwrap();
    // More nodes only increase pose storage, never geometry/material/texture.
    assert_eq!(single.geometry_bytes, budget.geometry_bytes);
    assert_eq!(single.material_bytes, budget.material_bytes);
    assert_eq!(single.texture_bytes, budget.texture_bytes);
    assert_eq!(
        (single.frame_bytes - MATERIAL_FRAME_BYTES) * 2 + MATERIAL_FRAME_BYTES,
        budget.frame_bytes
    );
}

#[test]
fn model_root_and_inverse_transpose_preserve_tangent_orthogonality() {
    let root = Mat4::from_cols_array_2d(&model_to_preview_matrix());
    assert_eq!(
        root.transform_point3(Vec3::new(2.0, 3.0, 5.0)),
        Vec3::new(5.0, 2.0, 3.0)
    );
    assert_eq!(root.determinant(), 1.0);
    let raw = Mat4::from_translation(Vec3::new(4.0, -3.0, 2.0))
        * Mat4::from_rotation_z(0.6)
        * Mat4::from_scale(Vec3::new(-2.0, 3.0, 0.25));
    let (model, normal) = checked_matrices(raw.to_cols_array()).unwrap();
    let model = Mat4::from_cols_array_2d(&model);
    let normal = Mat3::from_mat4(Mat4::from_cols_array_2d(&normal));
    assert!(model.abs_diff_eq(root * raw, 1.0e-6));
    let tangent = Vec3::new(1.0, -1.0, 0.0).normalize();
    let source_normal = Vec3::new(1.0, 1.0, 1.0).normalize();
    let transformed_tangent = model.transform_vector3(tangent).normalize();
    let transformed_normal = (normal * source_normal).normalize();
    assert!(transformed_tangent.dot(transformed_normal).abs() < 1.0e-5);
    let expected = (Mat3::from_mat4(root * raw).inverse().transpose() * source_normal).normalize();
    assert!(transformed_normal.abs_diff_eq(expected, 1.0e-5));
    // A model-matrix normal would fail the preceding orthogonality assertion.
    let wrong = model.transform_vector3(source_normal).normalize();
    assert!(wrong.dot(transformed_tangent).abs() > 0.05);
}

#[test]
fn model_extreme_nonuniform_normals_and_invalid_matrices() {
    let raw = Mat4::from_scale(Vec3::new(1.0e7, 1.0e-20, -1.0e-10));
    let (_, normal) = checked_matrices(raw.to_cols_array()).unwrap();
    assert!(normal.iter().flatten().all(|x| x.is_finite()));
    let normal = Mat3::from_mat4(Mat4::from_cols_array_2d(&normal));
    assert!((normal * Vec3::Y).normalize().abs_diff_eq(Vec3::Z, 1.0e-6));
    assert!((normal * Vec3::Z).normalize().abs_diff_eq(-Vec3::X, 1.0e-6));
    assert!(checked_matrices(Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0)).to_cols_array()).is_err());
    let mut invalid = Mat4::IDENTITY.to_cols_array();
    invalid[3] = 0.1;
    assert!(checked_matrices(invalid).is_err());
    invalid[3] = 0.0;
    invalid[12] = f32::NAN;
    assert!(checked_matrices(invalid).is_err());
    invalid[12] = 1.0e8;
    assert!(checked_matrices(invalid).is_err());
}

#[test]
fn model_alpha_modes_keep_core_cutoff_boundary() {
    let mut material = material();
    material.base_color_factor[3] = 0.125;
    material.alpha_cutoff = 0.75;
    assert_eq!(material_uniform(Some(&material)).alpha[..2], [0.0, 0.0]);
    material.alpha_mode = AlphaMode::Mask;
    assert_eq!(material_uniform(Some(&material)).alpha[..2], [1.0, 0.75]);
    material.alpha_cutoff = 2.0;
    assert_eq!(material_uniform(Some(&material)).alpha[..2], [1.0, 2.0]);
    let mut source = scene();
    *Arc::make_mut(&mut source.model)
        .materials
        .get_mut(0)
        .unwrap() = material.clone();
    assert!(ModelPipeline::preflight(&source, &wgpu::Limits::default()).is_ok());
    Arc::make_mut(&mut source.model).materials[0].alpha_cutoff = -0.1;
    assert!(ModelPipeline::preflight(&source, &wgpu::Limits::default()).is_err());
    material.alpha_mode = AlphaMode::Blend;
    assert_eq!(material_uniform(Some(&material)).alpha[..2], [1.0, 0.5]);
    assert_eq!(material_uniform(Some(&material)).factor[3], 0.125);
    assert_eq!(material_uniform(None).factor, [1.0; 4]);
}

#[test]
fn model_limits_checked_sizes_and_decoded_image_contract() {
    let limits = wgpu::Limits::default();
    assert!(ModelPipeline::check_support(&limits).is_ok());
    let cases: [fn(&mut wgpu::Limits); 12] = [
        |l| l.max_bind_groups = 1,
        |l| l.max_bind_groups_plus_vertex_buffers = 2,
        |l| l.max_bindings_per_bind_group = 5,
        |l| l.max_dynamic_uniform_buffers_per_pipeline_layout = 0,
        |l| l.max_uniform_buffers_per_shader_stage = 2,
        |l| l.max_uniform_buffer_binding_size = 271,
        |l| l.max_vertex_buffers = 0,
        |l| l.max_vertex_attributes = 3,
        |l| l.max_vertex_buffer_array_stride = 47,
        |l| l.max_inter_stage_shader_variables = 3,
        |l| l.max_sampled_textures_per_shader_stage = 3,
        |l| l.max_samplers_per_shader_stage = 0,
    ];
    for change in cases {
        let mut low = limits.clone();
        change(&mut low);
        assert!(ModelPipeline::preflight(&scene(), &low).is_err());
    }
    assert!(checked_add(u64::MAX, 1).is_err());
    assert!(checked_size(2, u64::MAX, "test").is_err());
    assert_eq!(checked_image_bytes(3, 2, 24, &limits).unwrap(), 24);
    assert!(checked_image_bytes(0, 1, 0, &limits).is_err());
    assert!(checked_image_bytes(3, 2, 23, &limits).is_err());
    assert!(checked_image_bytes(limits.max_texture_dimension_2d + 1, 1, 4, &limits).is_err());
    let mut low = limits.clone();
    low.max_buffer_size = 256;
    assert!(ModelPipeline::preflight(&scene(), &low).is_err());
    let mut low = limits.clone();
    low.min_uniform_buffer_offset_alignment = 0;
    assert!(ModelPipeline::preflight(&scene(), &low).is_err());
    // Enormous alignment exhausts the combined frame reservation without
    // allocating the slab, even though geometry and textures are tiny.
    let mut low = limits;
    low.min_uniform_buffer_offset_alignment = 16 * 1024 * 1024;
    assert!(
        ModelPipeline::preflight(&scene(), &low)
            .unwrap_err()
            .to_string()
            .contains("128 MiB")
    );
}

#[test]
fn model_invalid_geometry_material_texture_and_instance_rejected() {
    let limits = wgpu::Limits::default();
    let mut bad = scene();
    Arc::make_mut(&mut bad.model).meshes[0].primitives[0].indices[2] = 999;
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    Arc::make_mut(&mut bad.model).meshes[0].primitives[0].uvs = Some(vec![]);
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    Arc::make_mut(&mut bad.model).materials[0].base_color_factor[0] = f32::INFINITY;
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    Arc::make_mut(&mut bad.model).materials[0].base_color_texture = Some(TextureRef { image: 99 });
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    Arc::make_mut(&mut bad.model).images[0].rgba.pop();
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    bad.instances[0].mesh = 99;
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    bad.instances[0].node = 99;
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
    let mut bad = scene();
    let instance = bad.instances[0].clone();
    bad.instances = vec![instance; MAX_INSTANCES + 1];
    assert!(ModelPipeline::preflight(&bad, &limits).is_err());
}

#[test]
fn model_material_and_texture_descriptor_caps_precede_gpu_allocation() {
    let limits = wgpu::Limits::default();
    let mut source = scene();
    source.instances.clear();
    {
        let model = Arc::make_mut(&mut source.model);
        model.meshes[0].primitives.clear();
        model.materials.clear();
        for index in 0..MAX_MATERIALS {
            let mut p = primitive();
            p.material = Some(index);
            model.meshes[0].primitives.push(p);
            let mut m = material();
            m.base_color_texture = None;
            model.materials.push(m);
        }
    }
    for index in 0..MAX_MATERIALS {
        source.instances.push(ModelInstance3d {
            node: 0,
            mesh: 0,
            primitive: index,
            rest_world: Mat4::IDENTITY.to_cols_array(),
            animation_bounds: Vec::new(),
        });
    }
    assert!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap_err()
            .to_string()
            .contains("material allocation")
    );
    source.instances.truncate(MAX_MATERIALS - 1);
    assert_eq!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap()
            .materials,
        MAX_MATERIALS
    );
    {
        let model = Arc::make_mut(&mut source.model);
        model.images = vec![
            ModelImage {
                width: 1,
                height: 1,
                rgba: vec![255; 4]
            };
            MAX_TEXTURES
        ];
        for (index, material) in model.materials.iter_mut().enumerate().take(MAX_TEXTURES) {
            material.base_color_texture = Some(TextureRef { image: index });
        }
    }
    source.instances.truncate(MAX_TEXTURES);
    assert!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap_err()
            .to_string()
            .contains("texture allocation")
    );
    source.instances.truncate(MAX_TEXTURES - FALLBACK_TEXTURES);
    assert_eq!(
        ModelPipeline::preflight(&source, &limits).unwrap().textures,
        MAX_TEXTURES
    );
}

fn sidecar(rgba: [u8; 4]) -> ModelTexture3d {
    ModelTexture3d {
        name: "fixture.png".into(),
        source: "worker-decoded fixture".into(),
        image: Arc::new(ModelImage {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
        }),
    }
}

#[test]
fn model_four_channels_format_identity_and_effective_sidecar_budget() {
    let limits = wgpu::Limits::default();
    let mut source = scene();
    {
        let m = &mut Arc::make_mut(&mut source.model).materials[0];
        m.normal_texture = m.base_color_texture;
        m.emissive_texture = m.base_color_texture;
    }
    let p = plan(&source, &limits).unwrap();
    let channel = p.material_textures[1];
    assert_eq!(channel.base, channel.emissive); // same sRGB allocation
    assert_ne!(channel.normal, channel.base); // linear != sRGB
    assert!(channel.normal_map);
    assert_eq!(p.budget.textures, FALLBACK_TEXTURES + 2);
    assert_eq!(p.budget.texture_bytes, 12 + 8);
    source.sidecars.base_color = Some(sidecar([10, 20, 30, 255]));
    source.sidecars.normals = Some(sidecar([128, 128, 255, 255]));
    source.sidecars.mask = Some(ModelTexture3d {
        name: "alias.mask.png".into(),
        source: "same decoded Arc".into(),
        image: source.sidecars.normals.as_ref().unwrap().image.clone(),
    });
    let p = plan(&source, &limits).unwrap();
    assert_eq!(p.material_textures[0].base, p.material_textures[1].base);
    assert_eq!(p.material_textures[0].normal, p.material_textures[1].normal);
    assert_eq!(p.material_textures[0].mask, p.material_textures[0].normal);
    assert!(p.material_textures[0].normal_map); // default material also overridden
    assert_eq!(p.budget.textures, FALLBACK_TEXTURES + 3); // side base/linear + embedded emission
    // Base and normal replacement must prevent loading/charging hidden images.
    {
        let model = Arc::make_mut(&mut source.model);
        model.materials[0].base_color_texture = Some(TextureRef { image: 999 });
        model.materials[0].normal_texture = Some(TextureRef { image: 999 });
        model.materials[0].emissive_texture = None;
        model.images[0].width = u32::MAX; // unused decoded input is not uploaded
    }
    assert_eq!(plan(&source, &limits).unwrap().budget.texture_bytes, 12 + 8);
    // Same Arc in different colour roles STILL needs distinct format resources.
    source.sidecars.base_color.as_mut().unwrap().image =
        source.sidecars.mask.as_ref().unwrap().image.clone();
    let p = plan(&source, &limits).unwrap();
    assert_ne!(p.material_textures[0].base, p.material_textures[0].normal);
    assert_eq!(p.budget.textures, FALLBACK_TEXTURES + 2);
    // A malformed *effective* sidecar fails before the first GPU allocation.
    Arc::make_mut(&mut source.sidecars.mask.as_mut().unwrap().image)
        .rgba
        .pop();
    assert!(plan(&source, &limits).is_err());
}

#[test]
fn model_emissive_normal_and_sidecar_limits_preflight_all_channels() {
    let limits = wgpu::Limits::default();
    for channel in [0, 1] {
        let mut source = scene();
        let m = &mut Arc::make_mut(&mut source.model).materials[0];
        if channel == 0 {
            m.emissive_texture = Some(TextureRef { image: 5 });
        } else {
            m.normal_texture = Some(TextureRef { image: 5 });
        }
        assert!(ModelPipeline::preflight(&source, &limits).is_err());
    }
    for bad in [f32::NAN, f32::INFINITY, -0.1, 1.0e8] {
        let mut source = scene();
        Arc::make_mut(&mut source.model).materials[0].emissive_factor[1] = bad;
        assert!(ModelPipeline::preflight(&source, &limits).is_err());
    }
    for channel in 0..3 {
        let mut source = scene();
        let mut texture = sidecar([255; 4]);
        Arc::make_mut(&mut texture.image).height = limits.max_texture_dimension_2d + 1;
        match channel {
            0 => source.sidecars.base_color = Some(texture),
            1 => source.sidecars.normals = Some(texture),
            _ => source.sidecars.mask = Some(texture),
        }
        assert!(ModelPipeline::preflight(&source, &limits).is_err());
    }
    // Count *format allocations*: 510 sRGB+linear pairs + 3 fallback fits;
    // one more pair exceeds 1024, though only 511 decoded images are present.
    let mut source = scene();
    source.instances.clear();
    let model = Arc::make_mut(&mut source.model);
    model.materials.clear();
    model.images.clear();
    model.meshes[0].primitives.clear();
    for i in 0..511 {
        let mut m = material();
        m.base_color_texture = Some(TextureRef { image: i });
        m.normal_texture = m.base_color_texture;
        m.emissive_texture = m.base_color_texture;
        model.materials.push(m);
        model.images.push(ModelImage {
            width: 1,
            height: 1,
            rgba: vec![255; 4],
        });
        let mut primitive = primitive();
        primitive.material = Some(i);
        model.meshes[0].primitives.push(primitive);
        source.instances.push(ModelInstance3d {
            node: 0,
            mesh: 0,
            primitive: i,
            rest_world: Mat4::IDENTITY.to_cols_array(),
            animation_bounds: Vec::new(),
        });
    }
    assert!(
        ModelPipeline::preflight(&source, &limits)
            .unwrap_err()
            .to_string()
            .contains("texture allocation")
    );
    source.instances.pop();
    assert_eq!(
        ModelPipeline::preflight(&source, &limits).unwrap().textures,
        1023
    );
    // No huge decoded images needed: reject the incremental combined ledger.
    let mut images = BTreeMap::new();
    let mut texture_bytes = MAX_BYTES - 3;
    assert!(
        plan_material_textures(
            &scene(),
            Some(&material()),
            &limits,
            &mut images,
            &mut texture_bytes
        )
        .is_err()
    );
    assert!(images.is_empty());
}

#[test]
fn model_missing_normals_are_area_weighted_and_bounded_scratch() {
    let mut p = primitive();
    p.normals = None;
    p.uvs = None;
    p.colors = None;
    p.positions = vec![[0.0; 3], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 1.0]];
    p.indices = vec![0, 1, 2, 0, 3, 1];
    let normals = generated_normals(&p);
    assert_eq!(
        normals,
        vec![
            [0.0, 2.0, 4.0],
            [0.0, 2.0, 4.0],
            [0.0, 0.0, 4.0],
            [0.0, 2.0, 0.0]
        ]
    );
    let vertices = vertex_data(&p);
    assert_eq!(vertices[0].normal, normals[0]);
    p.positions = p.positions.iter().map(|p| p.map(|x| x * 1.0e6)).collect();
    assert!(
        generated_normals(&p)
            .iter()
            .flatten()
            .all(|v| v.is_finite())
    );
    let mut source = scene();
    Arc::make_mut(&mut source.model).meshes[0].primitives[0].normals = None;
    assert_eq!(
        ModelPipeline::preflight(&source, &wgpu::Limits::default())
            .unwrap()
            .upload_scratch_bytes,
        3 * 60
    );
    p.positions = vec![[0.0; 3]; 3];
    p.indices = vec![0, 1, 2];
    assert_eq!(generated_normals(&p), vec![[0.0; 3]; 3]);
}

#[test]
fn model_material_ramp_is_linear_and_callback_private() {
    let mut ramp = [[0; 3]; 16];
    ramp[0] = [128, 64, 32];
    ramp[15] = [255; 3];
    let uniform = material_frame_uniform(&ModelMaterialOptions {
        house_ramp: Some(ramp),
        ..Default::default()
    });
    assert_eq!(uniform.flags, [1, 0, 0, 0]);
    for (i, byte) in [128, 64, 32].into_iter().enumerate() {
        assert!((uniform.ramp[0][i] - srgb_decode(byte)).abs() < 1.0e-7);
    }
    assert_eq!(uniform.ramp[15], [1.0; 4]);
    assert_eq!(
        material_frame_uniform(&ModelMaterialOptions::default()).flags[0],
        0
    );
}

// The application never creates a second device. This ignored standalone test
// owns one adapter/device and shares it across all material/pose scenarios.
pub(super) fn gpu_wait<T>(future: impl std::future::Future<Output = T>) -> T {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => return result,
            std::task::Poll::Pending => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "GLB GPU request timeout"
                );
                std::thread::park_timeout(std::time::Duration::from_millis(10));
            }
        }
    }
}
pub(super) fn gpu_device() -> (wgpu::Device, wgpu::Queue) {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    gpu_wait(async {
        let adapter = instance
            .request_adapter(&Default::default())
            .await
            .expect("GLB test requires GPU adapter");
        adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits::default(),
                ..Default::default()
            })
            .await
            .unwrap()
    })
}
pub(super) struct Capture {
    buffer: wgpu::Buffer,
    _color: wgpu::Texture,
    _depth: wgpu::Texture,
    _draw: ModelDraw,
}
pub(super) fn encode_capture(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &ModelPipeline,
    gpu: &GpuModel,
    frame: &ModelFrame<'_>,
    clear: wgpu::Color,
) -> Capture {
    encode_capture_with_materials(
        device,
        encoder,
        pipeline,
        gpu,
        frame,
        clear,
        &ModelMaterialOptions::default(),
    )
}
pub(super) fn encode_capture_with_materials(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &ModelPipeline,
    gpu: &GpuModel,
    frame: &ModelFrame<'_>,
    clear: wgpu::Color,
    options: &ModelMaterialOptions,
) -> Capture {
    let texture = |format, usage| {
        device.create_texture(&wgpu::TextureDescriptor {
            label: Some("GLB GPU test attachment"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    };
    let color = texture(
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
    );
    let depth = texture(
        wgpu::TextureFormat::Depth24PlusStencil8,
        wgpu::TextureUsages::RENDER_ATTACHMENT,
    );
    let color_view = color.create_view(&Default::default());
    let depth_view = depth.create_view(&Default::default());
    let draw = pipeline
        .prepare_with_materials(device, gpu, frame, options)
        .unwrap();
    assert_eq!(draw.bytes, gpu.budget.frame_bytes);
    pipeline.encode_mips(encoder, gpu);
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("GLB actual material shader test"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(clear),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &depth_view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            ..Default::default()
        });
        pipeline.draw_shadow(&mut pass, gpu, &draw).unwrap();
        pipeline.draw(&mut pass, gpu, &draw).unwrap();
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("GLB RGBA8 readback (256-byte rows)"),
        size: 64 * 64 * 4,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        color.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: Some(64),
            },
        },
        color.size(),
    );
    Capture {
        buffer,
        _color: color,
        _depth: depth,
        _draw: draw,
    }
}
pub(super) fn finish_captures(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: wgpu::CommandEncoder,
    captures: Vec<Capture>,
) -> Vec<Vec<u8>> {
    let submission = queue.submit([encoder.finish()]);
    let receivers: Vec<_> = captures
        .iter()
        .map(|capture| {
            let (send, receive) = std::sync::mpsc::sync_channel(1);
            capture
                .buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    send.send(result).unwrap();
                });
            receive
        })
        .collect();
    device
        .poll(wgpu::PollType::Wait {
            submission_index: submission,
            timeout: Some(std::time::Duration::from_secs(30)),
        })
        .unwrap();
    captures
        .iter()
        .zip(receivers)
        .map(|(capture, receive)| {
            receive
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap()
                .unwrap();
            let bytes = capture
                .buffer
                .slice(..)
                .get_mapped_range()
                .expect("mapped GLB capture")
                .to_vec();
            capture.buffer.unmap();
            bytes
        })
        .collect()
}
pub(super) fn center(image: &[u8]) -> [u8; 4] {
    image[(32 * 64 + 32) * 4..(32 * 64 + 32) * 4 + 4]
        .try_into()
        .unwrap()
}
fn near(actual: [u8; 4], expected: [u8; 4]) {
    assert!(
        actual
            .iter()
            .zip(expected)
            .all(|(&a, b)| a.abs_diff(b) <= 2),
        "RGBA {actual:?} != {expected:?}"
    );
}
fn srgb_decode(value: u8) -> f32 {
    let value = value as f32 / 255.0;
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb_encode(value: f32) -> u8 {
    let encoded = if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    };
    (encoded.clamp(0.0, 1.0) * 255.0).round() as u8
}
fn transparent() -> wgpu::Color {
    wgpu::Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    }
}

#[test]
#[ignore = "requires GPU adapter; actual WGSL/schema/sRGB/depth/cutoff/pose validation"]
fn gpu_model_material_color_depth_pose_and_limits() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    gpu_color_and_uv(&device, &queue, &pipeline);
    gpu_alpha_and_premultiplied_background(&device, &queue, &pipeline);
    gpu_depth_and_cutout(&device, &queue, &pipeline);
    gpu_nonuniform_normal_and_studio(&device, &queue, &pipeline);
    gpu_real_clip_time_and_private_frames(&device, &queue, &pipeline);
    let validation_error = gpu_wait(validation.pop());
    assert!(
        validation_error.is_none(),
        "GLB wgpu validation error: {validation_error:?}"
    );
}

fn gpu_color_and_uv(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &ModelPipeline) {
    let mut source = scene();
    let model = Arc::make_mut(&mut source.model);
    // Nonuniform pixels make this check UV0 and row orientation, not only the
    // uniform white fallback. At .25/.25 the sampler hits the first texel centre.
    model.images[0] = ModelImage {
        width: 2,
        height: 2,
        rgba: vec![
            128, 96, 64, 255, 255, 0, 0, 255, 0, 255, 0, 255, 255, 255, 255, 255,
        ],
    };
    model.materials[0].base_color_factor = [0.25, 0.5, 0.75, 1.0];
    model.meshes[0].primitives[0].uvs = Some(vec![[0.25; 2]; 3]);
    model.meshes[0].primitives[0].colors = Some(vec![[0.5, 0.25, 0.125, 1.0]; 3]);
    let source = Arc::new(source);
    let gpu = pipeline.upload(device, queue, source.clone()).unwrap();
    assert!(Arc::ptr_eq(&gpu.model, &source.model));
    assert_eq!(
        (gpu.meshes.len(), gpu.materials.len(), gpu._textures.len()),
        (1, 2, 4)
    );
    assert_eq!(gpu.bytes, gpu.budget.bytes);
    let mut encoder = device.create_command_encoder(&Default::default());
    let capture = encode_capture(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        &frame(),
        transparent(),
    );
    let images = finish_captures(device, queue, encoder, vec![capture]);
    near(
        center(&images[0]),
        [
            srgb_encode(srgb_decode(128) * 0.25 * 0.5),
            srgb_encode(srgb_decode(96) * 0.5 * 0.25),
            srgb_encode(srgb_decode(64) * 0.75 * 0.125),
            255,
        ],
    );
    assert_eq!(&images[0][..4], &[0; 4]);
    assert!(
        images[0]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p[..3].iter().all(|&c| c <= p[3]))
    );
}

fn gpu_alpha_and_premultiplied_background(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
) {
    // texture alpha * factor alpha * vertex alpha is linear, never sRGB-decoded.
    let cases = [
        (AlphaMode::Opaque, 0.9, 0u8, 0.0, 0.0, true),
        (AlphaMode::Mask, 0.25, 255, 0.5, 0.5, true), // equality survives
        (AlphaMode::Mask, 0.251, 255, 0.5, 0.5, false),
        (AlphaMode::Mask, 0.6, 128, 1.0, 1.0, false),
        (AlphaMode::Mask, 2.0, 255, 1.0, 1.0, false),
        (AlphaMode::Blend, 0.99, 255, 0.5, 1.0, true), // ignores Mask cutoff
        (AlphaMode::Blend, 0.01, 255, 0.49, 1.0, false),
    ];
    for (mode, cutoff, texture_alpha, factor_alpha, vertex_alpha, survives) in cases {
        let mut source = scene();
        let model = Arc::make_mut(&mut source.model);
        model.images[0].rgba = vec![255, 0, 0, texture_alpha];
        model.materials[0].alpha_mode = mode;
        model.materials[0].alpha_cutoff = cutoff;
        model.materials[0].base_color_factor[3] = factor_alpha;
        model.meshes[0].primitives[0].colors = Some(vec![[1.0, 1.0, 1.0, vertex_alpha]; 3]);
        let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
        assert_eq!(gpu.uses_blend_cutoff, mode == AlphaMode::Blend);
        let clear = wgpu::Color {
            r: 0.125,
            g: 0.0625,
            b: 0.03125,
            a: 0.25,
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        let capture = encode_capture(device, &mut encoder, pipeline, &gpu, &frame(), clear);
        let images = finish_captures(device, queue, encoder, vec![capture]);
        near(
            center(&images[0]),
            if survives {
                [255, 0, 0, 255]
            } else {
                [32, 16, 8, 64]
            },
        );
        near(images[0][..4].try_into().unwrap(), [32, 16, 8, 64]);
        assert!(
            images[0]
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3].iter().all(|&c| c <= p[3]))
        );
    }
}

fn gpu_depth_and_cutout(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &ModelPipeline) {
    for (mode, cutoff, expected) in [
        (AlphaMode::Opaque, 0.5, [255, 0, 0, 255]),
        (AlphaMode::Mask, 0.5, [0, 0, 255, 255]),
    ] {
        for reverse in [false, true] {
            let mut source = scene();
            source.instances.truncate(1);
            let model = Arc::make_mut(&mut source.model);
            let front_material = &mut model.materials[0];
            front_material.base_color_texture = None;
            front_material.base_color_factor = [1.0, 0.0, 0.0, 0.25];
            front_material.alpha_mode = mode;
            front_material.alpha_cutoff = cutoff;
            let mut back_material = material();
            back_material.base_color_texture = None;
            back_material.base_color_factor = [0.0, 0.0, 1.0, 1.0];
            model.materials.push(back_material);
            for position in &mut model.meshes[0].primitives[0].positions {
                position[1] = 0.2;
            }
            let mut back = primitive();
            back.material = Some(1);
            back.indices.reverse();
            for position in &mut back.positions {
                position[1] = 0.8;
            }
            model.meshes[0].primitives.push(back);
            let mut instance = source.instances[0].clone();
            instance.primitive = 1;
            source.instances.push(instance);
            if reverse {
                source.instances.reverse();
            }
            let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
            let mut encoder = device.create_command_encoder(&Default::default());
            let capture = encode_capture(
                device,
                &mut encoder,
                pipeline,
                &gpu,
                &frame(),
                transparent(),
            );
            let images = finish_captures(device, queue, encoder, vec![capture]);
            near(center(&images[0]), expected);
        }
    }
}

fn gpu_nonuniform_normal_and_studio(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
) {
    let mut source = scene();
    source.instances.truncate(1);
    let model = Arc::make_mut(&mut source.model);
    let raw = Mat4::from_scale(Vec3::new(2.0, 1.0, 1.0));
    model.nodes[0].transform = NodeTransform::Matrix(raw.to_cols_array());
    source.instances[0].rest_world = raw.to_cols_array();
    model.meshes[0].primitives[0].normals = Some(vec![[1.0, 1.0, 0.0]; 3]);
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut normals = frame();
    normals.style = Style3d::Normals;
    let mut studio = frame();
    studio.style = Style3d::Studio;
    studio.light_intensity = 0.0;
    studio.ambient = 0.0;
    let mut encoder = device.create_command_encoder(&Default::default());
    let a = encode_capture(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        &normals,
        transparent(),
    );
    let b = encode_capture(device, &mut encoder, pipeline, &gpu, &studio, transparent());
    let images = finish_captures(device, queue, encoder, vec![a, b]);
    let expected = Vec3::new(0.0, 0.5, 1.0).normalize() * 0.5 + Vec3::splat(0.5);
    near(
        center(&images[0]),
        [
            (expected.x * 255.0).round() as u8,
            (expected.y * 255.0).round() as u8,
            (expected.z * 255.0).round() as u8,
            255,
        ],
    );
    assert_eq!(center(&images[1])[3], 255);
    assert!(
        center(&images[1])[0] < 128,
        "zero main/ambient Studio retains only a small fill light"
    );
}

fn gpu_real_clip_time_and_private_frames(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
) {
    let mut source = scene();
    source.instances.truncate(1);
    let model = Arc::make_mut(&mut source.model);
    model.animations.push(ModelAnimation {
        name: Some("nonuniform keys".into()),
        duration: 1.75,
        channels: vec![AnimationChannel {
            node: 0,
            path: AnimationPath::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 0.2, 1.75],
            // Raw +Z becomes shared preview +X. The middle pose leaves view.
            values: vec![[0.0; 4], [0.0, 0.0, 2.0, 0.0], [0.0; 4]],
        }],
    });
    source.clips.push(ModelClip3d {
        animation: 0,
        name: Some("nonuniform keys".into()),
        frame_times: vec![0.0, 0.2, 1.75],
        time_range: [0.0, 1.75],
        duration: 1.75,
    });
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut first = frame();
    first.clip_index = Some(0);
    first.seconds = 0.0;
    let mut second = frame();
    second.clip_index = Some(0);
    second.seconds = 0.2;
    let mut hidden = frame();
    hidden.visible = &[false];
    let mut camera = frame();
    camera.view_projection = Mat4::from_translation(Vec3::new(-2.0, 0.0, 0.0)).to_cols_array_2d();
    // Encode four callbacks of ONE cached model before submitting any of them.
    let mut encoder = device.create_command_encoder(&Default::default());
    let a = encode_capture(device, &mut encoder, pipeline, &gpu, &first, transparent());
    let b = encode_capture(device, &mut encoder, pipeline, &gpu, &second, transparent());
    let c = encode_capture(device, &mut encoder, pipeline, &gpu, &hidden, transparent());
    let d = encode_capture(device, &mut encoder, pipeline, &gpu, &camera, transparent());
    let images = finish_captures(device, queue, encoder, vec![a, b, c, d]);
    near(center(&images[0]), [128, 64, 32, 255]);
    for image in &images[1..] {
        assert_eq!(center(image), [0; 4]);
    }
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
    // None means rest even when seconds names an animated key.
    let mut rest = frame();
    rest.seconds = 0.2;
    let poses: Vec<_> = (0..MAX_PREPARED_DRAWS)
        .map(|_| pipeline.prepare(device, &gpu, &rest).unwrap())
        .collect();
    assert!(pipeline.prepare(device, &gpu, &rest).is_err());
    drop(poses);
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
    let mut encoder = device.create_command_encoder(&Default::default());
    let capture = encode_capture(device, &mut encoder, pipeline, &gpu, &rest, transparent());
    let images = finish_captures(device, queue, encoder, vec![capture]);
    near(center(&images[0]), [128, 64, 32, 255]);
    let mut invalid = frame();
    invalid.clip_index = Some(99);
    assert!(pipeline.prepare(device, &gpu, &invalid).is_err());
    invalid = frame();
    invalid.seconds = f32::NAN;
    assert!(pipeline.prepare(device, &gpu, &invalid).is_err());
    invalid = frame();
    invalid.style = Style3d::Game;
    assert!(pipeline.prepare(device, &gpu, &invalid).is_err());
    invalid = frame();
    invalid.view_projection = [[0.0; 4]; 4];
    assert!(pipeline.prepare(device, &gpu, &invalid).is_err());
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
}

/// Four-channel actual-WGSL coverage, separate from the original baseline.
#[test]
#[ignore = "requires GPU adapter; four-channel sidecars/normal maps/mask/emissive"]
fn gpu_model_four_channels_sidecars_and_material_priority() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    gpu_sidecar_base_and_default(&device, &queue, &pipeline);
    gpu_emissive_threshold(&device, &queue, &pipeline);
    gpu_mask_priority_and_private_ramps(&device, &queue, &pipeline);
    gpu_normal_map_contract(&device, &queue, &pipeline);
    gpu_missing_normals(&device, &queue, &pipeline);
    let error = gpu_wait(validation.pop());
    assert!(
        error.is_none(),
        "GLB four-channel validation error: {error:?}"
    );
}

fn render_one(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
    source: ModelScene3d,
    frame: &ModelFrame<'_>,
) -> Vec<u8> {
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    let capture = encode_capture(device, &mut encoder, pipeline, &gpu, frame, transparent());
    finish_captures(device, queue, encoder, vec![capture])
        .pop()
        .unwrap()
}
fn gpu_sidecar_base_and_default(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
) {
    for default in [false, true] {
        let mut source = scene();
        source.sidecars.base_color = Some(sidecar([80, 160, 200, 255]));
        let model = Arc::make_mut(&mut source.model);
        // Overridden embedded image may be invalid for GPU; not read/uploaded.
        model.images[0].rgba.clear();
        model.meshes[0].primitives[0].colors = Some(vec![[0.5, 0.25, 0.75, 1.0]; 3]);
        let factor = if default {
            model.meshes[0].primitives[0].material = None;
            [1.0; 4]
        } else {
            model.materials[0].base_color_factor = [0.5, 0.75, 0.25, 1.0];
            [0.5, 0.75, 0.25, 1.0]
        };
        let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
        assert_eq!(gpu._textures.len(), FALLBACK_TEXTURES + 1);
        assert_eq!(gpu.budget.texture_bytes, 16);
        assert_eq!(gpu.meshes.len(), 1); // two instances remain shared
        let mut encoder = device.create_command_encoder(&Default::default());
        let capture = encode_capture(
            device,
            &mut encoder,
            pipeline,
            &gpu,
            &frame(),
            transparent(),
        );
        let images = finish_captures(device, queue, encoder, vec![capture]);
        near(
            center(&images[0]),
            [
                srgb_encode(srgb_decode(80) * factor[0] * 0.5),
                srgb_encode(srgb_decode(160) * factor[1] * 0.25),
                srgb_encode(srgb_decode(200) * factor[2] * 0.75),
                255,
            ],
        );
    }
    // Sidecar alpha drives the same cutout; its RGB is still straight input.
    for (mode, alpha, survives) in [
        (AlphaMode::Opaque, 0, true),
        (AlphaMode::Mask, 127, false),
        (AlphaMode::Mask, 128, true),
        (AlphaMode::Blend, 127, false),
    ] {
        let mut source = scene();
        source.sidecars.base_color = Some(sidecar([255, 64, 0, alpha]));
        Arc::make_mut(&mut source.model).materials[0].alpha_mode = mode;
        let image = render_one(device, queue, pipeline, source, &frame());
        near(
            center(&image),
            if survives { [255, 64, 0, 255] } else { [0; 4] },
        );
    }
}
fn gpu_emissive_threshold(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &ModelPipeline) {
    // factor 0.5 with no texture hits equality exactly; 187/188 straddle the
    // 0.5 *linear* threshold after sRGB decoding, not at encoded byte 128.
    for (texture, factor, emits) in [
        (None, [0.0, 0.5, 0.0], true),
        (None, [0.0, 0.499, 0.0], false),
        (Some([0, 187, 0, 0]), [1.0; 3], false),
        (Some([0, 188, 0, 0]), [1.0; 3], true),
        (Some([0, 255, 0, 0]), [0.5; 3], true),
        (Some([0, 255, 0, 0]), [0.49; 3], false),
    ] {
        let mut source = scene();
        source.sidecars.base_color = Some(sidecar([255, 0, 0, 255]));
        let model = Arc::make_mut(&mut source.model);
        model.meshes[0].primitives[0].colors = Some(vec![[0.1, 0.1, 0.1, 1.0]; 3]);
        model.materials[0].emissive_factor = factor;
        if let Some(rgba) = texture {
            model.materials[0].emissive_texture = Some(TextureRef { image: 1 });
            model.images.push(ModelImage {
                width: 1,
                height: 1,
                rgba: rgba.to_vec(),
            });
        }
        // Studio with zero ambient/main would dim the red base to a small
        // fill. Emissive replacement is full green, unaffected by COLOR_0.
        let mut f = frame();
        f.style = Style3d::Studio;
        f.light_intensity = 0.0;
        f.ambient = 0.0;
        let image = render_one(device, queue, pipeline, source, &f);
        let rgba = center(&image);
        if emits {
            let linear = texture.map_or(1.0, |rgba| srgb_decode(rgba[1])) * factor[1];
            near(rgba, [0, srgb_encode(linear), 0, 255]);
        } else {
            assert!(
                rgba[0] > 0 && rgba[0] < 100 && rgba[1] == 0,
                "subthreshold emission must not add: {rgba:?}"
            );
        }
    }
    // Base alpha discards BEFORE emission; bright emission cannot fill a hole.
    let mut source = scene();
    source.sidecars.base_color = Some(sidecar([0, 0, 0, 0]));
    let model = Arc::make_mut(&mut source.model);
    model.materials[0].alpha_mode = AlphaMode::Mask;
    model.materials[0].emissive_factor = [1.0; 3];
    assert_eq!(
        center(&render_one(device, queue, pipeline, source, &frame())),
        [0; 4]
    );
}
fn gpu_mask_priority_and_private_ramps(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
) {
    for (r, g, unlit) in [
        (0, 127, false),
        (0, 128, true),
        (127, 128, true),
        (128, 128, false),
        (255, 255, false),
    ] {
        let mut source = scene();
        source.sidecars.base_color = Some(sidecar([160, 80, 40, 255]));
        source.sidecars.mask = Some(sidecar([r, g, 255, 0])); // data alpha irrelevant
        let mut f = frame();
        f.style = Style3d::Studio;
        f.ambient = 0.0;
        f.light_intensity = 0.0;
        let rgba = center(&render_one(device, queue, pipeline, source, &f));
        if unlit {
            near(rgba, [160, 80, 40, 255]);
        } else {
            assert!(
                rgba[0] > 0 && rgba[0] < 110,
                "red beats green without a ramp: {rgba:?}"
            );
        }
    }
    let mut source = scene();
    source.sidecars.base_color = Some(sidecar([128, 128, 128, 255]));
    source.sidecars.mask = Some(sidecar([255, 255, 0, 255]));
    // default material still participates in global mask/ramp.
    Arc::make_mut(&mut source.model).meshes[0].primitives[0].material = None;
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut ramp = [[0; 3]; 16];
    // brightness encoded byte 128 -> floor(127/17)=7; a linear-brightness
    // implementation would choose step 11 and fail this check.
    ramp[7] = [20, 180, 40];
    let a = ModelMaterialOptions {
        house_ramp: Some(ramp),
        ..Default::default()
    };
    ramp[7] = [200, 30, 70];
    let b = ModelMaterialOptions {
        house_ramp: Some(ramp),
        ..Default::default()
    };
    let mut encoder = device.create_command_encoder(&Default::default());
    let first = encode_capture_with_materials(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        &frame(),
        transparent(),
        &a,
    );
    let second = encode_capture_with_materials(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        &frame(),
        transparent(),
        &b,
    );
    let third = encode_capture(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        &frame(),
        transparent(),
    );
    let images = finish_captures(device, queue, encoder, vec![first, second, third]);
    near(center(&images[0]), [20, 180, 40, 255]);
    near(center(&images[1]), [200, 30, 70, 255]);
    near(center(&images[2]), [128, 128, 128, 255]);
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
    // Emissive replacement has final priority over mask and house ramp.
    let mut source = scene();
    source.sidecars.mask = Some(sidecar([255; 4]));
    Arc::make_mut(&mut source.model).materials[0].emissive_factor = [0.0, 0.0, 0.5];
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    let capture = encode_capture_with_materials(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        &frame(),
        transparent(),
        &a,
    );
    let images = finish_captures(device, queue, encoder, vec![capture]);
    near(center(&images[0]), [0, 0, srgb_encode(0.5), 255]);
}
fn expected_studio(normal: Vec3, frame: &ModelFrame<'_>, base: u8) -> [u8; 4] {
    // Pixel centre (32.5,32.5) under the identity clip camera.
    let world = Vec3::new(1.0 / 64.0, -1.0 / 64.0, 0.4);
    let viewer = (Vec3::from_array(frame.eye) - world).normalize();
    let normal = if normal.dot(viewer) < 0.0 {
        -normal
    } else {
        normal
    };
    let light = Vec3::from_array(frame.light_direction).normalize();
    let fill = Vec3::new(-0.65, 0.35, 0.7).normalize();
    let diffuse = normal.dot(light).max(0.0) * frame.light_intensity;
    let specular =
        normal.dot((light + viewer).normalize()).max(0.0).powf(36.0) * 0.16 * frame.light_intensity;
    let linear =
        srgb_decode(base) * (frame.ambient + diffuse + normal.dot(fill).max(0.0) * 0.22) + specular;
    let byte = srgb_encode(linear);
    [byte, byte, byte, 255]
}
fn gpu_normal_map_contract(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &ModelPipeline) {
    for case in 0..8 {
        let mut source = scene();
        source.instances.truncate(1);
        source.sidecars.base_color = Some(sidecar([96, 96, 96, 255]));
        let model = Arc::make_mut(&mut source.model);
        let sample = if case == 6 {
            [218, 218, 218, 0]
        } else if case == 4 {
            [218, 128, 218, 0]
        } else {
            [128, 218, 218, 0]
        };
        model.images.push(ModelImage {
            width: 1,
            height: 1,
            rgba: sample.to_vec(),
        });
        model.materials[0].normal_texture = Some(TextureRef { image: 1 });
        model.meshes[0].primitives[0].uvs = Some(vec![[0.1, 0.1], [0.9, 0.1], [0.5, 0.9]]);
        if case == 1 {
            // sidecar wins over an embedded different-direction normal
            model.images[1].rgba = vec![255, 128, 128, 255];
            source.sidecars.normals = Some(sidecar(sample));
        }
        if case == 2 {
            model.meshes[0].primitives[0].uvs = Some(vec![[0.5; 2]; 3]);
        }
        if case == 3 {
            model.meshes[0].primitives[0].uvs = None;
        }
        if case == 4 {
            for uv in model.meshes[0].primitives[0].uvs.as_mut().unwrap() {
                uv[0] = 1.0 - uv[0];
            }
        }
        if case == 5 {
            model.materials[0].normal_texture = None;
        } // flat fallback flag is off
        if case == 6 {
            let raw = Mat4::from_scale(Vec3::new(0.6, 1.0, 1.5));
            model.nodes[0].transform = NodeTransform::Matrix(raw.to_cols_array());
            source.instances[0].rest_world = raw.to_cols_array();
        }
        if case == 7 {
            model.meshes[0].primitives[0].material = None;
            source.sidecars.normals = Some(sidecar(sample));
        }
        let mut f = frame();
        f.style = Style3d::Studio;
        f.light_direction = [0.0, -1.0, 1.0];
        f.light_intensity = 0.7;
        f.ambient = 0.1;
        let t = Vec3::new(
            f32::from(sample[0]) / 255.0 * 2.0 - 1.0,
            f32::from(sample[1]) / 255.0 * 2.0 - 1.0,
            f32::from(sample[2]) / 255.0 * 2.0 - 1.0,
        );
        let n = match case {
            2 | 3 | 5 => Vec3::Z,
            // Window derivatives are +screen X / +screen Y (world -Y).
            // The locked cotangent formula gives tangent -X, bitangent -Y;
            // normal-map Y is additionally negated. Mirror U flips tangent.
            4 => Vec3::new(t.x, t.y, t.z).normalize(),
            6 => Vec3::new(-t.x * 0.4, t.y, t.z).normalize(),
            _ => Vec3::new(-t.x, t.y, t.z).normalize(),
        };
        let image = render_one(device, queue, pipeline, source, &f);
        near(center(&image), expected_studio(n, &f, 96));
    }
    // Normals remains the GEOMETRIC diagnostic despite a bound normal map.
    let mut source = scene();
    source.sidecars.normals = Some(sidecar([255, 0, 0, 255]));
    let mut f = frame();
    f.style = Style3d::Normals;
    near(
        center(&render_one(device, queue, pipeline, source, &f)),
        [128, 128, 255, 255],
    );
}
fn gpu_missing_normals(device: &wgpu::Device, queue: &wgpu::Queue, pipeline: &ModelPipeline) {
    let mut source = scene();
    Arc::make_mut(&mut source.model).meshes[0].primitives[0].normals = None;
    let mut f = frame();
    f.style = Style3d::Normals;
    // The fixture's raw triangle cross is +Y, root transforms it to +Z.
    // A derivative flat fallback would be camera/winding dependent instead.
    near(
        center(&render_one(device, queue, pipeline, source, &f)),
        [128, 128, 255, 255],
    );
}
