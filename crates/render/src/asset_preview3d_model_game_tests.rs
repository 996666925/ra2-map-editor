//! Native Game opt-in tests: no ART/geometry override and no VXL LUT claim.
//! CPU reference uses f64 equations, independent of production WGSL/helpers.
use super::{tests::*, *};
use glam::{DMat3, DVec2, DVec3, Vec3};
use ra2_map_assets::preview::model3d::{
    GameModelInstance3d, GameModelMetadata3d, GameModelPart3d, ModelPart,
};
use vera20k_core::{
    assets::model_file::{
        AnimationChannel, AnimationPath, Interpolation, ModelAnimation, ModelBounds, NodeTransform,
    },
    rules::art_data::ModelDecl,
};

fn game() -> GameModelLighting {
    GameModelLighting {
        native_from_preview: Mat4::IDENTITY.to_cols_array_2d(),
        draw_viewer_native: [0.0, 0.0, 1.0],
        page_brightness: std::array::from_fn(|i| 0.25 + i as f32 * 0.035),
        mode: GameModelLightMode::Unit,
    }
}
fn options(game: GameModelLighting) -> ModelMaterialOptions {
    ModelMaterialOptions {
        game_lighting: Some(game),
        ..Default::default()
    }
}
fn game_frame() -> ModelFrame<'static> {
    let mut f = frame();
    f.style = Style3d::Game;
    f
}
fn light() -> DVec3 {
    DVec3::from_array([0xbeff_ffed, 0xbf35_04e6, 0x3eff_ffed].map(|b| f64::from(f32::from_bits(b))))
}
fn oracle_page(transformed_normal: DVec3, g: &GameModelLighting) -> f64 {
    let n = transformed_normal / transformed_normal.length().max(1.0e-6);
    let l = light();
    let viewer = DVec3::from_array(g.draw_viewer_native.map(f64::from));
    let d = n.dot(l).max(0.0);
    let h = n.dot((l + viewer).normalize());
    let spec = if g.mode == GameModelLightMode::Diffuse {
        0.0
    } else {
        (h / (3.0 - 2.0 * h)).max(0.0)
    };
    ((d + spec) * 16.0).clamp(0.0, 31.0)
}
fn oracle_brightness(page: f64, g: &GameModelLighting) -> f64 {
    let k = page.floor() as usize;
    let t = page - k as f64;
    f64::from(g.page_brightness[k]) * (1.0 - t) + f64::from(g.page_brightness[(k + 1).min(31)]) * t
}
fn oracle_rgb(rgb: [u8; 3], n: DVec3, g: &GameModelLighting) -> [u8; 4] {
    // Encoded -> decode -> encoded round-trip cancels mathematically. This
    // oracle applies brightness directly to encoded bytes, NOT linear RGB.
    let b = oracle_brightness(oracle_page(n, g), g);
    [
        ((f64::from(rgb[0]) * b).clamp(0.0, 255.0)).round() as u8,
        ((f64::from(rgb[1]) * b).clamp(0.0, 255.0)).round() as u8,
        ((f64::from(rgb[2]) * b).clamp(0.0, 255.0)).round() as u8,
        255,
    ]
}
fn native_normal(raw: Vec3, node: Mat4, g: &GameModelLighting) -> DVec3 {
    let full = Mat4::from_cols_array_2d(&g.native_from_preview)
        * Mat4::from_cols_array_2d(&model_to_preview_matrix())
        * node;
    let linear = DMat3::from_cols_array(&Mat3::from_mat4(full).to_cols_array().map(f64::from));
    linear.inverse().transpose() * DVec3::from_array(raw.to_array().map(f64::from))
}
fn raw_from_preview(n: DVec3) -> Vec3 {
    Vec3::new(n.y as f32, n.z as f32, n.x as f32)
}
fn gray_scene(normal: Vec3) -> ModelScene3d {
    let mut s = scene();
    s.instances.truncate(1);
    let m = Arc::make_mut(&mut s.model);
    m.images[0].rgba = vec![96, 96, 96, 255];
    m.meshes[0].primitives[0].normals = Some(vec![normal.to_array(); 3]);
    s
}
fn node_transform(s: &mut ModelScene3d, matrix: Mat4) {
    Arc::make_mut(&mut s.model).nodes[0].transform = NodeTransform::Matrix(matrix.to_cols_array());
    s.instances[0].rest_world = matrix.to_cols_array();
}
fn sidecar(rgba: [u8; 4]) -> ModelTexture3d {
    ModelTexture3d {
        name: "game fixture.png".into(),
        source: "decoded worker fixture".into(),
        image: Arc::new(ModelImage {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
        }),
    }
}
fn near(actual: [u8; 4], expected: [u8; 4]) {
    assert_eq!(actual[3], expected[3]);
    for (a, e) in actual[..3].iter().zip(&expected[..3]) {
        assert!(
            a.abs_diff(*e) <= 2,
            "Game actual={actual:?}, expected={expected:?}"
        );
    }
}
fn render(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
    source: ModelScene3d,
    f: &ModelFrame<'_>,
    opts: &ModelMaterialOptions,
) -> Vec<u8> {
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut encoder = device.create_command_encoder(&Default::default());
    let capture = encode_capture_with_materials(
        device,
        &mut encoder,
        pipeline,
        &gpu,
        f,
        wgpu::Color::TRANSPARENT,
        opts,
    );
    finish_captures(device, queue, encoder, vec![capture])
        .pop()
        .unwrap()
}

