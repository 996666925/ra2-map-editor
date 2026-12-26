//! Exercise the actual shader at fractional zoom and pan, including atlas/alpha edges.
use super::*;
use ra2_map_scene::visual::ViewOptions;

fn gpu_device() -> (wgpu::Device, wgpu::Queue) {
    gpu_device_with_limits(wgpu::Limits::default())
}

fn gpu_device_with_limits(limits: wgpu::Limits) -> (wgpu::Device, wgpu::Queue) {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(async {
        let adapter = instance.request_adapter(&Default::default()).await.unwrap();
        adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: limits,
                ..Default::default()
            })
            .await
            .unwrap()
    });
    loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => break result,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}

#[test]
#[ignore = "requires a GPU adapter; forces multiple terrain pages with small synthetic textures"]
fn paged_terrain_preserves_color_alpha_depth_and_cached_updates() {
    let (device, queue) = gpu_device_with_limits(wgpu::Limits {
        max_texture_dimension_2d: 64,
        ..Default::default()
    });
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut install = fixture.install();
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "paged-terrain.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let mut cells = scene.cells.iter().take(3).cloned().collect::<Vec<_>>();
    let mut images = HashMap::new();
    for (id, (cell, color)) in cells
        .iter_mut()
        .zip([[200, 0, 0, 255], [0, 200, 0, 255], [0, 0, 200, 255]])
        .enumerate()
    {
        cell.tile_id = id as u16;
        cell.sub_tile = 0;
        cell.variant = 0;
        cell.screen_x = 0.;
        cell.screen_y = 0.;
        cell.z = 0;
        let mut rgba = color.repeat(64 * 64);
        if id == 1 {
            rgba[3] = 0;
        }
        images.insert(
            MapScene::key(cell),
            Arc::new(TileImage {
                mip_mask: Vec::new(),
                rgba,
                depth: vec![[20, 10, 30][id]; 64 * 64],
                width: 64,
                height: 64,
                offset_x: 0,
                offset_y: 0,
            }),
        );
    }
    scene.cells = cells.into();
    scene.images = Arc::new(images);
    scene.visual = Arc::new(ra2_map_scene::visual::VisualScene::default());
    let mut pipelines = None;
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut pipelines,
    )
    .unwrap();
    assert_eq!(gpu.atlas_size, [64, 64, 3]);
    assert_eq!(gpu.update_stats()["terrain_atlas_pages"], 3);
    assert_eq!(gpu.atlas_bytes, 64 * 64 * 3 * 5);
    assert_eq!(gpu.uploaded_texture_bytes, gpu.atlas_bytes);
    let render = |gpu: &TerrainGpu| {
        let target = gpu.target(&device, [64, 64]);
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.render(
            &mut encoder,
            &queue,
            &target,
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(64., 64.)),
        );
        queue.submit([encoder.finish()]);
        target
            .read_region(&device, &queue, [0, 0], [64, 64])
            .unwrap()
    };
    let before = render(&gpu);
    assert_eq!(&before[..4], &[200, 0, 0, 255]);
    assert!(
        before[4..]
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p == &[0, 200, 0, 255])
    );
    scene.cells.make_mut()[2].z = 2;
    let updated = TerrainGpu::new_cached(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut pipelines,
        Some(&gpu),
    )
    .unwrap();
    assert!(updated.atlas_reused);
    assert_eq!(updated.uploaded_texture_bytes, 0);
    assert_eq!(updated.atlas_size, gpu.atlas_size);
    let full = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut pipelines,
    )
    .unwrap();
    let after = render(&updated);
    assert!(
        after
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| p == &[0, 0, 200, 255])
    );
    assert_eq!(after, render(&full));
    assert_eq!(render(&gpu), before);
}

