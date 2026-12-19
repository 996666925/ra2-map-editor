//! Browser acceptance tests for frozen native context, not scene/worker unit tests.
//! Ordinary tests use labeled synthetic RGBA responses with real decoded map/GLB
//! fixtures. Only explicitly ignored tests invoke the production GPU capture.
use super::*;
use crate::asset_preview::aircraft_placement::tests::{browser, fixture};
use egui_kittest::{Harness, kittest::Queryable};
use ra2_map_ui::i18n::{self, Language};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(40);

// A response-owned marker makes stale-error consumption observable without
// sleeping or accessing the worker's private queue.
#[derive(Debug)]
struct ResponseLease(Arc<()>);
impl std::fmt::Display for ResponseLease {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "obsolete response lease ({} holder)",
            Arc::strong_count(&self.0)
        )
    }
}
impl std::error::Error for ResponseLease {}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "native context acceptance test timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn synthetic_render(label: u8) -> Rendered {
    Rendered {
        image: ra2_map_scene::visual::ObjectPreviewImage {
            size: [4, 2],
            rgba: [label, 41, 73, 255].repeat(8),
        },
        bounds: egui::Rect::from_min_size(egui::pos2(590., 580.), egui::vec2(4., 2.)),
        draw_count: 7,
    }
}

fn seed_image(b: &mut Browser, ctx: &egui::Context, label: u8) {
    b.native_context.enabled = true;
    b.native_context.key = Some(b.native_context_key().expect("bound fixture"));
    b.native_context.image = Some(context_image(ctx, synthetic_render(label)).unwrap());
}

/// Submit controlled work through the real Service; acceptance still runs in
/// Browser::poll_native_context. Not a substitute for production GPU tests.
fn enqueue(b: &mut Browser, ctx: &egui::Context, work: super::context_worker::Render) -> u64 {
    b.native_context.invalidate();
    if b.native_context.service.is_none() {
        b.native_context.service = Some(Service::new(ctx.clone()).unwrap());
    }
    let id = b
        .native_context
        .service
        .as_ref()
        .unwrap()
        .request(work)
        .unwrap();
    b.native_context.enabled = true;
    b.native_context.key = Some(b.native_context_key().expect("bound fixture"));
    b.native_context.request = Some(id);
    id
}

fn finish(b: &mut Browser, ctx: &egui::Context) {
    wait_until(|| {
        b.poll_native_context(ctx);
        b.native_context.request.is_none()
    });
}

fn frame(b: &mut Browser, ctx: &egui::Context) {
    ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(640., 480.),
            )),
            ..Default::default()
        },
        |ui| {
            b.native_context_modes(ui);
            if b.native_context.enabled {
                b.native_context_ui(ui);
            }
        },
    )
    .drop_without_applying_deltas();
}

#[test]
fn browser_accepts_current_response_and_preserves_world_bounds() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let ctx = egui::Context::default();
    enqueue(&mut b, &ctx, Box::new(|_| Ok(synthetic_render(19))));
    finish(&mut b, &ctx);
    assert!(b.native_context.error.is_none());
    let image = b.native_context.image.as_ref().unwrap();
    assert_eq!(image.image.rgba, [19, 41, 73, 255].repeat(8));
    assert_eq!([image.image.info.width, image.image.info.height], [4, 2]);
    assert_eq!(image.bounds, synthetic_render(19).bounds);
    assert_eq!(image.draws, 7);
    assert_eq!(image.texture.resolution(), [4, 2]);
}

#[test]
fn browser_without_gpu_clears_old_pixels_reports_error_and_can_retry() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let ctx = egui::Context::default();
    seed_image(&mut b, &ctx, 11);
    let old = Arc::downgrade(&b.native_context.image.as_ref().unwrap().image);
    b.start_native_context(&ctx);
    assert!(b.native_context.request.is_none());
    assert!(b.native_context.image.is_none());
    assert!(old.upgrade().is_none());
    assert!(
        b.native_context
            .error
            .as_ref()
            .is_some_and(|error| error.contains("GPU"))
    );
    assert!(
        b.native_context_key().is_some(),
        "missing GPU must not revoke placement"
    );
    // Retry is Browser acceptance with an injected CPU result, not GPU success.
    enqueue(&mut b, &ctx, Box::new(|_| Ok(synthetic_render(22))));
    finish(&mut b, &ctx);
    assert!(b.native_context.error.is_none());
    assert_eq!(b.native_context.image.as_ref().unwrap().image.rgba[0], 22);
}