#[test]
fn model_game_explicit_opt_in_and_full_curve_contract() {
    assert!(checked_game_options(Style3d::Game, &ModelMaterialOptions::default()).is_err());
    let valid = game();
    assert!(
        checked_game_options(Style3d::Game, &options(valid))
            .unwrap()
            .is_some()
    );
    let mut at_limit = valid;
    at_limit.page_brightness[19] = 131_072.0;
    assert!(checked_game_options(Style3d::Game, &options(at_limit)).is_ok());
    for bad in [f32::NAN, f32::INFINITY, -0.01, 131_073.0] {
        let mut g = valid;
        g.page_brightness[19] = bad;
        assert!(checked_game_options(Style3d::Game, &options(g)).is_err());
        assert!(
            checked_game_options(Style3d::Unlit, &options(g))
                .unwrap()
                .is_none()
        );
    }
    // No sorting or normalization. Short-page replication belongs to caller;
    // the fixed-size API cannot accept an incomplete page vector.
    let mut g = valid;
    g.page_brightness = [0.0; 32];
    g.page_brightness[4] = 2.0;
    g.page_brightness[5] = 0.1;
    assert!(checked_game_options(Style3d::Game, &options(g)).is_ok());
    g.page_brightness = [0.75; 32];
    assert_eq!(oracle_brightness(31.0, &g), 0.75);
    let mut from_two_pages = [0.25; 32];
    from_two_pages[1..].fill(1.5);
    g.page_brightness = from_two_pages;
    assert_eq!(oracle_brightness(29.75, &g), 1.5);
    for view in [
        [0.0; 3],
        [0.0, 0.0, 2.0],
        [f32::NAN, 0.0, 1.0],
        (-light().normalize()).to_array().map(|v| v as f32),
    ] {
        g = valid;
        g.draw_viewer_native = view;
        assert!(checked_game_options(Style3d::Game, &options(g)).is_err());
    }
    for matrix in [Mat4::ZERO, Mat4::from_scale(Vec3::splat(1e-4))] {
        g = valid;
        g.native_from_preview = matrix.to_cols_array_2d();
        assert!(checked_game_options(Style3d::Game, &options(g)).is_err());
    }
    g = valid;
    g.native_from_preview[0][3] = 1e-7;
    assert!(checked_game_options(Style3d::Game, &options(g)).is_err());
    assert_eq!(
        native_model_light().map(f32::to_bits),
        [0xbeff_ffed, 0xbf35_04e6, 0x3eff_ffed]
    );
}

