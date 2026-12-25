//! Bounded real egui frame readback. Only visible artboard pixels leave the application.
use super::*;
use crate::map_ui_layout::view::PaintedCanvas;
use base64::Engine;
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use std::sync::{Arc, Mutex, atomic::Ordering};
use std::time::{Duration, Instant};

type Readback = Arc<Mutex<Option<Arc<egui::ColorImage>>>>;
pub(super) struct PendingImage {
    reply: std::sync::mpsc::SyncSender<Value>,
    baseline: Value,
    max_dimension: u32,
    started: Instant,
    sample: Option<PaintedCanvas>,
    viewport: egui::Rect,
    readback: Readback,
}

fn unobscured(ctx: &egui::Context, sample: &PaintedCanvas) -> Result<()> {
    let layers = ctx.memory(|m| m.areas().visible_layer_ids());
    for layer in layers {
        if layer == sample.layer || layer.order < egui::Order::Middle {
            continue;
        }
        if let Some(area) = egui::AreaState::load(ctx, layer.id) {
            let mut rect = area.rect();
            if let Some(transform) = ctx.layer_transform_to_global(layer) {
                rect = transform * rect;
            }
            ensure!(
                !rect.intersects(sample.visible),
                "A floating window or popup covers the UI canvas; finish it before screenshot"
            );
        }
    }
    Ok(())
}
impl Surface {
    pub(in crate::app) fn ui_image_availability(
        view: &crate::map_view::MapView,
        show_map: bool,
        ctx: &egui::Context,
    ) -> Value {
        let ready = (|| -> Result<_> {
            ensure!(show_map, "Show the map page before screenshot");
            let sample = view.agent_map_ui_painted(ctx)?;
            unobscured(ctx, &sample)?;
            Ok(sample)
        })();
        match ready {
            Ok(sample) => {
                json!({"ready":true,"content_scope":"visible_canvas","art_unavailable":sample.art_unavailable})
            }
            Err(error) => json!({"ready":false,"reason":format!("{error:#}")}),
        }
    }
    pub(in crate::app) fn start_ui_image(
        &mut self,
        pending: ra2_map_mcp::transport::Pending,
        view: &crate::map_view::MapView,
        show_map: bool,
        ctx: &egui::Context,
    ) {
        let prepared = (|| -> Result<_> {
            ensure!(
                self.ui_image.is_none(),
                "One UI screenshot is already pending; retry later"
            );
            ra2_map_mcp::tools::validate(&pending.call.tool, &pending.call.arguments)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let request: MapUiViewImage = serde_json::from_value(pending.call.arguments.clone())?;
            let baseline = view.agent_map_ui_view_state(ctx)?;
            let context_baseline = map_ui_view_baseline(baseline.clone());
            ensure!(
                self.map_ui_contexts
                    .iter()
                    .any(|c| c.client == pending.call.client
                        && c.id == request.view_context_id
                        && c.state == context_baseline),
                "UI view context expired or belongs to another client; read editor_map_ui_view_state"
            );
            ensure!(
                show_map,
                "Show the map page and UI workspace before screenshot"
            );
            let sample = view.agent_map_ui_painted(ctx)?;
            unobscured(ctx, &sample)?;
            Ok((request, baseline))
        })();
        match prepared {
            Ok((request, baseline)) => {
                self.ui_image = Some(PendingImage {
                    reply: pending.reply,
                    baseline,
                    max_dimension: request.max_dimension,
                    started: Instant::now(),
                    sample: None,
                    viewport: ctx.viewport_rect(),
                    readback: Readback::default(),
                });
                ctx.request_repaint();
            }
            Err(error) => {
                let _ = pending.reply.send(ra2_map_mcp::failure(
                    "ui_image_rejected",
                    format!("{error:#}"),
                ));
            }
        }
    }
    pub(in crate::app) fn expire_ui_image(&mut self, ctx: &egui::Context) {
        if self
            .ui_image
            .as_ref()
            .is_some_and(|p| p.started.elapsed() >= Duration::from_secs(8))
        {
            let p = self.ui_image.take().unwrap();
            let _ = p.reply.send(ra2_map_mcp::failure(
                "ui_image_timeout",
                "Real canvas screenshot timed out; read current state and retry",
            ));
        }
        if self.ui_image.is_some() {
            ctx.request_repaint_after(Duration::from_millis(50));
        }
    }
    pub(in crate::app) fn poll_ui_image(
        &mut self,
        view: &crate::map_view::MapView,
        visible: bool,
        ctx: &egui::Context,
    ) {
        let Some(mut pending) = self.ui_image.take() else {
            return;
        };
        let capture = (|| -> Result<_> {
            ensure!(
                visible,
                "UI workspace hidden or Agent settings opened during screenshot"
            );
            ensure!(
                view.agent_map_ui_view_state(ctx)? == pending.baseline,
                "Document, resource or UI controls changed during screenshot"
            );
            let sample = view.agent_map_ui_painted(ctx)?;
            ensure!(
                sample.frame == ctx.cumulative_frame_nr(),
                "UI canvas was not painted in this frame"
            );
            ensure!(
                ctx.viewport_rect() == pending.viewport,
                "Viewport size changed during screenshot"
            );
            unobscured(ctx, &sample)?;
            if let Some(expected) = &pending.sample {
                ensure!(
                    expected.same_sample(&sample),
                    "Canvas geometry, DPI, selection, Art or draft changed during screenshot"
                );
                let image = pending
                    .readback
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Screenshot callback unavailable"))?
                    .take();
                Ok(image.map(|image| (image, sample)))
            } else {
                let pixels = pending.viewport.size() * sample.pixels_per_point;
                ensure!(
                    pixels.x.is_finite()
                        && pixels.y.is_finite()
                        && pixels.x > 0.
                        && pixels.y > 0.
                        && pixels.x as f64 * pixels.y as f64 * 4. <= 64. * 1024. * 1024.,
                    "Viewport exceeds 64MiB screenshot budget"
                );
                pending.sample = Some(sample);
                let readback = pending.readback.clone();
                let repaint = ctx.clone();
                ctx.request_screenshot(move |image| {
                    if let Ok(mut target) = readback.lock() {
                        *target = Some(image);
                    }
                    repaint.request_repaint();
                });
                Ok(None)
            }
        })();
        match capture {
            Err(error) => {
                let _ = pending.reply.send(ra2_map_mcp::failure(
                    "ui_image_changed",
                    format!("{error:#}"),
                ));
            }
            Ok(None) => {
                self.ui_image = Some(pending);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            Ok(Some((image, sample))) => {
                if self
                    .image_workers
                    .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                        (n < 2).then_some(n + 1)
                    })
                    .is_err()
                {
                    let _ = pending.reply.send(ra2_map_mcp::failure(
                        "image_busy",
                        "Two image encoders are active; retry this read later",
                    ));
                    return;
                }
                struct Lease(Arc<std::sync::atomic::AtomicUsize>);
                impl Drop for Lease {
                    fn drop(&mut self) {
                        self.0.fetch_sub(1, Ordering::AcqRel);
                    }
                }
                let lease = Lease(self.image_workers.clone());
                let reply = pending.reply.clone();
                let spawned = std::thread::Builder::new()
                    .name("agent-ui-canvas-png".into())
                    .spawn(move || {
                        let _lease = lease;
                        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            encode(&image, &sample, pending.viewport, pending.max_dimension)
                        }))
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Canvas encoder panicked")))
                        .unwrap_or_else(|error| {
                            ra2_map_mcp::failure("ui_image_failed", format!("{error:#}"))
                        });
                        let _ = reply.send(result);
                    });
                if let Err(error) = spawned {
                    let _ = pending.reply.send(ra2_map_mcp::failure(
                        "ui_image_failed",
                        format!("Start canvas encoder: {error}"),
                    ));
                }
            }
        }
    }
}

