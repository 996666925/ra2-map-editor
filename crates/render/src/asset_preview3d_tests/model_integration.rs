//! Shared callback/cache/readback lifecycle for GLB, independently of the
//! material module's shader tests. No window or driver-VRAM claims here.
use super::*;
use ra2_map_assets::preview::model3d::{ModelInstance3d, ModelScene3d, ModelSidecars3d};
use vera20k_core::assets::model_file::{
    Model, ModelMesh, ModelNode, ModelPrimitive, NodeTransform, Trs,
};

fn model_scene(serial: usize) -> Arc<Scene3d> {
    let model = Arc::new(Model {
        nodes: vec![ModelNode {
            name: Some(format!("raw-{serial}")),
            transform: NodeTransform::Trs(Trs::default()),
            children: vec![],
            mesh: Some(0),
        }],
        parents: vec![None],
        roots: vec![0],
        meshes: vec![ModelMesh {
            name: None,
            primitives: vec![ModelPrimitive {
                positions: vec![[-0.8, 0.5, -0.8], [-0.8, 0.5, 0.8], [0.8, 0.5, 0.0]],
                normals: None,
                // Large UV derivatives force the shared callback to generate
                // and sample the non-base mip, rather than passing on level 0.
                uvs: Some(vec![[0., 0.], [0., 2048.], [2048., 0.]]),
                colors: None,
                indices: vec![0, 1, 2],
                material: None,
            }],
        }],
        materials: vec![],
        images: vec![],
        animations: vec![],
    });
    let payload = Arc::new(ModelScene3d {
        game: None,
        name: format!("shared-{serial}.glb"),
        source: "authored integration fixture".into(),
        instances: vec![ModelInstance3d {
            node: 0,
            mesh: 0,
            primitive: 0,
            rest_world: model.world_matrix_at(0, None),
            animation_bounds: Vec::new(),
        }],
        model,
        clips: vec![],
        rest_bounds: None,
        animation_bounds: None,
        sidecars: ModelSidecars3d {
            mask: Some(ra2_map_assets::preview::model3d::ModelTexture3d {
                name: "authored.mask.png".into(),
                source: "synthetic linear mask".into(),
                image: Arc::new(vera20k_core::assets::model_file::ModelImage {
                    width: 4,
                    height: 4,
                    rgba: [255, 0, 0, 255].repeat(16),
                }),
            }),
            ..Default::default()
        },
        dependencies: vec![],
        warnings: vec![],
        memory_bytes: 0,
    });
    let mut common = scene();
    common.name = payload.name.clone();
    common.parts.clear();
    common.vpl.clear();
    common.voxel_count = 0;
    common.model = Some(payload);
    Arc::new(common)
}

#[test]
#[ignore = "GPU; shared GLB/VXL cache, readback, clear and callback ownership"]
fn gpu_model_shared_cache_readback_source_switch_and_release() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let renderer = Renderer3d::new(&device, wgpu::TextureFormat::Bgra8Unorm);
    let mut weak_payloads = Vec::new();
    for serial in 0..24 {
        let source = if serial % 2 == 0 {
            model_scene(serial)
        } else {
            Arc::new(visible_scene())
        };
        if let Some(payload) = &source.model {
            weak_payloads.push(Arc::downgrade(payload));
        }
        let expected = geometry_bytes(&source, &device.limits()).unwrap();
        let mut frame = fixture_frame(source.clone());
        frame.style = Style3d::Unlit;
        if frame.scene.model.is_some() {
            frame.remap = Some([0, 255, 230]);
        }
        frame.size = [64 + (serial % 3) as u32 * 8, 64];
        let capture = ticket(&renderer);
        let mut encoder = device.create_command_encoder(&Default::default());
        let (prepared, warning) = renderer
            .prepare(&device, &queue, &mut encoder, &frame, Some(&capture.shared))
            .unwrap();
        assert!(warning.is_none(), "{warning:?}");
        assert_eq!(prepared._scene.bytes, expected);
        let stats = renderer
            .resource_stats()
            .expect("cache not busy outside prepare");
        assert_eq!(stats.scenes, 1);
        assert_eq!(stats.geometry_bytes, expected);
        assert_eq!(stats.targets, 1);
        assert_eq!(stats.readbacks, 1);
        queue.submit([encoder.finish()]);
        let image = await_capture(&capture, &device);
        assert!(
            image.rgba.as_chunks::<4>().0.iter().any(|p| p[3] > 0),
            "missing rendered geometry"
        );
        if let Some(hsv) = frame.remap {
            let expected = vera20k_core::rules::house_colors::build_scheme_ramp(hsv)[0];
            let offset = ((frame.size[1] / 2 * frame.size[0] + frame.size[0] / 2) * 4) as usize;
            for (actual, expected) in image.rgba[offset..offset + 3]
                .iter()
                .zip([expected.r, expected.g, expected.b])
            {
                assert!(
                    actual.abs_diff(expected) <= 1,
                    "outer GLB remap was not forwarded"
                );
            }
        }
        drop(image);
        drop(capture);
        drop(prepared);
        drop(frame);
        drop(source);
        // Force the worker to consume the wake before the next prepare.
        let cache = renderer.cache.lock().unwrap();
        renderer.clear();
        assert!(
            renderer.resource_stats().is_none(),
            "busy cache must not report empty"
        );
        drop(cache);
        assert_eq!(renderer.readbacks.load(Ordering::Acquire), 0);
        assert_eq!(await_cache_clear(&renderer), ResourceStats3d::default());
        assert!(weak_payloads.iter().all(|weak| weak.upgrade().is_none()));
    }
    assert!(gpu_wait(validation.pop()).is_none());
}