#[test]
fn model_game_inverse_transpose_is_unscaled_and_keeps_core_epsilon() {
    let mut g = game();
    g.native_from_preview = (Mat4::from_rotation_x(0.3)
        * Mat4::from_scale(Vec3::new(0.5, 1.3, 2.0)))
    .to_cols_array_2d();
    let node = Mat4::from_rotation_y(0.4) * Mat4::from_scale(Vec3::new(-2.0, 0.5, 1.7));
    let (_, normal) = checked_game_matrices(node.to_cols_array(), &g, false).unwrap();
    let raw = Vec3::new(1.0, 2.0, 0.0);
    let actual = Mat3::from_mat4(Mat4::from_cols_array_2d(&normal)) * raw;
    let expected = native_normal(raw, node, &g);
    assert!(DVec3::from_array(actual.to_array().map(f64::from)).abs_diff_eq(expected, 1e-5));
    let g = game();
    let node = Mat4::from_scale(Vec3::splat(1e7));
    let (_, normal) = checked_game_matrices(node.to_cols_array(), &g, false).unwrap();
    let n = Mat3::from_mat4(Mat4::from_cols_array_2d(&normal)) * Vec3::Y;
    assert!((n.z - 1e-7).abs() < 1e-13);
    assert!((n / n.length().max(1e-6)).abs_diff_eq(Vec3::Z * 0.1, 1e-6));
    // Common-scaled inspector inverse would produce Z, changing native page.
    let (_, wrong) = checked_matrices(node.to_cols_array()).unwrap();
    let wrong = Mat3::from_mat4(Mat4::from_cols_array_2d(&wrong)) * Vec3::Y;
    assert!(wrong.length() > 0.99);
    assert!(
        checked_game_matrices(
            Mat4::from_scale(Vec3::splat(1e-4)).to_cols_array(),
            &g,
            false
        )
        .is_err()
    );
    assert!(checked_game_matrices(Mat4::ZERO.to_cols_array(), &g, false).is_err());
    assert!(
        checked_game_product(Mat4::from_scale(Vec3::splat(1e12)), [1e7; 3], false, 1e12).is_err()
    );
    assert!(
        checked_game_product(Mat4::from_scale(Vec3::splat(1e-35)), [1.0; 3], false, 1e12).is_err()
    );
}

#[test]
fn model_game_continuous_page_oracle_and_encoded_brightness() {
    let mut g = game();
    g.mode = GameModelLightMode::Diffuse;
    g.page_brightness = [0.0; 32];
    g.page_brightness[7] = 0.25;
    g.page_brightness[8] = 1.75;
    g.page_brightness[9] = 0.1;
    assert!((oracle_brightness(7.25, &g) - 0.625).abs() < 1e-9);
    assert!((oracle_brightness(8.5, &g) - 0.925).abs() < 1e-7);
    assert_eq!(oracle_brightness(31.0, &g), 0.0);
    let base = 128.0f64 / 255.0;
    let b = 0.625;
    let linear = ((base + 0.055) / 1.055).powf(2.4);
    let wrong = (1.055 * (linear * b).powf(1.0 / 2.4) - 0.055) * 255.0;
    assert!((wrong - 128.0 * b).abs() > 10.0);
    g = game();
    let n = (light() + DVec3::Z).normalize();
    let unit = oracle_page(n, &g);
    g.mode = GameModelLightMode::Diffuse;
    assert!((unit - oracle_page(n, &g) - 16.0).abs() < 1e-8);
    g = game();
    g.draw_viewer_native = light().normalize().to_array().map(|v| v as f32);
    assert_eq!(oracle_page(light().normalize(), &g), 31.0);
    assert_eq!(oracle_page(-DVec3::Z, &game()), 0.0);
    assert_eq!(oracle_page(DVec3::ZERO, &game()), 0.0);
}

#[test]
fn model_game_frame_schema_pages_and_private_reserve() {
    assert_eq!(UNIFORM_BYTES, 240);
    assert_eq!(MATERIAL_FRAME_BYTES, 464);
    let g = game();
    let opts = options(g);
    let u = material_frame_uniform_for_style(&opts, Style3d::Game);
    assert_eq!(u.native_from_preview, g.native_from_preview);
    assert_eq!(
        u.pages.into_iter().flatten().collect::<Vec<_>>(),
        g.page_brightness
    );
    let mut diffuse = g;
    diffuse.mode = GameModelLightMode::Diffuse;
    assert_eq!(
        material_frame_uniform_for_style(&options(diffuse), Style3d::Game).flags[1],
        1
    );
    assert_eq!(
        material_frame_uniform_for_style(&options(diffuse), Style3d::Studio).flags[1],
        0
    );
    let budget = ModelPipeline::preflight(&scene(), &wgpu::Limits::default()).unwrap();
    assert_eq!(
        budget.frame_bytes,
        2 * uniform_stride(&wgpu::Limits::default()).unwrap() + 464
    );
    assert_eq!(
        budget.bytes,
        budget.geometry_bytes
            + budget.material_bytes
            + budget.texture_bytes
            + budget.frame_bytes * 8
    );
    let limits = wgpu::Limits {
        max_uniform_buffer_binding_size: 463,
        ..Default::default()
    };
    assert!(ModelPipeline::check_support(&limits).is_err());
}