fn crop_bounds(size: [usize; 2], sample: &PaintedCanvas, viewport: egui::Rect) -> Result<[u32; 4]> {
    ensure!(
        sample.pixels_per_point.is_finite() && sample.pixels_per_point > 0.,
        "Invalid screenshot DPI"
    );
    ensure!(
        size[0]
            .checked_mul(size[1])
            .and_then(|n| n.checked_mul(4))
            .is_some_and(|n| n <= 64 * 1024 * 1024),
        "Captured viewport exceeds 64MiB budget"
    );
    let expected = viewport.size() * sample.pixels_per_point;
    ensure!(
        (size[0] as f32 - expected.x).abs() <= 1. && (size[1] as f32 - expected.y).abs() <= 1.,
        "Screenshot dimensions do not match the painted viewport"
    );
    let visible = sample.visible.intersect(viewport);
    ensure!(
        visible.is_finite() && visible.is_positive(),
        "Canvas has no visible pixels"
    );
    let min = (visible.min - viewport.min) * sample.pixels_per_point;
    let max = (visible.max - viewport.min) * sample.pixels_per_point;
    // Round inward: never leak adjacent panels through a fractional clip edge.
    let [x0, y0, x1, y1] = [
        min.x.ceil().max(0.) as u32,
        min.y.ceil().max(0.) as u32,
        (max.x.floor() as u32).min(size[0] as u32),
        (max.y.floor() as u32).min(size[1] as u32),
    ];
    ensure!(
        x1 > x0 && y1 > y0,
        "Canvas is smaller than one captured pixel"
    );
    Ok([x0, y0, x1, y1])
}
fn encode(
    image: &egui::ColorImage,
    sample: &PaintedCanvas,
    viewport: egui::Rect,
    max_dimension: u32,
) -> Result<Value> {
    ensure!(
        (1..=1024).contains(&max_dimension),
        "max_dimension must be 1..1024"
    );
    let [x0, y0, x1, y1] = crop_bounds(image.resolution(), sample, viewport)?;
    ensure!(
        image.pixels().len() == image.resolution()[0] * image.resolution()[1],
        "Malformed screenshot pixels"
    );
    let source_size = [x1 - x0, y1 - y0];
    let mut rgba = image::RgbaImage::new(source_size[0], source_size[1]);
    for y in y0..y1 {
        for x in x0..x1 {
            rgba.put_pixel(
                x - x0,
                y - y0,
                image::Rgba(
                    image.pixels()[y as usize * image.resolution()[0] + x as usize]
                        .to_srgba_unmultiplied(),
                ),
            );
        }
    }
    let largest = source_size[0].max(source_size[1]);
    let output_size = if largest > max_dimension {
        source_size
            .map(|n| (u64::from(n) * u64::from(max_dimension) / u64::from(largest)).max(1) as u32)
    } else {
        source_size
    };
    if source_size != output_size {
        rgba = image::imageops::resize(
            &rgba,
            output_size[0],
            output_size[1],
            image::imageops::FilterType::Nearest,
        );
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png).write_image(
        rgba.as_raw(),
        output_size[0],
        output_size[1],
        ExtendedColorType::Rgba8,
    )?;
    ensure!(
        png.len() <= 4 * 1024 * 1024,
        "PNG exceeds 4MiB; request a smaller dimension"
    );
    Ok(
        json!({"content_scope":"visible_canvas","effect":"read_only","source_size":source_size,"output_size":output_size,"scaled":source_size!=output_size,
        "crop_pixels":[x0,y0,x1,y1],"viewport_pixels":image.resolution(),"pixels_per_point":sample.pixels_per_point,"logical_screen":sample.configuration.screen,
        "art_pending":sample.art_pending,"art_unavailable":sample.art_unavailable,"text_metrics":"estimated; dynamic values are placeholders; same GUI preview without game BitFont/CSF",
        "image":{"mime":"image/png","width":output_size[0],"height":output_size[1],"data":base64::engine::general_purpose::STANDARD.encode(png)}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(ctx: &egui::Context) -> PaintedCanvas {
        PaintedCanvas {
            frame: 1,
            viewport: ctx.viewport_id(),
            layer: egui::LayerId::background(),
            visible: egui::Rect::from_min_max(egui::pos2(1.25, 1.25), egui::pos2(3.75, 2.75)),
            screen: egui::Rect::from_min_size(egui::pos2(1., 1.), egui::vec2(5., 3.)),
            pixels_per_point: 2.,
            configuration: crate::map_ui_layout::view::Configuration::read(ctx),
            draft: Default::default(),
            selected: None,
            selected_components: Vec::new(),
            art_pending: 0,
            art_unavailable: 1,
        }
    }
    #[test]
    fn real_frame_crop_rounds_inward_and_preserves_each_pixel() {
        let ctx = egui::Context::default();
        let sample = sample(&ctx);
        let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(5., 4.));
        let mut image = egui::ColorImage::filled([10, 8], egui::Color32::RED);
        for y in 0..8 {
            for x in 0..10 {
                image.pixels_mut()[y * 10 + x] = egui::Color32::from_rgb(x as u8, y as u8, 37);
            }
        }
        assert_eq!(
            crop_bounds(image.resolution(), &sample, viewport).unwrap(),
            [3, 3, 7, 5]
        );
        let output = encode(&image, &sample, viewport, 1024).unwrap();
        assert_eq!(output["source_size"], json!([4, 2]));
        assert_eq!(output["content_scope"], "visible_canvas");
        assert_eq!(output["art_unavailable"], 1);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(output["image"]["data"].as_str().unwrap())
            .unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        for y in 0..2 {
            for x in 0..4 {
                assert_eq!(
                    decoded.get_pixel(x, y).0,
                    [x as u8 + 3, y as u8 + 3, 37, 255]
                );
            }
        }
        let small = encode(&image, &sample, viewport, 2).unwrap();
        assert_eq!(small["source_size"], json!([4, 2]));
        assert_eq!(small["output_size"], json!([2, 1]));
        assert_eq!(small["scaled"], true);
        assert!(encode(&image, &sample, viewport, 0).is_err());
        assert!(crop_bounds([11, 8], &sample, viewport).is_ok());
        assert!(crop_bounds([12, 8], &sample, viewport).is_err());
        let mut tiny = sample.clone();
        tiny.visible = egui::Rect::from_min_max(egui::pos2(1.1, 1.1), egui::pos2(1.2, 1.2));
        assert!(crop_bounds(image.resolution(), &tiny, viewport).is_err());
        assert!(crop_bounds([100_000, 100_000], &sample, viewport).is_err());
        let mut invalid = sample.clone();
        invalid.pixels_per_point = f32::NAN;
        assert!(crop_bounds(image.resolution(), &invalid, viewport).is_err());
        let mut next = sample.clone();
        next.frame += 1;
        assert!(sample.same_sample(&next));
        next.pixels_per_point = 1.;
        assert!(!sample.same_sample(&next));
        next = sample.clone();
        next.art_unavailable = 0;
        assert!(!sample.same_sample(&next));
        next = sample.clone();
        next.visible.max.x -= 0.1;
        assert!(!sample.same_sample(&next));
    }
    #[test]
    fn screenshot_deadline_replies_once_and_late_callback_cannot_replace_new_capture() {
        let ctx = egui::Context::default();
        let mut surface = Surface::default();
        let (reply, rx) = std::sync::mpsc::sync_channel(1);
        let old = Readback::default();
        surface.ui_image = Some(PendingImage {
            reply,
            baseline: json!({}),
            max_dimension: 32,
            started: Instant::now() - Duration::from_secs(9),
            sample: None,
            viewport: egui::Rect::NOTHING,
            readback: old.clone(),
        });
        surface.expire_ui_image(&ctx);
        assert_eq!(rx.recv().unwrap()["error"]["code"], "ui_image_timeout");
        assert!(surface.ui_image.is_none());
        surface.expire_ui_image(&ctx);
        let (reply, new_rx) = std::sync::mpsc::sync_channel(1);
        let fresh = Readback::default();
        surface.ui_image = Some(PendingImage {
            reply,
            baseline: json!({}),
            max_dimension: 32,
            started: Instant::now(),
            sample: None,
            viewport: egui::Rect::NOTHING,
            readback: fresh.clone(),
        });
        *old.lock().unwrap() = Some(Arc::new(egui::ColorImage::filled(
            [2, 2],
            egui::Color32::RED,
        )));
        surface.expire_ui_image(&ctx);
        assert!(surface.ui_image.is_some());
        assert!(fresh.lock().unwrap().is_none());
        assert!(new_rx.try_recv().is_err());
    }
    #[test]
    fn actual_canvas_capture_accepts_pre_measurement_context_and_guards_frame_changes() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        view.editor.refresh = false;
        let fixture = ra2_map_assets::test_support::Fixture::new();
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(
            37,
            19,
            &[55, 130, 205].repeat(37 * 19),
        )
        .unwrap();
        std::fs::write(fixture.0.join("logo.pcx"), pcx).unwrap();
        let install = fixture.install();
        let mut scene = crate::test_support::terrain_scene();
        scene.mission_resources = install.mission_resources();
        view.scene = Some(scene);
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("VeraUI", "Parts", Some(b"Actual".to_vec()))
            .unwrap();
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("VeraUI.Actual", "Type", Some(b"Image".to_vec()))
            .unwrap();
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("VeraUI.Actual", "Art", Some(b"logo.pcx".to_vec()))
            .unwrap();
        view.agent_map_ui_view_edit(&MapUiViewOperation::Show, &ctx)
            .unwrap();
        view.agent_map_ui_view_edit(
            &MapUiViewOperation::Select {
                name: Some("Actual".into()),
            },
            &ctx,
        )
        .unwrap();
        crate::map_ui_layout::view::Configuration::read(&ctx)
            .publish(&ctx)
            .unwrap();
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut surface = Surface::default();
        let mut show_map = true;
        fn draw(
            ctx: &egui::Context,
            view: &crate::map_view::MapView,
            surface: &mut Surface,
        ) -> egui::FullOutput {
            let mut draft = crate::map_ui_layout::Draft::read(view.editor.document().unwrap());
            crate::test_support::run_ui(
                ctx,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(900., 700.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        crate::map_ui_layout::show_preview(
                            ui,
                            &mut draft,
                            view.scene
                                .as_ref()
                                .map(|scene| scene.mission_resources.as_ref()),
                        );
                    });
                    surface.poll_ui_image(view, true, ctx);
                },
            )
        }
        fn request(
            surface: &mut Surface,
            view: &crate::map_view::MapView,
            ctx: &egui::Context,
            client: &str,
            id: &str,
        ) -> std::sync::mpsc::Receiver<Value> {
            let (reply, rx) = std::sync::mpsc::sync_channel(1);
            surface.start_ui_image(
                ra2_map_mcp::transport::Pending {
                    call: Call {
                        client: client.into(),
                        tool: "editor_map_ui_view_image".into(),
                        arguments: json!({"view_context_id":id,"max_dimension":128}),
                    },
                    reply,
                },
                view,
                true,
                ctx,
            );
            rx
        }
        fn callback(out: egui::FullOutput) -> egui::ScreenshotCallback {
            out.viewport_output
                .into_values()
                .flat_map(|v| v.commands)
                .find_map(|cmd| {
                    if let egui::ViewportCommand::Screenshot(cb) = cmd {
                        Some(cb)
                    } else {
                        None
                    }
                })
                .unwrap()
        }
        let read = Call {
            client: "client".into(),
            tool: "editor_map_ui_view_state".into(),
            arguments: json!({}),
        };
        let pending = surface
            .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert_eq!(
            pending["state"]["selected_geometry"]["art_status"],
            "pending"
        );
        let id = pending["view_context_id"].as_str().unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            draw(&ctx, &view, &mut surface);
            let state = view.agent_map_ui_view_state(&ctx).unwrap();
            if state["selected_geometry"]["art_status"] == "ready"
                && view.agent_map_ui_painted(&ctx).is_ok()
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "art did not become paintable: {state}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            request(&mut surface, &view, &ctx, "other", id)
                .recv()
                .unwrap()["error"]["code"],
            "ui_image_rejected"
        );
        // The context was captured before the real art worker resolved its
        // intrinsic dimensions. Starting the screenshot must accept that lease.
        let first = request(&mut surface, &view, &ctx, "client", id);
        assert!(first.try_recv().is_err());
        assert!(surface.ui_image.is_some());
        assert_eq!(
            request(&mut surface, &view, &ctx, "client", id)
                .recv()
                .unwrap()["error"]["code"],
            "ui_image_rejected"
        );
        let old = callback(draw(&ctx, &view, &mut surface));
        let mut changed = crate::map_ui_layout::view::Configuration::read(&ctx);
        changed.zoom = 2.;
        changed.publish(&ctx).unwrap();
        draw(&ctx, &view, &mut surface);
        assert_eq!(first.recv().unwrap()["error"]["code"], "ui_image_changed");
        assert!(surface.ui_image.is_none());
        let fresh_context = surface
            .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
            .unwrap();
        let fresh_id = fresh_context["view_context_id"].as_str().unwrap();
        let fresh = request(&mut surface, &view, &ctx, "client", fresh_id);
        old.complete(Arc::new(egui::ColorImage::filled(
            [900, 700],
            egui::Color32::RED,
        )));
        assert!(fresh.try_recv().is_err());
        let current = callback(draw(&ctx, &view, &mut surface));
        current.complete(Arc::new(egui::ColorImage::filled(
            [900, 700],
            egui::Color32::GREEN,
        )));
        draw(&ctx, &view, &mut surface);
        let image = fresh.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(image.get("error").is_none(), "{image}");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(image["image"]["data"].as_str().unwrap())
            .unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert!(decoded.pixels().all(|p| p.0 == [0, 255, 0, 255]));
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}
