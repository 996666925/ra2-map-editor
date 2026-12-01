use super::*;

#[test]
fn continuous_map_drag_reuses_large_layer_art_without_composition_or_scene_loading() {
    let (mut view, ctx, _fixture, root) = setup(None);
    let large = doc(160, 160, 4, "TEMPERATE");
    view.workbench
        .management
        .import_document("large.yrm".into(), &large)
        .unwrap();
    settle(&mut view, &ctx, None);
    let layers = view.workbench.management.layers.clone();
    let scene = view.scene.as_ref().unwrap().visual.clone();
    let generation = view.generation;
    let jobs = view.workbench.management.composition_jobs;
    let start = point(&view, [40, 40]);
    let _ = frame(
        &mut view,
        &ctx,
        vec![egui::Event::PointerMoved(start), button(start, true)],
        None,
    );
    assert!(view.workbench.management.dragging());
    let mut frames = Vec::new();
    for n in 0..120 {
        let pointer = start + egui::vec2((n % 24) as f32 * 15., (n % 12) as f32 * 7.5);
        let started = Instant::now();
        let _ = frame(
            &mut view,
            &ctx,
            vec![egui::Event::PointerMoved(pointer)],
            None,
        );
        frames.push(started.elapsed().as_secs_f64() * 1000.);
        let m = &view.workbench.management;
        assert_eq!(
            m.composition_jobs, jobs,
            "moving must not schedule whole-map compression"
        );
        assert_eq!(
            view.generation, generation,
            "moving must not reload the map scene"
        );
        assert!(Arc::ptr_eq(&view.scene.as_ref().unwrap().visual, &scene));
        assert!(
            m.layers.iter().zip(&layers).all(|(a, b)| Arc::ptr_eq(a, b)),
            "decoded art stays resident"
        );
    }
    frames.sort_by(f64::total_cmp);
    let report = serde_json::json!({
        "map_size": [160,160], "layers":layers.len(), "frames":frames.len(),
        "ui_p50_ms":frames[60], "ui_p95_ms":frames[114], "ui_max_ms":frames[119],
        "composition_jobs_during_drag":view.workbench.management.composition_jobs-jobs,
        "scene_loads_during_drag":view.generation-generation,
        "decoded_art_reused":true,
    });
    let output =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/map-drag-performance.json");
    std::fs::write(output, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    assert!(
        frames[114] < 50.,
        "160x160 whole-map UI p95 exceeded 50 ms: {report}"
    );
    view.workbench.management.cancel_drag();
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires a GPU adapter; synthetic assets only; captures the real main canvas"]
fn main_canvas_gpu_preview_uses_full_terrain_and_objects_during_map_drag() {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let config = egui_wgpu::WgpuConfiguration::default();
    let mut future = std::pin::pin!(egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        Default::default()
    ));
    let mut state = loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => break result.unwrap(),
            std::task::Poll::Pending => std::thread::park(),
        }
    };
    state.target_format = wgpu::TextureFormat::Rgba8Unorm;
    *state.renderer.write() =
        egui_wgpu::Renderer::new(&state.device, state.target_format, Default::default());
    let (mut view, ctx, _fixture, root) = setup(Some(&state));
    view.zoom = 1.;
    let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/whole-map-main-canvas");
    std::fs::create_dir_all(&output).unwrap();
    settle(&mut view, &ctx, Some(&state));
    let capture = |view: &mut MapView, name: &str| {
        // Returning to the normal toolbar can change the canvas height. Resolve
        // its layout before aligning readback to integer world pixel origins.
        let _ = frame(view, &ctx, vec![], Some(&state));
        // At 1:1, compare whole pixels with integer world origins, as the
        // renderer's native readback checks do. Half-texel ties can choose
        // opposite edges in CPU and GPU floating-point interpolation.
        let half = view.workbench.canvas_rect.unwrap().size() * 0.5;
        view.center = (view.center - half).round() + half;
        let output_frame = frame(view, &ctx, vec![], Some(&state));
        // Compare the production canvas callbacks directly. Layer labels,
        // outlines and drag hints are UI overlays absent from the CPU raster.
        let callbacks = output_frame
            .shapes
            .into_iter()
            .filter(|shape| matches!(&shape.shape, egui::Shape::Callback(_)))
            .collect();
        let jobs = ctx.tessellate(callbacks, output_frame.pixels_per_point);
        assert!(!jobs.is_empty(), "exercise the production canvas callbacks");
        let mut encoder = state.device.create_command_encoder(&Default::default());
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [1280, 800],
            pixels_per_point: output_frame.pixels_per_point,
        };
        let commands = state.renderer.write().update_buffers(
            &state.device,
            &state.queue,
            &mut encoder,
            &jobs,
            &screen,
        );
        let first = &view.workbench.management.layers[0];
        let framebuffer = first
            .gpu
            .as_ref()
            .unwrap()
            .target(&state.device, [1280, 800]);
        {
            let color = framebuffer.color.create_view(&Default::default());
            let mut pass = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("whole-map viewport capture"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &color,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 17. / 255.,
                                g: 21. / 255.,
                                b: 26. / 255.,
                                a: 1.,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            state.renderer.read().render(&mut pass, &jobs, &screen);
        }
        state
            .queue
            .submit(commands.into_iter().chain([encoder.finish()]));
        let viewport = view.workbench.canvas_rect.unwrap();
        let size = [
            viewport.width().round() as u32,
            viewport.height().round() as u32,
        ];
        let actual = framebuffer
            .read_region(
                &state.device,
                &state.queue,
                [viewport.min.x.round() as u32, viewport.min.y.round() as u32],
                size,
            )
            .unwrap();
        let camera = crate::camera::MapCamera {
            center: view.center - view.workbench.management.presentation_shift(),
            zoom: view.zoom,
        };
        let mut expected = [17, 21, 26, 255].repeat((size[0] * size[1]) as usize);
        for piece in &view.workbench.management.workspace.as_ref().unwrap().pieces {
            let Some(layer) = view
                .workbench
                .management
                .layers
                .iter()
                .find(|l| Arc::ptr_eq(&l.source, &piece.clip))
            else {
                // Pending imports have no art yet; the resident layers must
                // continue rendering at their current positions underneath.
                continue;
            };
            let key = Arc::as_ptr(&piece.clip) as usize;
            let target = &view.workbench.management.layer_targets[&key];
            let world = camera
                .world_rect(viewport)
                .translate(-translation(piece.offset));
            let cpu = layer
                .scene
                .visual
                .raster(world, size, view.editor.view_options())
                .unwrap();
            let gpu = target
                .read_region(&state.device, &state.queue, [0, 0], size)
                .unwrap();
            let mut covered = 0;
            for ((dst, cpu), gpu) in expected
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(cpu.as_chunks::<4>().0)
                .zip(gpu.as_chunks::<4>().0)
            {
                if *cpu == [11, 15, 20, 255] {
                    assert_eq!(
                        gpu[3], 0,
                        "pixels outside a map must reveal the layer beneath"
                    );
                } else {
                    covered += 1;
                    assert!(
                        gpu.iter().zip(cpu).all(|(a, b)| a.abs_diff(*b) <= 2),
                        "{name}: layer pixels must match native full-scene raster: cpu={cpu:?}, gpu={gpu:?}, world={world:?}"
                    );
                    dst.copy_from_slice(cpu);
                }
            }
            assert!(
                covered > 1000,
                "exercise terrain geometry at full resolution"
            );
        }
        let differing = actual
            .as_chunks::<4>()
            .0
            .iter()
            .zip(expected.as_chunks::<4>().0)
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(a, b)| a.abs_diff(*b) > 2))
            .count();
        if differing != 0 {
            for (suffix, pixels) in [("actual", &actual), ("expected", &expected)] {
                image::save_buffer(
                    output.join(format!("{name}-{suffix}.png")),
                    pixels,
                    size[0],
                    size[1],
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
        assert_eq!(
            differing, 0,
            "{name}: alpha composition must preserve the underlay"
        );
        image::save_buffer(
            output.join(format!("{name}.png")),
            &actual,
            size[0],
            size[1],
            image::ColorType::Rgba8,
        )
        .unwrap();
    };
    capture(&mut view, "imported");
    let start = point(&view, [40, 40]);
    let _ = frame(
        &mut view,
        &ctx,
        vec![egui::Event::PointerMoved(start), button(start, true)],
        Some(&state),
    );
    let end = start + egui::vec2(630., 315.) * view.zoom;
    let _ = frame(
        &mut view,
        &ctx,
        vec![egui::Event::PointerMoved(end)],
        Some(&state),
    );
    settle(&mut view, &ctx, Some(&state));
    assert!(view.workbench.management.drag.is_some());
    capture(&mut view, "dragging-reveals-original");
    let _ = frame(&mut view, &ctx, vec![button(end, false)], Some(&state));

    // Hold a subsequent import pending deterministically. The old all-or-none
    // rendering path returned to the original composite during this interval,
    // hiding the moved map until the new map's art finished loading.
    let cache = view.workbench.management.layer_cache.take().unwrap();
    let (requests, pending_requests) = mpsc::channel();
    let (results, pending_results) = mpsc::channel();
    view.workbench.management.layer_cache = Some(LayerCache {
        requests,
        results: pending_results,
    });
    let previous_layers = view.workbench.management.layers.clone();
    let previous_targets = view.workbench.management.layer_targets.clone();
    let offsets: Vec<_> = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .pieces
        .iter()
        .map(|p| p.offset)
        .collect();
    let center = view.center;
    let zoom = view.zoom;
    view.workbench
        .management
        .import_document("next.yrm".into(), &doc(20, 20, 0, "SNOW"))
        .unwrap();
    for _ in 0..3 {
        capture(&mut view, "pending-import-keeps-moved-map");
        let m = &view.workbench.management;
        assert!(m.layer_pending);
        assert_eq!(m.layers.len(), 2);
        assert!(
            m.layers
                .iter()
                .zip(&previous_layers)
                .all(|(a, b)| Arc::ptr_eq(a, b))
        );
        assert!(
            previous_targets
                .iter()
                .all(|(key, target)| Arc::ptr_eq(target, &m.layer_targets[key]))
        );
        assert_eq!(
            m.workspace
                .as_ref()
                .unwrap()
                .pieces
                .iter()
                .take(2)
                .map(|p| p.offset)
                .collect::<Vec<_>>(),
            offsets
        );
        assert_eq!(view.center, center);
        assert_eq!(view.zoom, zoom);
    }
    assert_eq!(pending_requests.try_recv().unwrap().pieces.len(), 3);
    // A failed import must also keep the resident maps visible.
    results
        .send(Err(anyhow::anyhow!("test import failure")))
        .unwrap();
    capture(&mut view, "failed-import-keeps-moved-map");
    assert!(!view.workbench.management.layer_pending);
    assert!(
        view.workbench
            .management
            .message
            .contains("test import failure")
    );

    view.workbench.management.layer_cache = Some(cache);
    view.workbench.management.layer_keys.clear();
    settle(&mut view, &ctx, Some(&state));
    capture(&mut view, "import-ready-keeps-moved-map");
    let m = &view.workbench.management;
    assert_eq!(m.layers.len(), 3);
    assert!(
        m.layers
            .iter()
            .zip(&previous_layers)
            .all(|(a, b)| Arc::ptr_eq(a, b))
    );
    assert!(
        previous_targets
            .iter()
            .all(|(key, target)| Arc::ptr_eq(target, &m.layer_targets[key]))
    );
    assert_eq!(view.center, center);
    assert_eq!(view.zoom, zoom);
    // Recovering a dead layer worker rebuilds art for the same clipboards.
    // Keep the resident image during failure, then replace its GPU bindings.
    let retry_layers = view.workbench.management.layers.clone();
    let retry_targets = view.workbench.management.layer_targets.clone();
    let (requests, _pending_requests) = mpsc::channel();
    let (results, pending_results) = mpsc::channel();
    drop(results);
    view.workbench.management.layer_cache = Some(LayerCache {
        requests,
        results: pending_results,
    });
    view.workbench.management.layer_pending = true;
    view.poll_map_management(&ctx);
    assert!(view.workbench.management.layer_failed);
    assert!(!view.workbench.management.layer_pending);
    capture(&mut view, "layer-worker-disconnect-keeps-resident-art");
    view.workbench.management.open = false;
    view.open_map_management(&ctx, false);
    settle(&mut view, &ctx, Some(&state));
    capture(&mut view, "layer-worker-retry-rebinds-art");
    let management = &view.workbench.management;
    for old in &retry_layers {
        let new = management
            .layers
            .iter()
            .find(|layer| Arc::ptr_eq(&layer.source, &old.source))
            .unwrap();
        assert!(!Arc::ptr_eq(
            old.gpu.as_ref().unwrap(),
            new.gpu.as_ref().unwrap()
        ));
    }
    for (key, old) in retry_targets {
        assert!(!Arc::ptr_eq(&old, &management.layer_targets[&key]));
    }

    // Delay scene publication deterministically: the final composite must never
    // flash back to the old map while its scene/GPU resources are in flight.
    for piece in &mut view.workbench.management.workspace.as_mut().unwrap().pieces {
        piece.offset[0] -= 12;
        piece.offset[1] -= 7;
    }
    view.center -= translation([12, 7]);
    view.workbench.management.changed();
    capture(&mut view, "before-finish");
    let composition = view
        .workbench
        .management
        .workspace
        .as_ref()
        .unwrap()
        .compose(&Default::default())
        .unwrap();
    let shift = composition.shift;
    assert_ne!(
        shift,
        [0, 0],
        "exercise normalized layer camera coordinates"
    );
    let doc = view.editor.doc.as_ref().unwrap();
    let replacement =
        PreparedReplacement::prepare(doc.snapshot(), doc.edit_revision(), composition.bytes)
            .unwrap();
    view.workbench.management.ready = Some(Prepared {
        revision: view.workbench.management.revision,
        shift,
        replacement,
    });
    let (held_sender, held_results) = mpsc::channel();
    let actual_results = std::mem::replace(&mut view.loader.results, held_results);
    view.workbench.management.apply_requested = true;
    view.poll_map_management(&ctx);
    capture(&mut view, "finish-awaiting-new-scene");
    let camera = view.center;
    for _ in 0..3 {
        capture(&mut view, "finish-awaiting-new-scene");
        assert!(!view.workbench.management.open);
        assert!(view.workbench.management.presenting_layers());
        assert!(view.workbench.management.preserve_view);
        assert!(view.editor.structural_refresh_pending());
        assert!(view.loading);
        assert_eq!(view.center, camera);
    }
    view.loader.results = actual_results;
    drop(held_sender);
    settle(&mut view, &ctx, Some(&state));
    assert!(!view.workbench.management.presenting_layers());
    assert!(!view.editor.structural_refresh_pending());
    assert_eq!(view.workbench.management.published_shift, [0, 0]);
    assert_eq!(view.center, camera);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn layer_worker_disconnect_releases_pending_and_reentry_retries_without_losing_layout() {
    let (mut view, ctx, _fixture, root) = setup(None);
    settle(&mut view, &ctx, None);
    let before = view
        .editor
        .doc
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    let layers = view.workbench.management.layers.clone();
    let (requests, pending_requests) = mpsc::channel();
    let (results, pending_results) = mpsc::channel();
    let management = &mut view.workbench.management;
    management.layer_cache = Some(LayerCache {
        requests,
        results: pending_results,
    });
    management.workspace.as_mut().unwrap().pieces[1].offset = [12, 6];
    management.changed();
    management
        .import_document("next.yrm".into(), &doc(20, 20, 0, "SNOW"))
        .unwrap();
    management.poll_layers(&ctx, &view.directory).unwrap();
    assert!(management.layer_pending);
    assert_eq!(
        pending_requests
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .pieces
            .len(),
        3
    );
    let offsets: Vec<_> = management
        .workspace
        .as_ref()
        .unwrap()
        .pieces
        .iter()
        .map(|p| p.offset)
        .collect();
    drop(results);
    drop(pending_requests);

    view.poll_map_management(&ctx);
    let management = &mut view.workbench.management;
    assert!(!management.layer_pending);
    assert!(management.layer_failed);
    assert!(!management.message.is_empty());
    assert_eq!(management.layers.len(), layers.len());
    assert!(
        management
            .layers
            .iter()
            .zip(&layers)
            .all(|(a, b)| Arc::ptr_eq(a, b))
    );
    assert_eq!(
        management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| p.offset)
            .collect::<Vec<_>>(),
        offsets
    );
    management.message = "later message".into();
    view.poll_map_management(&ctx);
    assert_eq!(view.workbench.management.message, "later message");
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );

    let management = &mut view.workbench.management;
    management.open = false;
    management
        .prepare(view.editor.doc.as_ref().unwrap(), view.name.clone())
        .unwrap();
    assert!(!management.layer_failed);
    settle(&mut view, &ctx, None);
    let management = &view.workbench.management;
    assert_eq!(management.layers.len(), 3);
    assert_eq!(
        management
            .workspace
            .as_ref()
            .unwrap()
            .pieces
            .iter()
            .map(|p| p.offset)
            .collect::<Vec<_>>(),
        offsets
    );
    assert_eq!(
        view.editor
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn layer_worker_request_failure_does_not_retry_or_overwrite_later_messages() {
    let (mut view, ctx, _fixture, root) = setup(None);
    settle(&mut view, &ctx, None);
    let (requests, pending_requests) = mpsc::channel();
    drop(pending_requests);
    let (_results, pending_results) = mpsc::channel();
    let management = &mut view.workbench.management;
    management.layer_cache = Some(LayerCache {
        requests,
        results: pending_results,
    });
    management
        .import_document("next.yrm".into(), &doc(20, 20, 0, "SNOW"))
        .unwrap();

    view.poll_map_management(&ctx);
    let management = &mut view.workbench.management;
    assert!(management.layer_failed);
    assert!(!management.layer_pending);
    assert!(!management.message.is_empty());
    assert_eq!(management.layers.len(), 2);
    management.message = "later message".into();
    view.poll_map_management(&ctx);
    assert_eq!(view.workbench.management.message, "later message");
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