#[test]
#[ignore = "requires GPU adapter; continuous native model pages, nonmonotone VPL, Unit/Diffuse and default rejection"]
fn gpu_model_game_native_continuous_pages_and_opt_in() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    let gpu = pipeline
        .upload(&device, &queue, Arc::new(gray_scene(Vec3::Y)))
        .unwrap();
    assert!(pipeline.prepare(&device, &gpu, &game_frame()).is_err());
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
    let mut g = game();
    g.mode = GameModelLightMode::Diffuse;
    g.page_brightness = std::array::from_fn(|i| if i % 2 == 0 { 1.6 } else { 0.2 });
    for p in [0.0f64, 7.25, 8.75, 15.5] {
        let along = p / (16.0 * light().length());
        let n = light().normalize() * along
            + light().cross(DVec3::Z).normalize() * (1.0 - along * along).sqrt();
        let raw = raw_from_preview(n);
        let capture = render(
            &device,
            &queue,
            &pipeline,
            gray_scene(raw),
            &game_frame(),
            &options(g),
        );
        near(
            center(&capture),
            oracle_rgb([96; 3], native_normal(raw, Mat4::IDENTITY, &g), &g),
        );
    }
    let n = (light() + DVec3::Z).normalize();
    let raw = raw_from_preview(n);
    for mode in [GameModelLightMode::Unit, GameModelLightMode::Diffuse] {
        let mut g = game();
        g.mode = mode;
        let capture = render(
            &device,
            &queue,
            &pipeline,
            gray_scene(raw),
            &game_frame(),
            &options(g),
        );
        near(center(&capture), oracle_rgb([96; 3], n, &g));
    }
    let mut g = game();
    g.draw_viewer_native = light().normalize().to_array().map(|v| v as f32);
    g.page_brightness[31] = 0.3;
    let raw = raw_from_preview(light().normalize());
    let capture = render(
        &device,
        &queue,
        &pipeline,
        gray_scene(raw),
        &game_frame(),
        &options(g),
    );
    near(center(&capture), [29, 29, 29, 255]);
    let mut unlit = frame();
    unlit.style = Style3d::Unlit;
    let capture = render(
        &device,
        &queue,
        &pipeline,
        gray_scene(Vec3::Y),
        &unlit,
        &options(g),
    );
    near(center(&capture), [96, 96, 96, 255]);
    let error = gpu_wait(validation.pop());
    assert!(error.is_none(), "Game pages: {error:?}");
}

fn oracle_bent(n: DVec3, t: DVec3, dp1: DVec3, dp2: DVec3, duv1: DVec2, duv2: DVec2) -> DVec3 {
    let a = dp2.cross(n);
    let b = n.cross(dp1);
    let tangent = a * duv1.x + b * duv2.x;
    let bitangent = a * duv1.y + b * duv2.y;
    let size = tangent.length_squared().max(bitangent.length_squared());
    if size <= 0.0 {
        return n;
    }
    let bent = tangent / size.sqrt() * t.x - bitangent / size.sqrt() * t.y + n * t.z;
    if bent.length() <= 1e-6 {
        n
    } else {
        bent.normalize()
    }
}