fn game_model_scene() -> Arc<Scene3d> {
    use ra2_map_assets::preview::model3d::{
        GameModelInstance3d, GameModelMetadata3d, GameModelPart3d, ModelBounds, ModelDecl,
        ModelPart,
    };
    use vera20k_core::assets::model_file::{
        AnimationChannel, AnimationPath, Interpolation, ModelAnimation,
    };

    let mut common = Arc::into_inner(model_scene(0)).unwrap();
    let payload = Arc::get_mut(common.model.as_mut().unwrap()).unwrap();
    let model = Arc::get_mut(&mut payload.model).unwrap();
    let mut geometry = model.meshes[0].clone();
    geometry.primitives[0].positions =
        vec![[-0.35, 0.5, -0.35], [-0.35, 0.5, 0.35], [0.35, 0.5, 0.0]];
    model.meshes.push(geometry);
    for (name, offset) in [("body", -1.0), ("turret7", 0.8)] {
        model.nodes.push(ModelNode {
            name: Some(name.into()),
            transform: NodeTransform::Trs(Trs {
                translation: [0.0, 0.0, offset],
                ..Default::default()
            }),
            children: vec![],
            mesh: Some(1),
        });
        model.parents.push(None);
    }
    model.animations.push(ModelAnimation {
        name: Some("turret7".into()),
        channels: vec![AnimationChannel {
            node: 2,
            path: AnimationPath::Translation,
            interpolation: Interpolation::Linear,
            times: vec![0.1, 0.37],
            values: vec![[0.0, 0.0, 0.8, 0.0], [0.0, 0.0, 1.5, 0.0]],
        }],
        duration: 0.37,
    });
    let parts = [ModelPart::Body, ModelPart::Turret(7)];
    let body_bounds = model.part_bounds(1).unwrap();
    payload.game = Some(GameModelMetadata3d {
        turret_offset: [0; 3],
        tilt_half_sizes: [1.0, 0.5],
        art_root: "artmd.ini".into(),
        art_section: "FIXTURE".into(),
        declaration: ModelDecl {
            file: payload.name.clone(),
            size: 4,
            voxels: None,
        },
        gltf_to_voxels: (Mat4::from_cols_array_2d(&model::model_to_preview_matrix())
            * Mat4::from_scale(Vec3::splat(0.5)))
        .to_cols_array(),
        body_rest_bounds: ModelBounds {
            min: body_bounds.min,
            max: body_bounds.max,
        },
        parts: parts
            .iter()
            .enumerate()
            .map(|(i, &part)| GameModelPart3d {
                part,
                root_node: i + 1,
                clip: (i == 1).then_some(0),
                frame_count: if i == 1 { 2 } else { 0 },
                rest_bounds: model.part_bounds(i + 1),
                instances: i..i + 1,
            })
            .collect(),
        instances: parts
            .iter()
            .enumerate()
            .map(|(i, &part)| GameModelInstance3d {
                part,
                node: i + 1,
                mesh: 1,
                primitive: 0,
                rest_world: model.world_matrix_at(i + 1, None),
                animation_bounds: None,
            })
            .collect(),
        animation_bounds: None,
        page_brightness: [0.5; 32],
    });
    Arc::new(common)
}