#[test]
fn browser_cancel_hides_old_image_and_retry_accepts_only_new_result() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let ctx = egui::Context::default();
    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (cancelled_tx, cancelled_rx) = mpsc::channel();
    enqueue(
        &mut b,
        &ctx,
        Box::new(move |cancelled| {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            cancelled_tx.send(cancelled()).unwrap();
            Ok(synthetic_render(1))
        }),
    );
    started_rx.recv_timeout(TIMEOUT).unwrap();
    b.native_context.invalidate();
    assert!(b.native_context.image.is_none());
    assert!(b.native_context.request.is_none());
    enqueue(&mut b, &ctx, Box::new(|_| Ok(synthetic_render(2))));
    release_tx.send(()).unwrap();
    assert!(cancelled_rx.recv_timeout(TIMEOUT).unwrap());
    finish(&mut b, &ctx);
    assert_eq!(b.native_context.image.as_ref().unwrap().image.rgba[0], 2);
}

#[test]
fn browser_rejects_response_with_mismatched_request_even_when_key_matches() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let ctx = egui::Context::default();
    let lease = Arc::new(());
    let released = Arc::downgrade(&lease);
    let id = enqueue(
        &mut b,
        &ctx,
        Box::new(move |_| Err(anyhow::Error::new(ResponseLease(lease)))),
    );
    b.native_context.request = Some(id + 1);
    // The running service still publishes id; only Browser can reject it here.
    wait_until(|| {
        b.poll_native_context(&ctx);
        released.upgrade().is_none()
    });
    assert!(b.native_context.image.is_none());
    assert!(
        b.native_context.error.is_none(),
        "stale error must not reach Browser"
    );
    assert_eq!(b.native_context.request, Some(id + 1));
    b.native_context.invalidate();
}

#[test]
fn frame_change_clears_frozen_image_and_refuses_pending_old_key() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let ctx = egui::Context::default();
    seed_image(&mut b, &ctx, 12);
    let image = Arc::downgrade(&b.native_context.image.as_ref().unwrap().image);
    let old_key = b.native_context.key.clone();
    let frames = &mut b.view3d.as_mut().unwrap().game.as_mut().unwrap().frames;
    assert!(!frames.is_empty());
    frames[0] = Some(frames[0].unwrap_or(0).wrapping_add(1));
    assert_ne!(b.native_context_key(), old_key);
    frame(&mut b, &ctx);
    assert!(b.native_context.image.is_none());
    assert!(b.native_context.key.is_none());
    assert!(image.upgrade().is_none());

    let (started_tx, started_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    enqueue(
        &mut b,
        &ctx,
        Box::new(move |_| {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            Ok(synthetic_render(99))
        }),
    );
    started_rx.recv_timeout(TIMEOUT).unwrap();
    b.view3d.as_mut().unwrap().game.as_mut().unwrap().frames[0] = None;
    // Direct polling must invalidate immediately, even before drawing UI and
    // before the obsolete worker returns. No permanent request may remain.
    b.poll_native_context(&ctx);
    assert!(b.native_context.request.is_none());
    assert!(b.native_context.key.is_none());
    assert!(b.native_context.image.is_none());
    release_tx.send(()).unwrap();
    enqueue(&mut b, &ctx, Box::new(|_| Ok(synthetic_render(100))));
    finish(&mut b, &ctx);
    assert_eq!(b.native_context.image.as_ref().unwrap().image.rgba[0], 100);
}