#[test]
#[ignore = "requires GPU adapter; native viewer/camera separation, node inverse-transpose epsilon and native normal-map derivatives"]
fn gpu_model_game_native_viewer_node_normals_and_normal_map() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    let raw = Vec3::new(0.3, 1.0, 0.7);
    let mut g = game();
    g.native_from_preview = (Mat4::from_rotation_x(0.4)
        * Mat4::from_scale(Vec3::new(1.3, 0.7, 1.2)))
    .to_cols_array_2d();
    g.draw_viewer_native = Vec3::new(0.6, 0.2, 0.7).normalize().to_array();
    for node in [
        Mat4::IDENTITY,
        Mat4::from_rotation_y(0.4) * Mat4::from_scale(Vec3::new(1.5, 0.75, 1.0)),
    ] {
        for camera in [Mat4::IDENTITY, Mat4::from_rotation_z(0.3)] {
            let mut source = gray_scene(raw);
            node_transform(&mut source, node);
            let mut f = game_frame();
            f.view_projection = camera.to_cols_array_2d();
            // None of these Studio-only values is a valid Game input.
            f.eye = [f32::NAN; 3];
            f.light_direction = [f32::NAN; 3];
            f.ambient = f32::NAN;
            f.light_intensity = f32::NAN;
            let capture = render(&device, &queue, &pipeline, source, &f, &options(g));
            near(
                center(&capture),
                oracle_rgb([96; 3], native_normal(raw, node, &g), &g),
            );
        }
    }
    // No face-towards-inspection-eye flip in Game, even for open/back faces.
    for z in [-10.0, 10.0] {
        let mut f = game_frame();
        f.eye = [0.0, 0.0, z];
        let capture = render(
            &device,
            &queue,
            &pipeline,
            gray_scene(-Vec3::Y),
            &f,
            &options(game()),
        );
        near(center(&capture), [24, 24, 24, 255]);
    }
    // Large scale keeps the true inverse-transpose magnitude BELOW epsilon.
    let mut source = gray_scene(Vec3::Y);
    node_transform(&mut source, Mat4::from_scale(Vec3::splat(1e7)));
    let mut f = game_frame();
    f.view_projection = Mat4::from_scale(Vec3::splat(1e-7)).to_cols_array_2d();
    let capture = render(&device, &queue, &pipeline, source, &f, &options(game()));
    near(
        center(&capture),
        oracle_rgb([96; 3], DVec3::Z * 1e-7, &game()),
    );
    // Tangent frame from NATIVE position derivatives; a normal transformed in
    // native space paired with preview-space dpdx/dpdy would fail this oracle.
    let mut source = gray_scene(Vec3::Y);
    source.sidecars.normals = Some(sidecar([128, 218, 218, 255]));
    let p = &mut Arc::make_mut(&mut source.model).meshes[0].primitives[0];
    p.uvs = Some(
        p.positions
            .iter()
            .map(|p| [p[2] * 0.5 + 0.5, 0.5 - p[0] * 0.5])
            .collect(),
    );
    let full = DMat3::from_cols_array(
        &Mat3::from_mat4(Mat4::from_cols_array_2d(&g.native_from_preview))
            .to_cols_array()
            .map(f64::from),
    );
    let n = native_normal(Vec3::Y, Mat4::IDENTITY, &g).normalize();
    let t = DVec3::from_array([128.0, 218.0, 218.0].map(|v| v / 255.0 * 2.0 - 1.0));
    let bent = oracle_bent(
        n,
        t,
        full * DVec3::X,
        full * (-DVec3::Y),
        DVec2::new(0.5, 0.0),
        DVec2::new(0.0, 0.5),
    );
    for camera in [Mat4::IDENTITY, Mat4::from_rotation_z(-0.3)] {
        let mut f = game_frame();
        f.view_projection = camera.to_cols_array_2d();
        // source clone is not available; constructing the same worker fixture
        // twice keeps production DTO Arc ownership rules unchanged.
        let mut fixture = gray_scene(Vec3::Y);
        fixture.sidecars.normals = Some(sidecar([128, 218, 218, 255]));
        Arc::make_mut(&mut fixture.model).meshes[0].primitives[0].uvs = p.uvs.clone();
        let capture = render(&device, &queue, &pipeline, fixture, &f, &options(g));
        near(center(&capture), oracle_rgb([96; 3], bent, &g));
    }
    let error = gpu_wait(validation.pop());
    assert!(error.is_none(), "Game native normals: {error:?}");
}