#[test]
#[ignore = "GPU; shared raw/ART geometry, numbered parts, continuous Game lighting and readback"]
fn gpu_model_game_parts_use_independent_instances_and_apply_voxel_root_once() {
    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let source = game_model_scene();
    let renderer = Renderer3d::new(&device, wgpu::TextureFormat::Bgra8Unorm);
    let mut frame = fixture_frame(source.clone());
    frame.style = Style3d::Unlit;
    let render = |frame: &Frame3d| {
        let capture = ticket(&renderer);
        let mut encoder = device.create_command_encoder(&Default::default());
        let (prepared, warning) = renderer
            .prepare(&device, &queue, &mut encoder, frame, Some(&capture.shared))
            .unwrap();
        assert!(warning.is_none(), "{warning:?}");
        let budget = prepared._scene.model.as_ref().unwrap().budget;
        assert_eq!(
            budget.primitives, 2,
            "both index spaces share one primitive union"
        );
        assert_eq!(
            budget.instances, 2,
            "charge the largest active instance table"
        );
        queue.submit([encoder.finish()]);
        await_capture(&capture, &device)
    };
    let pixel = |image: &ReadbackImage3d, x: usize| image.rgba.as_chunks::<4>().0[32 * 64 + x];
    let raw = render(&frame);
    assert_eq!(pixel(&raw, 32)[3], 255);
    frame.model_game_frames = Some(vec![None, None]);
    let game = render(&frame);
    assert_eq!(pixel(&game, 16)[3], 255, "body centered at voxel x=-0.5");
    assert_eq!(pixel(&game, 45)[3], 255, "turret7 centered at voxel x=0.4");
    assert_eq!(pixel(&game, 32)[3], 0);
    frame.visible = vec![false, true];
    frame.model_game_frames = Some(vec![None, Some(1)]);
    frame.style = Style3d::Game;
    let animated = render(&frame);
    assert_eq!(pixel(&animated, 16)[3], 0);
    assert_eq!(pixel(&animated, 45)[3], 0);
    let c = pixel(&animated, 56);
    assert_eq!(c[3], 255, "turret7 frame 1 centered at voxel x=0.75");
    assert!(c[..3].iter().all(|&ch| ch.abs_diff(128) <= 1), "{c:?}");

    // Body remains hidden and the animated turret has the same key. Only
    // its absolute ground heading changes, from +X to near -Y in the viewport.
    frame.model_ground_pose = Some(ra2_map_assets::preview::model3d::ModelGroundPose3d {
        turret_facing: 64,
        ..Default::default()
    });
    let mounted = render(&frame);
    assert_eq!(pixel(&mounted, 56)[3], 0);
    let foreground: Vec<_> = mounted
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .enumerate()
        .filter(|(_, rgba)| rgba[3] == 255)
        .collect();
    assert!(foreground.len() > 15);
    assert!(
        foreground.iter().all(|(i, rgba)| {
            (26..38).contains(&(i % 64))
                && (49..62).contains(&(i / 64))
                && rgba[..3].iter().all(|&ch| ch.abs_diff(128) <= 1)
        }),
        "Mounted turret samples: {foreground:?}"
    );

    assert!(gpu_wait(validation.pop()).is_none());
}

#[test]
#[ignore = "GPU; aircraft body and independent frame-zero shadow projection/readback"]
fn gpu_model_aircraft_pose_callback_renders_pose_variants() {
    use ra2_map_assets::preview::model3d::ModelAircraftPose3d;
    use vera20k_core::rules::locomotor_type::LocomotorKind;

    let (device, queue) = gpu_device();
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let renderer = Renderer3d::new(&device, wgpu::TextureFormat::Bgra8Unorm);
    let source = game_model_scene();
    let mut frame = fixture_frame(source);
    frame.model_game_frames = Some(vec![None, None]);
    frame.model_aircraft_pose = Some(ModelAircraftPose3d {
        locomotor: LocomotorKind::Fly,
        primary_facing: 0x1800,
        secondary_facing: 0x6000,
        pitch: 0.22,
        roll: -0.13,
        considered_aircraft: true,
        ground_slope: 4,
        ground_anchor: [0.0, 0.0],
        shadow_bottom: 0.0, // Resolved from the actual frame-zero shadow source by prepare.
    });

    let render = |frame: &Frame3d| {
        let capture = ticket(&renderer);
        let mut encoder = device.create_command_encoder(&Default::default());
        let (prepared, warning) = renderer
            .prepare(&device, &queue, &mut encoder, frame, Some(&capture.shared))
            .unwrap();
        assert!(warning.is_none(), "{warning:?}");
        queue.submit([encoder.finish()]);
        let image = await_capture(&capture, &device);
        drop(prepared);
        image
    };
    for pose in [
        ModelAircraftPose3d {
            pitch: -0.25,
            ..frame.model_aircraft_pose.unwrap()
        },
        ModelAircraftPose3d {
            ground_slope: 9,
            ..frame.model_aircraft_pose.unwrap()
        },
        ModelAircraftPose3d {
            considered_aircraft: false,
            ..frame.model_aircraft_pose.unwrap()
        },
    ] {
        frame.model_aircraft_pose = Some(pose);
        let image = render(&frame);
        assert!(
            image
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .any(|rgba| rgba[3] == 255),
            "aircraft pose produced no opaque GPU pixels"
        );
    }
    frame.model_aircraft_pose = None;
    frame.model_ground_pose = None;
    let legacy = render(&frame);
    assert!(
        legacy
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|rgba| rgba[3] == 255)
    );
    assert!(gpu_wait(validation.pop()).is_none());
}
