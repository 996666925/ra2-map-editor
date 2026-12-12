//! Production video-inspector layout, with real decoding but no audio device or GPU.
use super::*;
use egui_kittest::{Harness, kittest::Queryable as _};
use preview::video::{VideoFormat, VideoLimits, VideoSession};

fn harness(size: [f32; 2], ppp: f32) -> Harness<'static, Browser> {
    let mut harness = Harness::builder()
        .with_size(size)
        .with_pixels_per_point(ppp)
        .with_accessibility_check(false)
        .with_max_steps(32)
        .with_context_setup(|ctx| {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(
            |ui, browser| browser.preview_video(ui),
            Browser::new(egui::Context::default(), None, &AssetSelection::default()).unwrap(),
        );
    let ctx = harness.ctx.clone();
    let bytes: Arc<[u8]> = Arc::from(vera20k_core::test_fixture::bytes(
        "tests/fixtures/webm/solid_sine.webm",
    ));
    let session =
        VideoSession::open(bytes, VideoFormat::Webm, VideoLimits::default(), &|| false).unwrap();
    harness.state_mut().accept_video(
        preview::VideoResource {
            name: "long-video.bik".into(),
            resolved_name: "long-video.bik".into(),
            source: "movie.mix".into(),
            info: session.info().clone(),
            session,
            fallback_note: None,
        },
        &ctx,
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let ready = {
            let mut state = harness.state().video_view.as_ref().unwrap().state_mut();
            state.upload_picture(&ctx);
            state.pending.is_none() && state.texture.is_some()
        };
        if ready {
            break;
        }
        assert!(Instant::now() < deadline, "layout fixture decode timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
    harness.run();
    if snapshot(&harness).is_none() {
        harness
            .get_by_role_and_label(egui::accesskit::Role::Button, tr!("预览设置"))
            .click();
        harness.run();
    }
    harness
}

fn snapshot(harness: &Harness<'_, Browser>) -> Option<VideoLayoutSnapshot> {
    harness
        .ctx
        .data(|data| data.get_temp(egui::Id::unique("video-layout-snapshot")))
}

#[test]
fn video_inspector_never_expands_for_long_paths_and_diagnostics() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        for size in [[540., 420.], [800., 600.], [1280., 800.]] {
            for ppp in [1., 1.5] {
                let mut harness = harness(size, ppp);
                let canvas = harness.state().canvas_rect.unwrap();
                harness.state_mut().error = Some("unbroken_resource_error_".repeat(80));
                let mut state = harness.state().video_view.as_ref().unwrap().state_mut();
                let view = &mut *state;
                view.name = format!("{}.bik", "long_unbroken_name".repeat(50));
                view.resolved_name = format!("{}.webm", "resolved_resource_".repeat(50));
                view.source = format!(
                    "C:\\{}movie.mix",
                    "long directory without separator ".repeat(40)
                );
                view.fallback_note = Some("unbroken_fallback_reason_".repeat(100));
                view.info.warnings = vec!["unbroken_codec_warning_".repeat(100); 12];
                drop(state);
                harness.run();
                harness.get_by_label(tr!("警告")).click();
                harness.run();
                let layout = snapshot(&harness).expect("inspector is open");
                assert_eq!(harness.state().canvas_rect.unwrap(), canvas);
                assert!(
                    layout.content_size.x <= layout.scroll_viewport.width() + 1.,
                    "horizontal overflow: {size:?}/{ppp}/{language:?}: {:?} into {:?}",
                    layout.content_size,
                    layout.scroll_viewport
                );
                assert!(
                    layout
                        .inspector
                        .expand(1.)
                        .contains_rect(layout.scroll_viewport)
                );
                for label in [tr!("播放"), tr!("停止"), tr!("上一帧"), tr!("下一帧")] {
                    let rect = harness
                        .get_by_role_and_label(egui::accesskit::Role::Button, label)
                        .rect();
                    assert!(
                        layout.scroll_viewport.expand(1.).contains_rect(rect),
                        "clipped control {label}: {rect:?}"
                    );
                }
                assert!(
                    !harness
                        .state()
                        .video_view
                        .as_ref()
                        .unwrap()
                        .state()
                        .output
                        .as_ref()
                        .unwrap()
                        .status()
                        .ready
                );
            }
        }
    }
}

#[test]
fn video_sliders_remain_usable_and_do_not_move_when_frame_digits_change() {
    for language in [
        crate::i18n::Language::Chinese,
        crate::i18n::Language::English,
    ] {
        let _language = crate::i18n::enter(language);
        let mut harness = harness([540., 440.], 1.5);
        // Exercise the maximum admitted frame-count width, without creating a
        // huge fixture or claiming that these synthetic UI edits decode video.
        harness
            .state_mut()
            .video_view
            .as_mut()
            .unwrap()
            .state_mut()
            .info
            .frame_count = 100_000;
        harness.run();
        let canvas = harness.state().canvas_rect.unwrap();
        let volume_rect = harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, tr!("音量"))
            .rect();
        let frame_rect = harness
            .get_by_role_and_label(egui::accesskit::Role::Slider, tr!("帧"))
            .rect();
        assert!(
            volume_rect.width() >= 100.,
            "volume rail collapsed: {volume_rect:?}"
        );
        assert!(
            frame_rect.width() >= 75.,
            "frame rail collapsed: {frame_rect:?}"
        );
        for frame in [0, 9, 999, 99_999] {
            let mut state = harness.state().video_view.as_ref().unwrap().state_mut();
            let view = &mut *state;
            view.frame = frame;
            view.source = "unbroken_new_source_".repeat(60);
            drop(state);
            harness.run();
            let layout = snapshot(&harness).unwrap();
            assert!(layout.content_size.x <= layout.scroll_viewport.width() + 1.);
            assert_eq!(harness.state().canvas_rect.unwrap(), canvas);
            assert_eq!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::Slider, tr!("音量"))
                    .rect(),
                volume_rect
            );
            assert_eq!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::Slider, tr!("帧"))
                    .rect(),
                frame_rect
            );
        }
        let step_rect = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, tr!("下一帧"))
            .rect();
        let stop_rect = harness
            .get_by_role_and_label(egui::accesskit::Role::Button, tr!("停止"))
            .rect();
        // Rendering the alternate caption is not permission to open an audio device.
        harness
            .state_mut()
            .video_view
            .as_ref()
            .unwrap()
            .state_mut()
            .playing = true;
        harness.run();
        assert_eq!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, tr!("下一帧"))
                .rect(),
            step_rect
        );
        assert_eq!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::Button, tr!("停止"))
                .rect(),
            stop_rect
        );
        assert_eq!(
            harness
                .get_by_role_and_label(egui::accesskit::Role::Slider, tr!("音量"))
                .rect(),
            volume_rect
        );
        harness
            .state_mut()
            .video_view
            .as_ref()
            .unwrap()
            .state_mut()
            .playing = false;
        for volume in [0., 0.25, 1.] {
            harness
                .get_by_role_and_label(egui::accesskit::Role::Slider, tr!("音量"))
                .set_value_accesskit(volume);
            harness.run();
            assert_eq!(
                harness.state().video_view.as_ref().unwrap().state().volume,
                volume as f32
            );
        }
    }
}

#[test]
fn pending_and_empty_movie_messages_use_the_allocated_canvas() {
    for pending in [false, true] {
        let mut harness = Harness::builder()
            .with_size([540., 420.])
            .with_accessibility_check(false)
            .with_context_setup(|ctx| {
                theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_ui_state(
                |ui, browser| browser.preview_video(ui),
                Browser::new(egui::Context::default(), None, &AssetSelection::default()).unwrap(),
            );
        harness.state_mut().request_id = pending.then_some(123);
        // A pending spinner requests repaint continually; bounded steps suffice
        // because this test intentionally has no worker result to complete it.
        harness.run_steps(3);
        let rect = harness
            .state()
            .canvas_rect
            .expect("loading/empty canvas allocation");
        assert!(harness.ctx.content_rect().contains_rect(rect));
        assert!(rect.width() > 250. && rect.height() > 200.);
        assert!(harness.state().video_view.is_none());
        let label = if pending {
            tr!("正在读取资源…")
        } else {
            tr!("视频尚未加载。")
        };
        let message = harness.get_by_label(label).rect();
        assert!(
            rect.contains_rect(message),
            "placeholder escaped canvas: {message:?}"
        );
    }
}