#[test]
#[ignore = "requires GPU adapter; Game red/green/emissive precedence, private callback uniforms, fail-closed validation"]
fn gpu_model_game_material_priority_and_private_callbacks() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();
    for (mask, remap, emissive) in [
        ([255, 255, 0, 255], false, false),
        ([255, 255, 0, 255], true, false),
        ([0, 255, 0, 255], false, false),
        ([255, 255, 0, 255], true, true),
    ] {
        let mut source = gray_scene(-Vec3::Y);
        source.sidecars.mask = Some(sidecar(mask));
        let mut opts = options(game());
        if remap {
            opts.house_ramp = Some([[200, 40, 80]; 16]);
        }
        if emissive {
            let m = &mut Arc::make_mut(&mut source.model).materials[0];
            m.emissive_factor = [0.75, 0.0, 0.0];
        }
        let capture = render(&device, &queue, &pipeline, source, &game_frame(), &opts);
        let expected = if emissive {
            [225, 0, 0, 255]
        } else if mask[0] == 0 {
            [96, 96, 96, 255]
        } else if remap {
            [50, 10, 20, 255]
        } else {
            [24, 24, 24, 255]
        };
        near(center(&capture), expected);
    }
    let gpu = pipeline
        .upload(&device, &queue, Arc::new(gray_scene(Vec3::Y)))
        .unwrap();
    let mut first = game();
    first.page_brightness = [0.5; 32];
    let mut second = game();
    second.page_brightness = [1.5; 32];
    second.mode = GameModelLightMode::Diffuse;
    let mut encoder = device.create_command_encoder(&Default::default());
    let a = encode_capture_with_materials(
        &device,
        &mut encoder,
        &pipeline,
        &gpu,
        &game_frame(),
        wgpu::Color::TRANSPARENT,
        &options(first),
    );
    let b = encode_capture_with_materials(
        &device,
        &mut encoder,
        &pipeline,
        &gpu,
        &game_frame(),
        wgpu::Color::TRANSPARENT,
        &options(second),
    );
    let captures = finish_captures(&device, &queue, encoder, vec![a, b]);
    near(center(&captures[0]), [48, 48, 48, 255]);
    near(center(&captures[1]), [144, 144, 144, 255]);
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
    // Failure must not reserve a private frame or mutate scene/mip state.
    let mut invalid = game();
    invalid.page_brightness[2] = f32::NAN;
    assert!(
        pipeline
            .prepare_with_materials(&device, &gpu, &game_frame(), &options(invalid))
            .is_err()
    );
    let mut invalid_frame = game_frame();
    invalid_frame.view_projection[3][3] = 1e-8;
    assert!(
        pipeline
            .prepare_with_materials(&device, &gpu, &invalid_frame, &options(game()))
            .is_err()
    );
    assert_eq!(gpu.slots.load(Ordering::Acquire), 0);
    let mut held = Vec::new();
    for _ in 0..MAX_PREPARED_DRAWS {
        held.push(
            pipeline
                .prepare_with_materials(&device, &gpu, &game_frame(), &options(game()))
                .unwrap(),
        );
    }
    assert!(
        pipeline
            .prepare_with_materials(&device, &gpu, &game_frame(), &options(game()))
            .is_err()
    );
    drop(held);
    assert!(
        pipeline
            .prepare_with_materials(&device, &gpu, &game_frame(), &options(game()))
            .is_ok()
    );
    let error = gpu_wait(validation.pop());
    assert!(error.is_none(), "Game material lifecycle: {error:?}");
}

/// Small ART fixture whose body and Shadow parts share a triangle mesh. The
/// selected part's two-key HVA moves it off-screen at frame 1; production
/// shadows must still sample key 0. `body_offset` distinguishes Shadow
/// precedence from Body fallback. Duplicate triangle indices exercise the
/// stencil's binary coverage rule.
#[derive(Clone, Copy)]
enum ShadowTriangles {
    Single,
    Overlapping,
    Disjoint,
}