#[test]
fn map_republication_revokes_binding_and_clears_frozen_image_and_pending_work() {
    let (_fixture, scene, source, owner) = fixture();
    let mut b = browser(scene.clone(), source.clone(), owner);
    let ctx = egui::Context::default();
    seed_image(&mut b, &ctx, 9);
    let old = Arc::downgrade(&b.native_context.image.as_ref().unwrap().image);
    let mut replacement = scene.as_ref().clone();
    replacement.visual = Arc::new(scene.visual.as_ref().clone());
    b.set_applied_scene(Some((
        source,
        &replacement,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    assert!(!b.native_context.enabled);
    assert!(b.native_context.image.is_none());
    assert!(old.upgrade().is_none());
    assert!(b.native_context.request.is_none());
    assert!(b.aircraft_view.as_ref().unwrap().placement.is_none());
    assert!(b.native_context_key().is_none());
    b.poll_native_context(&ctx);
    assert!(b.native_context.image.is_none());
}

#[test]
fn english_chinese_compact_canvas_and_dpi_keep_native_pixels_and_free_camera() {
    let (_fixture, scene, source, owner) = fixture();
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let b = browser(scene.clone(), source.clone(), owner);
        let orbit = b.view3d.as_ref().unwrap().camera.clone();
        let mut h = Harness::builder()
            .with_size([420., 360.])
            .with_accessibility_check(false)
            .with_max_steps(32)
            .with_context_setup(|ctx| {
                theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_ui_state(
                |ui, b: &mut Browser| {
                    b.native_context_modes(ui);
                    b.native_context_ui(ui);
                },
                b,
            );
        let ctx = h.ctx.clone();
        seed_image(h.state_mut(), &ctx, 31);
        h.state_mut().native_context.error =
            Some("Long diagnostic / 非常长的诊断信息 / ".repeat(60));
        h.run();
        let source = h
            .state()
            .native_context
            .image
            .as_ref()
            .unwrap()
            .image
            .clone();
        for ppp in [1., 2.] {
            h.set_pixels_per_point(ppp);
            h.set_size(egui::vec2(420., 360.));
            h.run();
            let rect = h.state().canvas_rect.expect("native canvas allocated");
            assert!(rect.is_finite());
            let content = h.ctx.content_rect();
            assert!(
                rect.width() >= content.width() * 0.7 && rect.height() >= content.height() * 0.3,
                "{language:?}: canvas {rect:?}, content {content:?}"
            );
            assert!(rect.min.x >= 0. && rect.min.y >= 0.);
            assert!(content.contains_rect(rect), "{rect:?} outside {content:?}");
            h.state_mut().camera.one_to_one(ppp);
            h.run();
            assert!((h.state().camera.zoom() * ppp - 1.).abs() < 1e-5);
            assert!(Arc::ptr_eq(
                &source,
                &h.state().native_context.image.as_ref().unwrap().image
            ));
            assert_eq!(h.state().view3d.as_ref().unwrap().camera, orbit);
        }
        h.state_mut().camera.pan(egui::vec2(12., -7.));
        h.run();
        assert_eq!(h.state().view3d.as_ref().unwrap().camera, orbit);
        assert_eq!(source.rgba, [31, 41, 73, 255].repeat(8));
    }
}

fn export_frozen_then_invalidate(b: &mut Browser, ctx: &egui::Context, path: &std::path::Path) {
    let source = b.native_context.image.as_ref().unwrap().image.clone();
    let size = [source.info.width, source.info.height];
    let expected = source.rgba.clone();
    b.exporter
        .start(ctx, source, size, [0, 0], path.to_owned())
        .unwrap();
    b.native_context.invalidate();
    // A replacement image must not mutate the PNG's captured source.
    seed_image(b, ctx, 202);
    let mut completion = None;
    wait_until(|| {
        completion = b.exporter.poll();
        completion.is_some()
    });
    assert_eq!(completion.unwrap().unwrap(), path);
    let png = image::open(path).unwrap().into_rgba8();
    assert_eq!(png.dimensions(), (size[0], size[1]));
    assert_eq!(png.into_raw(), expected);
    assert_eq!(b.native_context.image.as_ref().unwrap().image.rgba[0], 202);
}

#[test]
fn png_export_uses_frozen_context_pixels_after_browser_invalidation() {
    let (fixture, scene, source, owner) = fixture();
    let mut b = browser(scene, source, owner);
    let ctx = egui::Context::default();
    seed_image(&mut b, &ctx, 53);
    export_frozen_then_invalidate(&mut b, &ctx, &fixture.0.join("frozen-native-context.png"));
}

/// Bounded adapter acquisition without a runtime or an unbounded park loop.
fn gpu_state() -> eframe::egui_wgpu::RenderState {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
        fn wake_by_ref(self: &Arc<Self>) {
            self.0.unpark();
        }
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let config = eframe::egui_wgpu::WgpuConfiguration::default();
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut context = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(eframe::egui_wgpu::RenderState::create(
        &config,
        &instance,
        None,
        Default::default()
    ));
    let deadline = Instant::now() + TIMEOUT;
    loop {
        match std::future::Future::poll(future.as_mut(), &mut context) {
            std::task::Poll::Ready(result) => {
                return result.expect("explicit GPU test requires adapter");
            }
            std::task::Poll::Pending => {
                assert!(
                    Instant::now() < deadline,
                    "GPU adapter acquisition timed out"
                );
                std::thread::park_timeout(Duration::from_millis(10));
            }
        }
    }
}

fn attach_gpu(b: Browser, state: &eframe::egui_wgpu::RenderState) -> Browser {
    b.with_renderer3d(&state.device, state.target_format)
        .with_context_gpu(state.clone())
}

fn wait_readbacks_released(b: &Browser) {
    wait_until(|| {
        b.renderer3d
            .as_ref()
            .unwrap()
            .resource_stats()
            .is_some_and(|stats| stats.readbacks == 0)
    });
}

#[test]
#[ignore = "requires real GPU; bounded production native capture, scene composition and frozen PNG export"]
fn gpu_browser_generates_composed_context_and_exports_frozen_png() {
    let (fixture, scene, source, owner) = fixture();
    let state = gpu_state();
    let mut b = attach_gpu(browser(scene.clone(), source, owner), &state);
    let ctx = egui::Context::default();
    b.native_context.enabled = true;
    b.start_native_context(&ctx);
    assert!(
        b.native_context.request.is_some(),
        "{:?}",
        b.native_context.error
    );
    finish(&mut b, &ctx);
    assert!(
        b.native_context.error.is_none(),
        "{:?}",
        b.native_context.error
    );
    let image = b.native_context.image.as_ref().unwrap();
    let size = [image.image.info.width, image.image.info.height];
    assert!(size.iter().all(|&side| side > 0 && side <= 4096));
    assert!(u64::from(size[0]) * u64::from(size[1]) <= 4 * 1024 * 1024);
    assert_eq!(
        image.image.rgba.len(),
        size[0] as usize * size[1] as usize * 4
    );
    let without_aircraft = scene
        .visual
        .aircraft_context_controlled(owner, image.bounds, &|| false)
        .unwrap()
        .raster_controlled(None, None, ViewOptions::default(), &|| false)
        .unwrap();
    assert!(
        image
            .image
            .rgba
            .iter()
            .zip(&without_aircraft.rgba)
            .any(|(actual, empty)| actual != empty),
        "real body/shadow capture must contribute visible pixels beyond the selected-owner-excluded map"
    );
    wait_readbacks_released(&b);
    export_frozen_then_invalidate(
        &mut b,
        &ctx,
        &fixture.0.join("gpu-frozen-native-context.png"),
    );
    wait_readbacks_released(&b);
}

#[test]
#[ignore = "requires real GPU; production cancel/retry and frame/map invalidation with bounded readback release"]
fn gpu_browser_cancel_retry_frame_and_map_changes_revoke_old_capture() {
    let (_fixture, scene, source, owner) = fixture();
    let state = gpu_state();
    let mut b = attach_gpu(browser(scene.clone(), source.clone(), owner), &state);
    let ctx = egui::Context::default();
    b.native_context.enabled = true;
    b.start_native_context(&ctx);
    let first = b.native_context.request.expect("first capture queued");
    b.native_context.invalidate();
    b.start_native_context(&ctx);
    assert!(b.native_context.request.unwrap() > first);
    finish(&mut b, &ctx);
    assert!(
        b.native_context.error.is_none(),
        "{:?}",
        b.native_context.error
    );
    assert!(b.native_context.image.is_some());
    wait_readbacks_released(&b);
    let old = Arc::downgrade(&b.native_context.image.as_ref().unwrap().image);
    b.view3d.as_mut().unwrap().game.as_mut().unwrap().frames[0] = Some(1);
    frame(&mut b, &ctx);
    assert!(b.native_context.image.is_none());
    assert!(old.upgrade().is_none());
    assert!(b.native_context.request.is_none());
    b.start_native_context(&ctx);
    assert!(b.native_context.request.is_some());
    let mut replacement = scene.as_ref().clone();
    replacement.visual = Arc::new(scene.visual.as_ref().clone());
    b.set_applied_scene(Some((
        source,
        &replacement,
        scene.source.edit_base.as_ref().unwrap().clone(),
    )));
    assert!(b.native_context.request.is_none());
    assert!(b.native_context.image.is_none());
    assert!(b.native_context_key().is_none());
    wait_readbacks_released(&b);
    b.poll_native_context(&ctx);
    assert!(b.native_context.image.is_none());
    assert!(!b.native_context.enabled);
}

#[test]
fn context_inspector_busy_error_and_long_export_paths_do_not_reflow_controls() {
    let (_fixture, scene, source, owner) = fixture();
    for language in [Language::Chinese, Language::English] {
        let _language = i18n::enter(language);
        let b = browser(scene.clone(), source.clone(), owner);
        let mut h = Harness::builder()
            .with_size([1024., 768.])
            .with_accessibility_check(false)
            .with_max_steps(32)
            .with_context_setup(|ctx| {
                theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_ui_state(|ui, b: &mut Browser| b.native_context_ui(ui), b);
        h.run();
        let ctx = h.ctx.clone();
        seed_image(h.state_mut(), &ctx, 31);
        h.run();
        let buttons = [
            tr!(model.generate_map_snapshot),
            tr!(common.cancel),
            tr!(common.fit_view),
            "1:1",
            tr!(common.export_png),
        ];
        let rects: Vec<_> = buttons
            .iter()
            .map(|label| {
                h.get_by_role_and_label(egui::accesskit::Role::Button, label)
                    .rect()
            })
            .collect();
        let canvas = h.state().canvas_rect;
        h.state_mut().camera.one_to_one(1.);
        h.state_mut().camera.pan(egui::vec2(12., -7.));
        let camera = h
            .state_mut()
            .camera
            .view(egui::vec2(640., 400.), egui::vec2(4., 2.));
        for n in 0..30 {
            if n % 2 == 0 {
                h.state_mut().native_context.invalidate();
                h.state_mut().native_context.request = Some(n + 1);
                h.state_mut().export_status =
                    Some("Exported / 已导出 H:/very-long-directory/".repeat(60));
            } else {
                seed_image(h.state_mut(), &ctx, 31);
                h.state_mut().native_context.request = None;
                h.state_mut().native_context.error =
                    Some("Long diagnostic / 非常长的诊断信息 / ".repeat(60));
                h.state_mut().export_status = None;
            }
            h.run();
            for (label, expected) in buttons.iter().zip(&rects) {
                let actual = h
                    .get_by_role_and_label(egui::accesskit::Role::Button, label)
                    .rect();
                assert!(
                    (actual.min - expected.min).length() < 0.75
                        && (actual.size() - expected.size()).length() < 0.75,
                    "{language:?}/{n}/{label}: {expected:?} -> {actual:?}"
                );
            }
            assert_eq!(h.state().canvas_rect, canvas);
            assert_eq!(
                h.state_mut()
                    .camera
                    .view(egui::vec2(640., 400.), egui::vec2(4., 2.)),
                camera
            );
            if n % 2 == 0 {
                assert!(h.state().native_context_pixels().is_none());
            }
        }
    }
}