#[test]
#[ignore = "requires a GPU adapter; compares incremental and full terrain publication"]
fn terrain_refresh_reuses_atlas_and_only_uploads_changed_instance_chunks() {
    use ra2_map_document::{
        document::{MapDocument, Target, TerrainValue, Value},
        lighting::Profile,
        new_map::NewMapOptions,
    };
    use ra2_map_scene::{map::load_scene_bytes, work::update_records};

    let (device, queue) = gpu_device();
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let initial = load_scene_bytes(
        &mut install,
        "terrain-incremental.map",
        "test".into(),
        bytes.clone(),
        std::time::Instant::now(),
    )
    .unwrap();
    let mut doc = MapDocument::new(initial.source.edit_base.as_ref().unwrap().clone());
    let before = doc.snapshot();
    let value = doc.terrain([20, 20]).unwrap();
    doc.set(
        Target::Terrain([20, 20]),
        Some(Value::Terrain(TerrainValue {
            level: value.level.saturating_add(1),
            ..value
        })),
    )
    .unwrap();
    doc.commit("raise one cell");
    let incremental_scene = update_records(
        &initial,
        &before,
        &doc.snapshot(),
        &install,
        Profile::Normal,
        &|| false,
    )
    .unwrap()
    .unwrap();
    let full_scene = load_scene_bytes(
        &mut install,
        "terrain-incremental.map",
        "full".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    assert_eq!(incremental_scene.bounds, full_scene.bounds);
    assert_eq!(incremental_scene.cells.len(), full_scene.cells.len());
    for (incremental, full) in incremental_scene.cells.iter().zip(&full_scene.cells) {
        assert_eq!(
            (
                incremental.rx,
                incremental.ry,
                incremental.z,
                incremental.tile_id,
                incremental.sub_tile,
                incremental.variant
            ),
            (
                full.rx,
                full.ry,
                full.z,
                full.tile_id,
                full.sub_tile,
                full.variant
            )
        );
        let point = egui::pos2(incremental.screen_x + 2., incremental.screen_y + 0.5);
        assert_eq!(incremental_scene.pick(point), full_scene.pick(point));
    }

    let mut pipelines = None;
    let initial_gpu = TerrainGpu::new_cached(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &initial,
        &mut pipelines,
        None,
    )
    .unwrap();
    let incremental_gpu = TerrainGpu::new_cached(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &incremental_scene,
        &mut pipelines,
        Some(&initial_gpu),
    )
    .unwrap();
    let full_gpu = TerrainGpu::new_cached(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &full_scene,
        &mut pipelines,
        None,
    )
    .unwrap();
    let stats = incremental_gpu.update_stats();
    assert!(stats["terrain_atlas_reused"].as_bool().unwrap());
    assert_eq!(stats["uploaded_terrain_texture_bytes"].as_u64(), Some(0));
    let instance_count = stats["terrain_instance_count"].as_u64().unwrap();
    let uploaded_chunks = stats["uploaded_terrain_instance_chunks"].as_u64().unwrap();
    let reused_chunks = stats["reused_terrain_instance_chunks"].as_u64().unwrap();
    assert!(uploaded_chunks >= 1);
    assert!(reused_chunks >= 1);
    assert_eq!(
        uploaded_chunks + reused_chunks,
        instance_count.div_ceil(256)
    );
    assert_eq!(
        stats["uploaded_terrain_instance_bytes"].as_u64().unwrap()
            + stats["copied_terrain_instance_bytes"].as_u64().unwrap(),
        instance_count * 32
    );
    assert!(
        stats["uploaded_terrain_instance_bytes"].as_u64().unwrap()
            < stats["terrain_instance_count"].as_u64().unwrap() * 32,
        "single-cell edit should upload fewer bytes than a full terrain instance rebuild"
    );

    let world = full_scene.bounds;
    let size = [512, 512];
    let render = |gpu: &TerrainGpu| {
        let target = gpu.target(&device, size);
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.render(&mut encoder, &queue, &target, world);
        queue.submit([encoder.finish()]);
        target.read_region(&device, &queue, [0, 0], size).unwrap()
    };
    let old_scene_pixels = render(&initial_gpu);
    let incremental_pixels = render(&incremental_gpu);
    let full_pixels = render(&full_gpu);
    assert_eq!(incremental_pixels, full_pixels);
    assert_eq!(render(&initial_gpu), old_scene_pixels);

    // A changed image owner must invalidate the atlas even if the replacement
    // happens to contain byte-identical pixels; the conservative full upload is
    // the reference path for resource changes that cannot be proven local.
    let mut alternate_scene = incremental_scene.clone();
    let key = *alternate_scene.images.keys().next().unwrap();
    let image = &alternate_scene.images[&key];
    let duplicate = Arc::new(TileImage {
        mip_mask: image.mip_mask.clone(),
        rgba: image.rgba.clone(),
        depth: image.depth.clone(),
        width: image.width,
        height: image.height,
        offset_x: image.offset_x,
        offset_y: image.offset_y,
    });
    Arc::make_mut(&mut alternate_scene.images).insert(key, duplicate);
    let fallback_gpu = TerrainGpu::new_cached(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &alternate_scene,
        &mut pipelines,
        Some(&initial_gpu),
    )
    .unwrap();
    let fallback_stats = fallback_gpu.update_stats();
    assert!(!fallback_stats["terrain_atlas_reused"].as_bool().unwrap());
    assert_eq!(
        fallback_stats["uploaded_terrain_texture_bytes"].as_u64(),
        fallback_stats["terrain_atlas_bytes"].as_u64()
    );
    assert_eq!(render(&fallback_gpu), incremental_pixels);
}

// The default 4x2 test tile can disappear entirely at overview scales.
fn full_size_clear_tile(fixture: &ra2_map_assets::test_support::Fixture) {
    let mut tmp: Vec<u8> = [1u32, 1, 60, 30, 20]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    tmp.resize(20 + 52, 0);
    tmp.resize(20 + 52 + 900, 1);
    std::fs::write(fixture.0.join("clear01.tem"), tmp).unwrap();
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn framework_digit_magnification_matches_cpu_coverage() {
    let (device, queue) = gpu_device();
    let fixture = ra2_map_assets::test_support::Fixture::new();
    full_size_clear_tile(&fixture);
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "framework-digits.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 40,
            level: 36,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    assert!(
        scene.visual.surfaces.iter().any(|surface| {
            surface.size == [60, 30]
                && surface
                    .framework
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p == &[35, 28, 47, 255])
        }),
        "fixture must include the generated height digits"
    );
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut None,
    )
    .unwrap();
    let size = [512, 256];
    let target = gpu.target(&device, size);
    let cell = scene
        .cells
        .iter()
        .find(|c| c.rx == 40 && c.ry == 40)
        .unwrap();
    let center = egui::pos2(cell.screen_x + 30., cell.screen_y + 15.);
    let output =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/framework-digits");
    std::fs::create_dir_all(&output).unwrap();
    // Compare ordinary filtering and framework strokes at reduced, native and enlarged scales.
    for framework in [false, true] {
        for zoom in [0.75, 1., 1.25, 2.45, 3.1, 5.] {
            for phase in [0.137, 0.371] {
                let rect = egui::Rect::from_center_size(
                    center + egui::vec2(phase, phase),
                    egui::vec2(size[0] as f32, size[1] as f32) / zoom,
                );
                let options = ViewOptions {
                    framework,
                    ..Default::default()
                };
                let mut encoder = device.create_command_encoder(&Default::default());
                gpu.world
                    .render(&mut encoder, &queue, &target, rect, options);
                queue.submit([encoder.finish()]);
                let actual = target.read_region(&device, &queue, [0, 0], size).unwrap();
                let expected = scene.visual.raster(rect, size, options).unwrap();
                let error = actual
                    .iter()
                    .zip(&expected)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap();
                if error > 2 {
                    image::save_buffer(
                        output.join("actual.png"),
                        &actual,
                        size[0],
                        size[1],
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                    image::save_buffer(
                        output.join("expected.png"),
                        &expected,
                        size[0],
                        size[1],
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                    let pixel = actual
                        .iter()
                        .zip(&expected)
                        .position(|(a, b)| a.abs_diff(*b) == error)
                        .unwrap()
                        / 4;
                    eprintln!(
                        "max error at {}, {}: {:?} vs {:?}",
                        pixel % size[0] as usize,
                        pixel / size[0] as usize,
                        &actual[pixel * 4..pixel * 4 + 4],
                        &expected[pixel * 4..pixel * 4 + 4]
                    );
                }
                assert!(
                    error <= 2,
                    "framework={framework}, zoom={zoom}, phase={phase}, error={error}"
                );
                if framework && zoom == 2.45 && phase == 0.371 {
                    image::save_buffer(
                        output.join("after.png"),
                        &actual,
                        size[0],
                        size[1],
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                    let mut nearest = (*scene.visual).clone();
                    for surface in &mut nearest.surfaces {
                        let surface = Arc::make_mut(surface);
                        if !surface.framework.is_empty() {
                            surface.rgba.clone_from(&surface.framework);
                        }
                    }
                    let before = nearest
                        .raster(
                            rect,
                            size,
                            ViewOptions {
                                lighting: false,
                                ..Default::default()
                            },
                        )
                        .unwrap();
                    image::save_buffer(
                        output.join("before.png"),
                        &before,
                        size[0],
                        size[1],
                        image::ColorType::Rgba8,
                    )
                    .unwrap();
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn cut_replaces_old_cliff_pixels_and_cancel_restores_them() {
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions};
    use ra2_map_scene::{
        cliff_authoring::{self, CliffCut, CutSide},
        cliff_tools,
        map::load_scene_bytes,
    };
    let (device, queue) = gpu_device();
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let mut load = |bytes| {
        load_scene_bytes(
            &mut install,
            "cut.map",
            "test".into(),
            bytes,
            std::time::Instant::now(),
        )
        .unwrap()
    };
    let flat = load(
        NewMapOptions {
            width: 40,
            height: 40,
            level: 4,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
    );
    let mut doc = MapDocument::new(flat.source.edit_base.as_ref().unwrap().clone());
    let plateau = cliff_tools::rectangle([26, 26], [50, 50]);
    cliff_authoring::reshape(&doc, &flat, plateau.clone(), 4, false)
        .unwrap()
        .apply(&mut doc)
        .unwrap();
    doc.commit("plateau");
    let before = doc.snapshot().bytes().unwrap();
    let scene = load(before.clone());
    let mut pipelines = None;
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut pipelines,
    )
    .unwrap();
    let size = [1024, 640];
    let world = egui::Rect::from_center_size(
        egui::pos2(0., 1070.),
        egui::vec2(size[0] as f32, size[1] as f32),
    );
    let target = gpu.target(&device, size);
    let render =
        |gpu: &TerrainGpu, target: &Target, options, preview: Option<&TerrainPreviewGpu>| {
            let mut encoder = device.create_command_encoder(&Default::default());
            gpu.world.render_layer(
                &mut encoder,
                &queue,
                target,
                world,
                options,
                crate::world_gpu::TerrainLayer::Opaque(preview),
            );
            queue.submit([encoder.finish()]);
            target.read_region(&device, &queue, [0, 0], size).unwrap()
        };
    let line = [[38, 20], [38, 49]];
    let seed = CliffCut::first_wall(&doc, &scene, line[0], line[1]).unwrap();
    let cut = CliffCut::select(&doc, &scene, seed).unwrap();
    for plan in [
        cut.plan_line(&doc, &scene, line, CutSide::Left, None)
            .unwrap(),
        cliff_authoring::reshape(&doc, &scene, plateau, 4, true).unwrap(),
    ] {
        let projection = scene
            .visual
            .terrain_preview(&scene.palette, &plan.edits)
            .unwrap();
        assert_eq!(projection.replaced.len(), plan.edits.len());
        let patch = gpu
            .prepare_terrain_preview(&device, &queue, &target, projection)
            .unwrap();
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        let mut result = doc.fork();
        plan.apply(&mut result).unwrap();
        let committed = load(result.snapshot().bytes().unwrap());
        let revised_gpu = TerrainGpu::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8Unorm,
            &committed,
            &mut pipelines,
        )
        .unwrap();
        let revised_target = revised_gpu.target(&device, size);
        for framework in [false, true] {
            let options = ViewOptions {
                framework,
                lighting: false,
                ..Default::default()
            };
            let old = render(&gpu, &target, options, None);
            let preview = render(&gpu, &target, options, Some(&patch));
            let expected = render(&revised_gpu, &revised_target, options, None);
            assert!(
                old != expected,
                "fixture must have visible cliff pixels to remove"
            );
            assert!(
                preview == expected,
                "cut preview differs from rebuilt terrain (framework={framework})"
            );
            let hits = target.viewport_stats().cache_hits;
            assert!(render(&gpu, &target, options, Some(&patch)) == expected);
            assert_eq!(target.viewport_stats().cache_hits, hits + 1);
            assert!(render(&gpu, &target, options, None) == old);
        }
    }
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn unlit_mask_gpu_matches_cpu_for_boolean_and_full_byte_masks() {
    let (device, queue) = gpu_device();
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut install = fixture.install();
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "unlit.map",
        "test".into(),
        ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let visual = Arc::make_mut(&mut scene.visual);
    for surface in &mut visual.surfaces {
        let surface = Arc::make_mut(surface);
        for pixel in surface.rgba.as_chunks_mut::<4>().0 {
            pixel[..3].copy_from_slice(&[200, 100, 50]);
        }
        surface.unlit = (0..surface.depth.len())
            .map(|i| [0, 1, 255][i % 3])
            .collect();
    }
    for draw in &mut visual.draws {
        draw.tint = [0.5, 0.25, 0.1];
    }
    let first = &visual.draws[0];
    let rect = egui::Rect::from_min_size(
        egui::pos2(first.position[0], first.position[1]),
        egui::vec2(4., 2.),
    );
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut None,
    )
    .unwrap();
    let size = [96, 32];
    let target = gpu.target(&device, size);
    for lighting in [true, false] {
        let options = ViewOptions {
            lighting,
            ..Default::default()
        };
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.world
            .render(&mut encoder, &queue, &target, rect, options);
        queue.submit([encoder.finish()]);
        let actual = target.read_region(&device, &queue, [0, 0], size).unwrap();
        let expected = scene.visual.raster(rect, size, options).unwrap();
        assert!(
            expected.as_chunks::<4>().0.contains(&[200, 100, 50, 255]),
            "fixture must draw unlit pixels"
        );
        assert!(
            actual
                .iter()
                .zip(&expected)
                .all(|(a, b)| a.abs_diff(*b) <= 1),
            "GPU and CPU must agree for unlit masks when lighting={lighting}"
        );
    }
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn nested_rectangle_cut_preview_matches_rebuilt_terrain() {
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions};
    use ra2_map_scene::{cliff_authoring, cliff_tools, map::load_scene_bytes};

    let (device, queue) = gpu_device();
    let fixture = ra2_map_assets::test_support::Fixture::with_authoring();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let initial_scene = load_scene_bytes(
        &mut install,
        "nested-cut.map",
        "test".into(),
        NewMapOptions {
            width: 100,
            height: 100,
            level: 0,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let mut doc = MapDocument::new(initial_scene.source.edit_base.as_ref().unwrap().clone());
    for (bounds, base) in [
        (([40, 40], [120, 120]), 0),
        (([52, 52], [108, 108]), 4),
        (([64, 64], [96, 96]), 8),
    ] {
        cliff_authoring::reshape(
            &doc,
            &initial_scene,
            cliff_tools::rectangle(bounds.0, bounds.1),
            base,
            false,
        )
        .unwrap()
        .apply(&mut doc)
        .unwrap();
        doc.commit("nested tier");
    }

    let before = doc.snapshot().bytes().unwrap();
    let scene = load_scene_bytes(
        &mut install,
        "nested-cut.map",
        "test".into(),
        before.clone(),
        std::time::Instant::now(),
    )
    .unwrap();
    let plan = cliff_authoring::rectangle_cut(
        &doc,
        &scene,
        [45, 80],
        cliff_tools::rectangle([45, 80], [48, 85]),
        None,
    )
    .unwrap();
    let projection = scene
        .visual
        .terrain_preview(&scene.palette, &plan.edits)
        .unwrap();
    assert_eq!(projection.replaced.len(), plan.edits.len());

    let mut pipelines = None;
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut pipelines,
    )
    .unwrap();
    let size = [1024, 640];
    let world = egui::Rect::from_center_size(egui::pos2(0., 2400.), egui::vec2(4096., 2560.));
    let target = gpu.target(&device, size);
    let patch = gpu
        .prepare_terrain_preview(&device, &queue, &target, projection)
        .unwrap();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);

    let mut result = doc.fork();
    plan.apply(&mut result).unwrap();
    let committed = load_scene_bytes(
        &mut install,
        "nested-cut.map",
        "test".into(),
        result.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let revised_gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &committed,
        &mut pipelines,
    )
    .unwrap();
    let revised_target = revised_gpu.target(&device, size);
    let render =
        |gpu: &TerrainGpu, target: &Target, options, preview: Option<&TerrainPreviewGpu>| {
            let mut encoder = device.create_command_encoder(&Default::default());
            gpu.world.render_layer(
                &mut encoder,
                &queue,
                target,
                world,
                options,
                crate::world_gpu::TerrainLayer::Opaque(preview),
            );
            queue.submit([encoder.finish()]);
            target.read_region(&device, &queue, [0, 0], size).unwrap()
        };
    for framework in [false, true] {
        let options = ViewOptions {
            framework,
            lighting: false,
            ..Default::default()
        };
        let old = render(&gpu, &target, options, None);
        let preview = render(&gpu, &target, options, Some(&patch));
        let expected = render(&revised_gpu, &revised_target, options, None);
        assert!(
            old != expected,
            "the nested cut must change visible terrain"
        );
        assert_eq!(
            preview, expected,
            "nested cut preview differs from committed terrain (framework={framework})"
        );
        assert_eq!(render(&gpu, &target, options, None), old);
    }
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn lamp_and_mip_sampling_matches_cpu_across_zoom_levels() {
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};
    let (device, queue) = gpu_device();
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    let path = fixture.0.join("rulesmd.ini");
    let rules = std::fs::read_to_string(&path)
        .unwrap()
        .replace("[GUN]", "[GUN]\nLightIntensity=-0.5\nLightVisibility=1024");
    std::fs::write(path, rules).unwrap();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("lamp.map".into(), "test".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    doc.add_record("Structures", [20, 20], "Neutral", "GUN")
        .unwrap();
    doc.commit("place light");
    let mut scene = ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "lamp.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let [sx, sy] = scene
        .cells
        .iter()
        .find(|c| c.rx == 20 && c.ry == 20)
        .map(|c| [c.screen_x, c.screen_y])
        .unwrap();
    let visual = Arc::make_mut(&mut scene.visual);
    assert!(visual.lamps.is_some());
    // The fixture's normal 4x2 clear tile leaves most of the viewport empty.
    // Use a 60x30 tile with a raised patch to exercise per-pixel ground projection.
    let draw = visual
        .draws
        .iter_mut()
        .find(|draw| draw.layer == 0 && draw.position == [sx, sy])
        .unwrap();
    draw.light_level = Some((0, ra2_map_scene::visual::LampMode::TerrainDepth));
    let mut tile = (*visual.surfaces[draw.surface]).clone();
    tile.size = [60, 30];
    tile.rgba = vec![255; 60 * 30 * 4];
    tile.framework.clear();
    tile.mip_mask = vec![1; 60 * 30];
    tile.mip_mask[60 * 15 + 31] = 0;
    tile.depth = (0..1800u16)
        .map(|i| 32768 + 29 - i / 60 + if i % 60 < 30 { 12 } else { 0 })
        .collect();
    draw.surface = visual.surfaces.len();
    visual.surfaces.push(Arc::new(tile));
    for s in &mut visual.surfaces {
        let s = Arc::make_mut(s);
        for (i, px) in s.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if px[3] != 0 {
                px[..3].fill(if i % 2 == 0 { 180 } else { 60 });
            }
        }
    }
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut None,
    )
    .unwrap();
    let size = [120, 80];
    let target = gpu.target(&device, size);
    for zoom in [0.5, 0.75, 1., 1.25, 2.] {
        let rect = egui::Rect::from_center_size(
            egui::pos2(sx + 30.137, sy + 15.137),
            egui::vec2(120., 80.) / zoom,
        );
        let options = ViewOptions::default();
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.world
            .render(&mut encoder, &queue, &target, rect, options);
        queue.submit([encoder.finish()]);
        let actual = target.read_region(&device, &queue, [0, 0], size).unwrap();
        let expected = scene.visual.raster(rect, size, options).unwrap();
        let error = actual
            .iter()
            .zip(expected)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap();
        assert!(error <= 2, "zoom {zoom}, max error {error}");
    }
}

fn pan_scene(side: u16) -> MapScene {
    use ra2_map_document::{document::MapDocument, new_map::NewMapOptions, source::SourceMap};
    let fixture = ra2_map_assets::test_support::Fixture::with_shp_turret();
    full_size_clear_tile(&fixture);
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let bytes = NewMapOptions {
        width: side,
        height: side,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("pan.map".into(), "test".into(), bytes).unwrap();
    let mut doc = MapDocument::new(source.edit_base.unwrap());
    doc.add_record("Structures", [side, side], "Neutral", "GUN")
        .unwrap();
    doc.commit("place building");
    ra2_map_scene::map::load_scene_bytes(
        &mut install,
        "pan.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap()
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn dense_pan_reuses_draws_without_changing_pixels() {
    let (device, queue) = gpu_device();
    let scene = pan_scene(96);
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut None,
    )
    .unwrap();
    let size = [900, 600];
    let target = gpu.target(&device, size);
    // Move the building into view and compare each pan to a new, tightly
    // culled target, including a layer change and a jump out of the map.
    let render = |target: &Target, rect, options| {
        let mut encoder = device.create_command_encoder(&Default::default());
        gpu.world
            .render(&mut encoder, &queue, target, rect, options);
        queue.submit([encoder.finish()]);
        target.read_region(&device, &queue, [0, 0], size).unwrap()
    };
    let mut reuses = target.viewport_stats().visibility_reuses;
    for (offset, objects, reuse) in [
        (1500., true, false),
        (1420., true, false),
        (1300.5, true, true),
        (1240., false, false),
        (1190., true, false),
        (-30., true, false),
        (-35., true, true),
        (10000., true, false),
        (0., true, false),
    ] {
        let rect = egui::Rect::from_center_size(
            scene.bounds.center() + egui::vec2(offset + 0.137, 0.137),
            egui::vec2(2700., 1800.),
        );
        let options = ViewOptions {
            objects,
            ..Default::default()
        };
        let actual = render(&target, rect, options);
        let fresh = render(&gpu.target(&device, size), rect, options);
        assert!(actual == fresh, "pan offset={offset}, objects={objects}");
        reuses += usize::from(reuse);
        assert_eq!(target.viewport_stats().visibility_reuses, reuses);
    }
    // Sparse views should keep tight culling even on consecutive small moves.
    for dx in [0., 10., 20.] {
        let rect = egui::Rect::from_center_size(
            scene.bounds.center() + egui::vec2(dx, 0.),
            egui::vec2(900., 600.),
        );
        render(&target, rect, ViewOptions::default());
        assert_eq!(target.viewport_stats().visibility_reuses, reuses);
    }
    // Zoom through fit, reverse direction and change a layer. Only two
    // consecutive whole-scene views with identical layers may share the list.
    let bounds = gpu.world.bounds().unwrap();
    for (scale, objects, reuse) in [
        (1.2, true, false),
        (2., true, true),
        (1.5, true, true),
        (1.4, false, false),
        (0.7, false, false),
        (1.6, false, false),
    ] {
        let rect = egui::Rect::from_center_size(bounds.center(), bounds.size() * scale);
        let options = ViewOptions {
            objects,
            ..Default::default()
        };
        let actual = render(&target, rect, options);
        let fresh = render(&gpu.target(&device, size), rect, options);
        assert!(actual == fresh, "zoom scale={scale}, objects={objects}");
        reuses += usize::from(reuse);
        assert_eq!(target.viewport_stats().visibility_reuses, reuses);
    }
}

fn composite(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    framebuffer: &Target,
    draw: &Draw,
) -> Vec<u8> {
    use egui_wgpu::CallbackTrait;
    let size = framebuffer.size;
    let viewport =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
    let mut encoder = device.create_command_encoder(&Default::default());
    let mut resources = egui_wgpu::CallbackResources::default();
    let screen = egui_wgpu::ScreenDescriptor {
        size_in_pixels: size,
        pixels_per_point: 1.,
    };
    draw.prepare(device, queue, &screen, &mut encoder, &mut resources);
    {
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &framebuffer.color_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: Default::default(),
                })],
                ..Default::default()
            })
            .forget_lifetime();
        draw.paint(
            egui::PaintCallbackInfo {
                viewport,
                clip_rect: viewport,
                pixels_per_point: 1.,
                screen_size_px: size,
            },
            &mut pass,
            &resources,
        );
    }
    queue.submit([encoder.finish()]);
    framebuffer
        .read_region(device, queue, [0, 0], size)
        .unwrap()
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn fractional_zoom_pan_preserves_the_exact_camera() {
    let (device, queue) = gpu_device();
    let scene = pan_scene(96);
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut None,
    )
    .unwrap();
    let size = [1698, 1000];
    let framebuffer = gpu.target(&device, size);
    let target = gpu.target(&device, size);
    // 70% at 1.75 pixels per point. Reverse direction across fractional pixel
    // boundaries, then stay still and toggle a layer at the same position.
    let extent = egui::vec2(size[0] as f32, size[1] as f32) / 0.70;
    let mut renders = 0;
    let mut hits = 0;
    for (step, objects, changed) in [
        (0., true, true),
        (1., true, true),
        (-1., true, true),
        (-1., true, false),
        (-1., false, true),
        (1., true, true),
    ] {
        let center = scene.bounds.center() + egui::vec2(86., 39.) * (step / 0.4);
        let world = egui::Rect::from_center_size(center, extent);
        let options = ViewOptions {
            objects,
            ..Default::default()
        };
        let draw = gpu.pan_draw(&device, target.clone(), world, options);
        assert!(draw.crop.is_none());
        assert_eq!(draw.world, world);
        let actual = composite(&device, &queue, &framebuffer, &draw);
        renders += usize::from(changed);
        hits += usize::from(!changed);
        assert_eq!(target.viewport_stats().scene_renders, renders);
        assert_eq!(target.viewport_stats().cache_hits, hits);
        let reference = Draw {
            gpu: gpu.clone(),
            target: gpu.target(&device, size),
            world,
            options,
            preview: None,
            transparent: false,
            crop: None,
        };
        let expected = composite(&device, &queue, &framebuffer, &reference);
        assert!(actual == expected, "step={step}, objects={objects}");
    }
}

#[test]
#[ignore = "requires a GPU adapter; uses synthetic assets only"]
fn zoomed_out_pan_composites_the_cached_projection_without_repainting() {
    let (device, queue) = gpu_device();
    let scene = pan_scene(200);
    let gpu = TerrainGpu::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8Unorm,
        &scene,
        &mut None,
    )
    .unwrap();
    let size = [768, 384];
    let extent = egui::vec2(768., 384.);
    let framebuffer = gpu.target(&device, size);
    let fresh = gpu.target(&device, size);
    let target = gpu.target(&device, size);
    let render = |draw: &Draw| composite(&device, &queue, &framebuffer, draw);
    let normal = |target: &Arc<Target>, world, options| Draw {
        gpu: gpu.clone(),
        target: target.clone(),
        world,
        options,
        preview: None,
        transparent: false,
        crop: None,
    };
    // Both the fitted viewport and a view that needs a larger projection.
    let pan = |world, options| {
        let draw = gpu.pan_draw(&device, target.clone(), world, options);
        assert!(draw.crop.is_some(), "dense view");
        draw
    };
    for pixel in [16., 14., 15.] {
        let center = scene.bounds.center() + egui::vec2(0.25, 0.25);
        let rect = egui::Rect::from_center_size(center, extent * pixel);
        let options = ViewOptions::default();
        let initial = render(&normal(&target, rect, options));
        let mut renders = None;
        for [x, y] in [[53., -26.], [-87., 19.], [920., 0.], [0., 0.]] {
            let world = rect.translate(egui::vec2(x, y) * pixel);
            let draw = pan(world, options);
            assert_eq!(Arc::ptr_eq(&draw.target, &target), pixel == 16.);
            let actual = render(&draw);
            let expected = render(&normal(&fresh, world, options));
            assert!(actual == expected, "pixel={pixel} offset={x},{y}");
            let n = draw.target.viewport_stats().scene_renders;
            assert_eq!(*renders.get_or_insert(n), n);
        }
        let layers = ViewOptions {
            objects: false,
            ..options
        };
        let draw = pan(rect, layers);
        assert!(render(&draw) == render(&normal(&fresh, rect, layers)));
        assert_eq!(
            draw.target.viewport_stats().scene_renders,
            renders.unwrap() + 1
        );
        // Release with a fractional offset. The original viewport must no
        // longer sample a cropped image and must use the exact camera again.
        // Include a map edge so that even a uniform test tile changes pixels.
        let moved = rect.translate(egui::vec2(128. * pixel + 10.3, 3.));
        let _ = render(&pan(moved, options));
        assert!(render(&normal(&target, rect, options)) == initial);
        let _ = render(&pan(moved, options));
        let released = render(&normal(&target, moved, options));
        assert!(released == render(&normal(&fresh, moved, options)));
        assert!(released != initial, "pixel={pixel}");
        if pixel == 14. {
            // A new drag after a fractional release must keep the allocation
            // while sampling on the new pixel grid, including at map edges.
            let shifted = rect.translate(egui::vec2(5.5, 3.));
            let _ = render(&normal(&target, shifted, options));
            let next = shifted.translate(egui::vec2(82., -16.) * pixel);
            let resumed = pan(next, options);
            assert!(Arc::ptr_eq(&draw.target, &resumed.target));
            assert!(render(&resumed) == render(&normal(&fresh, next, options)));
        }
        assert!(
            gpu.pan_draw(
                &device,
                target.clone(),
                egui::Rect::from_center_size(center, extent),
                options
            )
            .crop
            .is_none()
        );
    }
    let native = egui::Rect::from_center_size(scene.bounds.center(), extent);
    let options = ViewOptions::default();
    let _ = render(&normal(&target, native, options));
    assert!(
        gpu.pan_draw(&device, target, native, options)
            .crop
            .is_none()
    );
}