fn art_shadow_scene(
    has_shadow: bool,
    body_offset: f32,
    triangles: ShadowTriangles,
) -> ModelScene3d {
    let mut source = scene();
    let model = Arc::make_mut(&mut source.model);
    model.nodes[0].name = Some("body".into());
    model.nodes[0].transform = NodeTransform::Matrix(
        Mat4::from_translation(Vec3::new(0.0, 0.0, body_offset)).to_cols_array(),
    );
    model.nodes[1].name = has_shadow.then(|| "shadow".into());
    model.nodes[1].transform = NodeTransform::Trs(Default::default());
    let primitive = &mut model.meshes[0].primitives[0];
    for position in &mut primitive.positions {
        *position = position.map(|component| component * 0.3);
    }
    match triangles {
        ShadowTriangles::Single => {}
        ShadowTriangles::Overlapping => primitive.indices.extend_from_slice(&[0, 1, 2]),
        ShadowTriangles::Disjoint => {
            let original_positions = primitive.positions.clone();
            primitive
                .positions
                .extend(original_positions.iter().map(|p| [p[0], p[1], p[2] + 0.8]));
            if let Some(normals) = &mut primitive.normals {
                let original = normals.clone();
                normals.extend(original);
            }
            if let Some(uvs) = &mut primitive.uvs {
                let original = uvs.clone();
                uvs.extend(original);
            }
            if let Some(colors) = &mut primitive.colors {
                let original = colors.clone();
                colors.extend(original);
            }
            primitive.indices.extend_from_slice(&[3, 4, 5]);
        }
    }
    let animated_node = if has_shadow { 1 } else { 0 };
    model.animations.push(ModelAnimation {
        name: Some("shadow0".into()),
        channels: vec![AnimationChannel {
            node: animated_node,
            path: AnimationPath::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.0, 1.0],
            values: vec![[0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 4.0, 0.0]],
        }],
        duration: 1.0,
    });
    let body_bounds = model.part_bounds(0).unwrap();
    let mut parts = vec![GameModelPart3d {
        part: ModelPart::Body,
        root_node: 0,
        clip: (!has_shadow).then_some(0),
        frame_count: if has_shadow { 0 } else { 2 },
        rest_bounds: model.part_bounds(0),
        instances: 0..1,
    }];
    let mut instances = vec![GameModelInstance3d {
        part: ModelPart::Body,
        node: 0,
        mesh: 0,
        primitive: 0,
        rest_world: model.world_matrix_at(0, None),
        animation_bounds: None,
    }];
    if has_shadow {
        parts.push(GameModelPart3d {
            part: ModelPart::Shadow,
            root_node: 1,
            clip: Some(0),
            frame_count: 2,
            rest_bounds: model.part_bounds(1),
            instances: 1..2,
        });
        instances.push(GameModelInstance3d {
            part: ModelPart::Shadow,
            node: 1,
            mesh: 0,
            primitive: 0,
            rest_world: model.world_matrix_at(1, None),
            animation_bounds: None,
        });
    }
    source.game = Some(GameModelMetadata3d {
        art_root: "fixture-art.ini".into(),
        art_section: "FIXTURE".into(),
        declaration: ModelDecl {
            file: source.name.clone(),
            size: 1,
            voxels: None,
        },
        turret_offset: [0; 3],
        tilt_half_sizes: [1.0; 2],
        page_brightness: [0.5; 32],
        gltf_to_voxels: Mat4::from_cols_array_2d(&model_to_preview_matrix()).to_cols_array(),
        body_rest_bounds: ModelBounds {
            min: body_bounds.min,
            max: body_bounds.max,
        },
        parts,
        instances,
        animation_bounds: None,
    });
    source
}

/// Unlike the shared legacy readback helper, this path runs the ART shadow
/// pass, starts stencil at zero, then draws entities over it into one target.
fn pixel(image: &[u8], x: usize, y: usize) -> [u8; 4] {
    image[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4]
        .try_into()
        .unwrap()
}

fn assert_half_alpha(actual: [u8; 4], context: &str) {
    // RGBA8 conversion of a 0.5 blend is backend-rounded to 127 or 128.
    assert!(actual[3].abs_diff(128) <= 1, "{context}: {actual:?}");
}

fn render_art_shadow(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    pipeline: &ModelPipeline,
    source: ModelScene3d,
    frames: &[Option<u32>],
    visible: &[bool],
) -> Vec<u8> {
    let gpu = pipeline.upload(device, queue, Arc::new(source)).unwrap();
    let mut f = game_frame();
    // Cancel the locked ~3-pixel X light translation so projected coverage is
    // centered in the capture; body geometry itself gets no such translation.
    f.view_projection = Mat4::from_translation(Vec3::new(-3.0, 0.0, 0.0)).to_cols_array_2d();
    f.game_frames = Some(frames);
    f.visible = visible;
    let opts = options(game());
    let draw = pipeline
        .prepare_with_materials(device, &gpu, &f, &opts)
        .unwrap();
    let color = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ART shadow regression color"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let depth = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ART shadow regression depth stencil"),
        size: wgpu::Extent3d {
            width: 64,
            height: 64,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth24PlusStencil8,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let color_view = color.create_view(&Default::default());
    let depth_view = depth.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    pipeline.encode_mips(&mut encoder, &gpu);
    {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ART shadow mask and entity occlusion regression"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &color_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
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
        pass.set_stencil_reference(0);
        pipeline.draw_shadow(&mut pass, &gpu, &draw).unwrap();
        pipeline.draw(&mut pass, &gpu, &draw).unwrap();
    }
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ART shadow regression readback"),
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
    let submission = queue.submit([encoder.finish()]);
    let (send, receive) = std::sync::mpsc::sync_channel(1);
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            send.send(result).unwrap()
        });
    device
        .poll(wgpu::PollType::Wait {
            submission_index: submission,
            timeout: Some(std::time::Duration::from_secs(30)),
        })
        .unwrap();
    receive
        .recv_timeout(std::time::Duration::from_secs(1))
        .unwrap()
        .unwrap();
    let pixels = buffer.slice(..).get_mapped_range().unwrap().to_vec();
    buffer.unmap();
    pixels
}

#[test]
#[ignore = "requires GPU adapter; ART Shadow/Body source, HVA frame zero, binary stencil coverage and opaque occlusion"]
fn gpu_model_game_shadow_source_frame_zero_binary_coverage_and_occlusion() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let pipeline = ModelPipeline::new(&device).unwrap();

    // Named Shadow takes precedence over Body even when the body's geometry is
    // translated away. HVA frame 1 is also intentionally requested; the
    // projected shadow must remain at its frame-0 center. Duplicate triangles
    // overlap exactly, and stencil permits only the first coverage write.
    let shadow = render_art_shadow(
        &device,
        &queue,
        &pipeline,
        art_shadow_scene(true, 4.0, ShadowTriangles::Overlapping),
        &[Some(1), Some(1)],
        &[false, false],
    );
    let shadow_center = center(&shadow);
    assert_half_alpha(shadow_center, "overlapping Shadow triangles");
    let disjoint = render_art_shadow(
        &device,
        &queue,
        &pipeline,
        art_shadow_scene(true, 4.0, ShadowTriangles::Disjoint),
        &[Some(1), Some(1)],
        &[false, false],
    );
    assert_half_alpha(center(&disjoint), "first disjoint Shadow triangle");
    assert_half_alpha(pixel(&disjoint, 58, 32), "second disjoint Shadow triangle");
    assert_eq!(
        shadow_center[3],
        center(&disjoint)[3],
        "overlap must not accumulate alpha beyond one disjoint coverage"
    );

    // With no named Shadow part, the Body is the production fallback and its
    // own HVA is likewise sampled at frame zero, not the requested frame one.
    let body_fallback = render_art_shadow(
        &device,
        &queue,
        &pipeline,
        art_shadow_scene(false, 0.0, ShadowTriangles::Single),
        &[Some(1)],
        &[false],
    );
    let fallback_center = center(&body_fallback);
    assert_half_alpha(fallback_center, "Body fallback frame zero");

    // An opaque body over the projected mask replaces its half-alpha pixel.
    let occluded = render_art_shadow(
        &device,
        &queue,
        &pipeline,
        art_shadow_scene(true, 3.0, ShadowTriangles::Single),
        &[Some(0), Some(1)],
        &[true, false],
    );
    let entity_center = center(&occluded);
    assert_eq!(
        entity_center[3], 255,
        "opaque entity must occlude shadow: {entity_center:?}"
    );

    let error = gpu_wait(validation.pop());
    assert!(
        error.is_none(),
        "ART projected shadow GPU validation: {error:?}"
    );
}
