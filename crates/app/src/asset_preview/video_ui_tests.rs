use super::*;
use preview::video::{VideoFormat, VideoLimits, VideoSession};

fn resource() -> preview::VideoResource {
    let bytes: Arc<[u8]> = Arc::from(vera20k_core::test_fixture::bytes(
        "tests/fixtures/webm/solid_sine.webm",
    ));
    let session =
        VideoSession::open(bytes, VideoFormat::Webm, VideoLimits::default(), &|| false).unwrap();
    preview::VideoResource {
        name: "movie.webm".into(),
        resolved_name: "movie.webm".into(),
        source: "fixture.mix".into(),
        info: session.info().clone(),
        session,
        fallback_note: None,
    }
}

fn settle(view: &mut VideoState, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        view.tick(ctx).unwrap();
        if view.pending.is_none() && view.texture.is_some() {
            return;
        }
        assert!(Instant::now() < deadline, "video UI decode timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

// Runtime tests wait for the actor instead of advancing the core themselves.
// Only the UI/test thread uploads textures. Never keep a guard while waiting:
// decoder completion also acquires the state lock before waking the actor.
fn settle_handle(handle: &VideoView, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        {
            let mut view = handle.state_mut();
            assert!(!view.failed, "video runtime failed while settling");
            view.upload_picture(ctx);
            if view.pending.is_none()
                && view.warmup.is_none()
                && !view.seek_clock_held
                && view.texture.is_some()
            {
                return;
            }
        }
        assert!(Instant::now() < deadline, "video runtime decode timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn initial_frame_and_nonzero_seek_decode_while_paused_without_opening_device() {
    let ctx = egui::Context::default();
    let mut view = VideoState::new(resource(), &ctx).unwrap();
    settle(&mut view, &ctx);
    assert_eq!(view.frame, 0);
    assert!(!view.playing);
    assert!(!view.output.as_ref().unwrap().status().ready);
    let generation = view.generation;
    view.seek(8).unwrap();
    assert!(view.texture.is_none());
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    settle(&mut view, &ctx);
    assert_eq!(view.frame, 8);
    assert_ne!(view.generation, generation);
    assert!(view.chunks.is_empty());
    assert!(!view.playing);
    assert!(!view.output.as_ref().unwrap().status().ready);
    view.seek(0).unwrap();
    settle(&mut view, &ctx);
    assert_eq!(view.frame, 0);
    assert_eq!(view.clock_seconds, 0.);
}

#[test]
fn latest_seek_replaces_pending_decode_and_muting_has_no_output_owner() {
    let ctx = egui::Context::default();
    let mut view = VideoState::new(resource(), &ctx).unwrap();
    view.track = None;
    view.seek(9).unwrap();
    view.seek(2).unwrap();
    settle(&mut view, &ctx);
    assert_eq!(view.frame, 2);
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
}

// These transport tests inject device snapshots at the video boundary. Any real
// output queues created below stay paused, so the tests never open a device.
fn idle_transport(ctx: &egui::Context) -> VideoState {
    let mut view = VideoState::new(resource(), ctx).unwrap();
    view.worker.cancel();
    view.pending = None;
    view.seek_clock_held = false;
    view
}

fn audio_status(seconds: f64, pending_seconds: f64) -> video_output::Status {
    video_output::Status {
        seconds,
        ready: true,
        playing: true,
        finished: false,
        starved: false,
        pending_seconds,
        underruns: 0,
        error: None,
    }
}

fn pcm_chunk(start_sample_frame: u64) -> VideoPcmChunk {
    VideoPcmChunk {
        track_index: 0,
        packet_index: 0,
        sample_rate: 1000,
        channels: 2,
        start_sample_frame,
        pts_ns: start_sample_frame * 1_000_000,
        source_time_ns: None,
        samples: vec![0.25; 200],
    }
}

fn final_step(view: &VideoState, audio: Vec<VideoPcmChunk>) -> VideoStep {
    let index = view.info.frame_count - 1;
    VideoStep {
        generation: view.generation.unwrap_or(1),
        reset: false,
        target_frame: index,
        next_frame: view.info.frame_count,
        reached_target: true,
        packets_decoded: 1,
        frame: Some(VideoFrame {
            index,
            pts_ns: view.info.frame_time_ns(index).unwrap(),
            rgba: vec![255; view.info.width as usize * view.info.height as usize * 4],
        }),
        audio,
    }
}

#[test]
fn short_audio_finishing_before_first_clock_poll_still_reaches_final_picture() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.playing = true;
    view.clock = Clock::Waiting;
    let status = video_output::Status {
        finished: true,
        playing: false,
        ..audio_status(0.25, 0.)
    };
    let now = Instant::now();
    view.update_clock_from_status(Some(&status), now);
    assert_eq!(view.clock_seconds, 0.25);
    assert!(matches!(view.clock, Clock::Wall));
    assert!(view.output.is_none());
    assert_eq!(view.seconds_at(None, now + Duration::from_millis(250)), 0.5);

    let step = final_step(&view, vec![]);
    view.accept(step).unwrap();
    view.clock_at -= Duration::from_secs_f64(view.frame_seconds(view.info.frame_count) + 1.);
    view.tick(&ctx).unwrap();
    assert_eq!(view.frame, view.info.frame_count - 1);
    assert!(view.texture.is_some());
    assert!(!view.playing);
    assert!(!view.failed);
}

#[test]
fn audio_underrun_reanchors_wall_clock_and_later_audio_cannot_rewind_it() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.chunks.push_back(pcm_chunk(400));
    view.feed_audio(&ctx).unwrap();
    view.playing = true;
    view.clock = Clock::Audio;
    view.clock_seconds = 0.4;
    let output = view.output.as_ref().unwrap() as *const video_output::VideoOutput;
    let now = Instant::now();
    let status = video_output::Status {
        starved: true,
        underruns: 1,
        ..audio_status(0.5, 0.)
    };
    view.update_clock_from_status(Some(&status), now);
    assert_eq!(view.clock_seconds, 0.5);
    assert!(matches!(view.clock, Clock::Wall));
    assert_eq!(
        view.seconds_at(None, now + Duration::from_millis(250)),
        0.75
    );
    assert!(view.audio_error.is_none());
    assert!(view.output.is_some());

    let queued_but_not_emitted = video_output::Status {
        pending_seconds: 0.1,
        ..status
    };
    let now = now + Duration::from_millis(250);
    view.update_clock_from_status(Some(&queued_but_not_emitted), now);
    assert!(matches!(view.clock, Clock::Wall));
    assert_eq!(view.clock_seconds, 0.75);
    let emitted = audio_status(0.76, 0.08);
    view.update_clock_from_status(Some(&emitted), now);
    assert!(matches!(view.clock, Clock::Audio));
    assert_eq!(view.seconds_at(Some(&emitted), now), 0.76);
    assert_eq!(view.output.as_ref().unwrap() as *const _, output);
}

#[test]
fn ready_queue_underrunning_during_waiting_cannot_freeze_picture_clock() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.playing = true;
    view.clock = Clock::Waiting;
    let now = Instant::now();
    let status = video_output::Status {
        starved: true,
        ..audio_status(0.125, 0.)
    };
    view.update_clock_from_status(Some(&status), now);
    assert!(matches!(view.clock, Clock::Wall));
    assert_eq!(view.clock_seconds, 0.125);
    assert_eq!(
        view.seconds_at(None, now + Duration::from_millis(125)),
        0.25
    );
}

#[test]
fn paused_device_error_revokes_audio_without_advancing_or_failing_video() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.chunks.push_back(pcm_chunk(0));
    view.feed_audio(&ctx).unwrap();
    assert!(view.output.is_some());
    assert!(!view.output.as_ref().unwrap().status().ready);
    view.clock_seconds = 0.125;
    view.chunks.push_back(pcm_chunk(100));
    let status = video_output::Status {
        ready: false,
        playing: false,
        error: Some("test device disconnected".into()),
        ..audio_status(0.2, 0.1)
    };
    view.update_clock_from_status(Some(&status), Instant::now());
    assert_eq!(view.clock_seconds, 0.125);
    assert_eq!(
        view.audio_error.as_deref(),
        Some("test device disconnected")
    );
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    assert!(!view.playing);
    assert!(!view.failed);

    let step = final_step(&view, vec![pcm_chunk(200)]);
    view.accept(step).unwrap();
    view.tick(&ctx).unwrap();
    assert!(view.chunks.is_empty());
    assert!(view.output.is_none());
    assert!(view.texture.is_some());
    assert_eq!(view.frame, view.info.frame_count - 1);
    assert_eq!(view.clock_seconds, 0.125);
    // The existing retry entry point creates a new decode/output generation.
    view.seek(0).unwrap();
    assert!(view.audio_error.is_none());
    assert!(view.pending.is_some());
}

#[test]
fn playing_device_error_preserves_position_and_video_continues_muted_to_end() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.playing = true;
    // The output opened and failed between UI polls, before Waiting could
    // observe ready=true. Its confirmed consumption must still be retained.
    view.clock = Clock::Waiting;
    view.clock_seconds = 0.1;
    let status = video_output::Status {
        ready: false,
        playing: false,
        error: Some("test output worker stopped".into()),
        ..audio_status(0.25, 0.)
    };
    let now = Instant::now();
    view.update_clock_from_status(Some(&status), now);
    assert_eq!(view.clock_seconds, 0.25);
    assert!(view.playing);
    assert!(matches!(view.clock, Clock::Wall));
    let step = final_step(&view, vec![pcm_chunk(0)]);
    view.accept(step).unwrap();
    view.clock_at -= Duration::from_secs_f64(view.frame_seconds(view.info.frame_count) + 1.);
    view.tick(&ctx).unwrap();
    assert_eq!(view.frame, view.info.frame_count - 1);
    assert!(view.texture.is_some());
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    assert!(!view.playing);
    assert!(!view.failed);
    assert_eq!(
        view.audio_error.as_deref(),
        Some("test output worker stopped")
    );
}

#[test]
fn enqueue_failure_after_clock_snapshot_is_an_audio_error_and_preserves_picture() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.chunks.push_back(pcm_chunk(0));
    view.feed_audio(&ctx).unwrap();
    // EOF is a deterministic queue rejection through the production API. It
    // exercises the same fallible enqueue boundary as a revoked output worker.
    view.output.as_ref().unwrap().finish();
    view.chunks.push_back(pcm_chunk(100));
    view.feed_audio(&ctx).unwrap();
    assert!(
        view.audio_error
            .as_ref()
            .unwrap()
            .contains(tr!(media.movie_audio_ended))
    );
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    assert!(!view.failed);
    let step = final_step(&view, vec![]);
    view.accept(step).unwrap();
    view.tick(&ctx).unwrap();
    assert_eq!(view.frame, view.info.frame_count - 1);
    assert!(view.texture.is_some());
}

#[test]
fn paused_long_audio_tail_is_bounded_and_resume_rebuilds_final_frame_once() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    let last = view.info.frame_count - 1;
    assert!(last > 0);
    view.target = last;
    view.next_frame = last;
    // Synthetic PCM exceeds the production packet limit with complete stereo packets.
    // No device can consume the queue while this transport is paused.
    for packet in 0..40 {
        view.chunks.push_back(pcm_chunk(packet * 100));
    }
    view.feed_audio(&ctx).unwrap();
    assert!(view.audio_resync);
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    assert!(view.audio_error.is_none());
    assert!(!view.playing);
    assert_eq!(view.clock_seconds, 0.);
    assert!(matches!(view.clock, Clock::Wall));

    let step = final_step(&view, vec![pcm_chunk(4000)]);
    view.accept(step).unwrap();
    view.tick(&ctx).unwrap();
    assert_eq!(view.frame, last);
    assert!(view.texture.is_some());
    assert!(view.pending.is_none());
    assert!(view.output.is_none());
    let texture = view.texture.as_ref().unwrap().id();
    view.toggle_playback().unwrap();
    assert!(view.playing);
    assert_eq!(view.texture.as_ref().unwrap().id(), texture);
    assert!(!view.audio_resync);
    assert_eq!(view.frame, last);
    assert_eq!(view.clock_seconds, view.frame_seconds(last));
    assert_eq!(view.warmup, Some(last));
    assert_eq!(view.target, last - 1);
    assert!(view.pending.is_some());
    assert!(view.output.is_none());
}

#[test]
fn paused_final_picture_with_audio_tail_resumes_without_rewinding_movie() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    let last = view.info.frame_count - 1;
    view.frame = last;
    view.target = last;
    view.next_frame = view.info.frame_count;
    view.reached = true;
    view.clock_seconds = view.frame_seconds(last);
    view.toggle_playback().unwrap();
    assert!(view.playing);
    assert_eq!(view.frame, last);
    assert_eq!(view.target, last);
    assert!(view.pending.is_none());
}

#[test]
fn completed_movie_play_rewinds_to_frame_zero() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.frame = view.info.frame_count - 1;
    view.next_frame = view.info.frame_count;
    view.reached = true;
    view.clock_seconds = view.frame_seconds(view.info.frame_count);
    view.toggle_playback().unwrap();
    assert!(view.playing);
    assert_eq!(view.frame, 0);
    assert_eq!(view.target, 0);
    assert_eq!(view.clock_seconds, 0.);
    assert!(view.pending.is_some());
}

#[test]
fn entering_object_mode_by_widget_revokes_browser_video_and_queued_audio_owner() {
    use egui_kittest::{Harness, kittest::Queryable as _};
    use ra2_map_assets::{catalog::Catalog, test_support::Fixture};

    let fixture = Fixture::with_startup_archives();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let source = PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    };
    let mut browser =
        Browser::new(egui::Context::default(), None, &AssetSelection::default()).unwrap();
    browser.preferences.map_source = true;
    browser.source = Some(source.clone());
    browser.set_applied_objects(Some((source, catalog)));

    let mut harness = Harness::builder()
        .with_size([800., 600.])
        .with_accessibility_check(false)
        .with_context_setup(|ctx| {
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .build_ui_state(|ui, browser| browser.object_mode_button(ui), browser);
    let ctx = harness.ctx.clone();
    harness.state_mut().accept_video(resource(), &ctx);
    settle_handle(harness.state().video_view.as_ref().unwrap(), &ctx);
    {
        let mut view = harness.state().video_view.as_ref().unwrap().state_mut();
        assert!(view.texture.is_some());
        assert!(view.output.is_some());
        assert!(!view.output.as_ref().unwrap().status().ready);
        // Exercise an active owner with queued PCM and decode work. The runtime
        // uses its no-device test backend even after this guard wakes it.
        view.playing = true;
        view.chunks.push_back(pcm_chunk(10_000));
        view.request(1, VideoAudioMode::Emit).unwrap();
        assert!(view.pending.is_some());
        assert!(!view.chunks.is_empty());
    }
    assert!(harness.state().object_view.is_none());

    // Playback now repaints independently; do not wait for UI quiescence.
    harness.run_steps(2);
    harness
        .get_by_role_and_label(
            egui::accesskit::Role::Button,
            tr!(object_preview.infantry_actions),
        )
        .click();
    harness.run_steps(2);
    let browser = harness.state();
    assert!(
        browser.object_view.is_some(),
        "production object entry was clicked"
    );
    assert!(
        browser.video_view.is_none(),
        "video/output owner survived object entry"
    );
    assert!(!browser.playing);
    assert!(browser.request_id.is_none());
    assert!(browser.error.is_none(), "{:?}", browser.error);
}

#[test]
fn actor_picture_failure_is_polled_by_browser_and_can_seek_again() {
    let ctx = egui::Context::default();
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.accept_video(resource(), &ctx);
    settle_handle(browser.video_view.as_ref().unwrap(), &ctx);
    let oversized_width = ctx.input(|input| input.max_texture_side) as u32 + 1;
    let (old_texture, width) = {
        let mut view = browser.video_view.as_ref().unwrap().state_mut();
        assert!(view.output.is_some());
        let old_texture = view.texture.as_ref().unwrap().id();
        let width = view.info.width;
        view.worker.cancel();
        view.pending = None;
        // Queued PCM makes this paused owner active so the autonomous pump
        // reaches the injected picture and the production device-size guard.
        view.chunks.push_back(pcm_chunk(100));
        view.picture = final_step(&view, vec![]).frame;
        view.info.width = oversized_width;
        (old_texture, width)
    };
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        // Observe failure without polling: Browser must not drive this step.
        let failed = browser.video_view.as_ref().unwrap().state().failed;
        if failed {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "actor did not fail oversized picture"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(browser.error.is_none());
    browser.poll_video(&ctx);
    assert!(
        browser
            .error
            .as_ref()
            .unwrap()
            .contains(tr!(media.movie_exceeds_device_texture_dimensions))
    );
    {
        let view = browser.video_view.as_ref().unwrap().state();
        assert!(view.failed);
        assert!(!view.playing);
        assert!(view.pending.is_none());
        assert!(view.warmup.is_none());
        assert!(view.picture.is_none());
        assert!(view.chunks.is_empty());
        assert!(view.output.is_none());
        assert_eq!(view.texture.as_ref().unwrap().id(), old_texture);
    }
    // Repeated polls cannot silently restart the failed transport.
    browser.poll_video(&ctx);
    {
        let mut view = browser.video_view.as_ref().unwrap().state_mut();
        assert!(view.failed);
        assert!(view.output.is_none());
        assert!(view.pending.is_none());
        view.info.width = width;
        view.seek(2).unwrap();
    }
    settle_handle(browser.video_view.as_ref().unwrap(), &ctx);
    let view = browser.video_view.as_ref().unwrap().state();
    assert!(!view.failed);
    assert_eq!(view.frame, 2);
    assert!(!view.playing);
    assert!(!view.output.as_ref().unwrap().status().ready);
}

#[test]
fn paused_video_widgets_step_back_and_stop_through_production_transport() {
    use egui_kittest::{Harness, kittest::Queryable as _};

    let mut harness = Harness::builder()
        .with_size([800., 600.])
        .with_pixels_per_point(1.5)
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
    let ctx = harness.ctx.clone();
    harness.state_mut().accept_video(resource(), &ctx);
    settle_handle(harness.state().video_view.as_ref().unwrap(), &ctx);
    harness.run();
    for (label, expected) in [
        (tr!(common.next_frame), 1),
        (tr!(common.next_frame), 2),
        (tr!(common.previous_frame), 1),
        (tr!(media.stop), 0),
    ] {
        let button = harness.get_by_role_and_label(egui::accesskit::Role::Button, label);
        assert!(harness.ctx.content_rect().contains_rect(button.rect()));
        button.click();
        harness.run_steps(2);
        assert!(!harness.state().video_view.as_ref().unwrap().state().playing);
        settle_handle(harness.state().video_view.as_ref().unwrap(), &ctx);
        {
            let view = harness.state().video_view.as_ref().unwrap().state();
            assert_eq!(view.frame, expected);
            assert!(view.texture.is_some());
            assert!(!view.output.as_ref().unwrap().status().ready);
            assert!(view.chunks.is_empty());
        }
        harness.run();
    }
    assert_eq!(
        harness
            .state()
            .video_view
            .as_ref()
            .unwrap()
            .state()
            .clock_seconds,
        0.
    );
}

#[test]
fn unsupported_resource_and_source_unmount_revoke_video_owner() {
    let ctx = egui::Context::default();
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.accept_video(resource(), &ctx);
    settle_handle(browser.video_view.as_ref().unwrap(), &ctx);
    {
        let mut view = browser.video_view.as_ref().unwrap().state_mut();
        assert!(view.output.is_some());
        view.chunks.push_back(pcm_chunk(100));
        view.request(1, VideoAudioMode::Emit).unwrap();
    }
    browser.open_name("unavailable.xyz".into(), 0);
    assert!(browser.video_view.is_none());
    assert!(browser.request_id.is_none());

    browser.accept_video(resource(), &ctx);
    settle_handle(browser.video_view.as_ref().unwrap(), &ctx);
    assert!(
        browser
            .video_view
            .as_ref()
            .unwrap()
            .state()
            .output
            .is_some()
    );
    browser.unmount();
    assert!(browser.video_view.is_none());
    assert!(browser.source.is_none());
    assert!(browser.request_id.is_none());
    assert!(!browser.playing);
}

#[test]
fn fatal_transport_failure_cancels_outstanding_seek_without_republishing() {
    let ctx = egui::Context::default();
    let mut view = VideoState::new(resource(), &ctx).unwrap();
    settle(&mut view, &ctx);
    view.seek(8).unwrap();
    assert!(view.pending.is_some());
    assert!(view.warmup.is_some());
    view.chunks.push_back(pcm_chunk(100));
    view.fail();
    assert!(view.failed);
    assert!(view.pending.is_none());
    assert!(view.warmup.is_none());
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    assert!(view.picture.is_none());
    // Failure makes UI ticks inert while the cancelled atomic codec call exits.
    for _ in 0..3 {
        view.tick(&ctx).unwrap();
        assert!(view.pending.is_none());
        assert!(view.output.is_none());
        assert!(view.texture.is_none());
    }
    view.seek(1).unwrap();
    settle(&mut view, &ctx);
    assert!(!view.failed);
    assert_eq!(view.frame, 1);
    assert!(view.texture.is_some());
    assert!(!view.playing);
}

#[test]
fn pause_holds_a_future_picture_before_or_after_its_decode_reply() {
    for reply_before_pause in [false, true] {
        let ctx = egui::Context::default();
        let mut view = VideoState::new(resource(), &ctx).unwrap();
        view.track = None;
        settle(&mut view, &ctx);
        // Make the not-yet-due interval large independently of fixture FPS.
        view.info.fps_num = 1;
        view.info.fps_den = 60;
        let step = final_step(&view, vec![]);
        let future = step.frame.as_ref().unwrap().index;
        view.play(true);
        if reply_before_pause {
            view.accept(step).unwrap();
            assert_eq!(view.picture.as_ref().unwrap().index, future);
            view.pause();
        } else {
            view.pause();
            view.accept(step).unwrap();
        }
        let frozen = view.seconds();
        view.tick(&ctx).unwrap();
        assert_eq!(view.frame, 0);
        assert_eq!(view.seconds(), frozen);
        assert!(view.picture.is_none());
        assert_eq!(view.paused_picture.as_ref().unwrap().index, future);

        view.play(true);
        view.tick(&ctx).unwrap();
        assert_eq!(view.frame, 0);
        assert_eq!(view.picture.as_ref().unwrap().index, future);
        assert!(view.paused_picture.is_none());
        view.clock_seconds = view.frame_seconds(future);
        view.tick(&ctx).unwrap();
        assert_eq!(view.frame, future);
        assert!(view.picture.is_none());
    }
}

#[test]
fn playing_seek_holds_target_pts_and_does_not_trim_pcm_for_decode_latency() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.play(true);
    let last = view.info.frame_count - 1;
    view.seek(last).unwrap();
    view.worker.cancel();
    view.pending = None;
    view.warmup = None;
    let target_seconds = view.frame_seconds(last);
    let first_sample = (target_seconds * 1000.).ceil() as u64;
    view.clock_at -= Duration::from_secs(3);
    view.chunks.push_back(pcm_chunk(first_sample - 1));
    assert_eq!(view.seconds(), target_seconds);
    view.feed_audio(&ctx).unwrap();
    let output = view.output.as_ref().unwrap().status();
    assert_eq!(output.seconds, first_sample as f64 / 1000.);
    assert_eq!(output.pending_seconds, 0.099);
    assert!(!output.playing);
    assert!(!output.ready);
    view.clock_at -= Duration::from_secs(3);
    assert_eq!(view.seconds(), target_seconds);

    // Finish through the no-device branch to check the wall-clock anchor.
    view.output = None;
    view.track = None;
    let step = final_step(&view, vec![]);
    view.accept(step).unwrap();
    view.tick(&ctx).unwrap();
    assert_eq!(view.frame, last);
    assert!(view.texture.is_some());
    assert!(!view.seek_clock_held);
    assert_eq!(view.clock_seconds, target_seconds);
    assert_eq!(
        view.seconds_at(None, view.clock_at + Duration::from_millis(250)),
        target_seconds + 0.25
    );
}

#[test]
fn playing_seek_resumes_after_nonzero_picture_without_trimming_latency_pcm() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.play(true);
    let target = 8;
    view.seek(target).unwrap();
    view.worker.cancel();
    view.pending = None;
    view.warmup = None;

    let target_seconds = view.frame_seconds(target);
    let first_sample = (target_seconds * 1000.).ceil() as u64;
    let target_pts = view.info.frame_time_ns(target).unwrap();
    let mut step = final_step(&view, vec![pcm_chunk(first_sample - 1)]);
    step.target_frame = target;
    step.next_frame = target + 1;
    step.frame = Some(VideoFrame {
        index: target,
        pts_ns: target_pts,
        rgba: vec![255; view.info.width as usize * view.info.height as usize * 4],
    });
    view.accept(step).unwrap();
    view.feed_audio(&ctx).unwrap();

    let queued = view.output.as_ref().unwrap().status();
    assert_eq!(queued.seconds, first_sample as f64 / 1000.);
    assert_eq!(queued.pending_seconds, 0.099);
    assert_eq!(view.seconds(), target_seconds);
    assert!(view.seek_clock_held);

    // A status sample from the previous audio clock can arrive after seek. It
    // must not pull the transport behind the target or trim its queued PCM.
    let now = Instant::now();
    view.update_clock_from_status(Some(&audio_status(target_seconds - 0.25, 0.099)), now);
    assert_eq!(view.seconds(), target_seconds);
    assert_eq!(view.clock_seconds, target_seconds);
    let queued = view.output.as_ref().unwrap().status();
    assert_eq!(queued.seconds, first_sample as f64 / 1000.);
    assert_eq!(queued.pending_seconds, 0.099);

    view.tick(&ctx).unwrap();
    assert_eq!(view.frame, target);
    assert_eq!(view.info.frame_time_ns(view.frame).unwrap(), target_pts);
    assert!(!view.seek_clock_held);
    assert_eq!(view.clock_seconds, target_seconds);

    // Continue through the production worker on the deterministic fixture with
    // wall-clock advancement (no physical audio device is required).
    view.output = None;
    view.clock = Clock::Wall;
    view.clock_at = Instant::now() - Duration::from_secs(10);
    let deadline = Instant::now() + Duration::from_secs(15);
    while view.frame <= target {
        view.tick(&ctx).unwrap();
        assert!(
            Instant::now() < deadline,
            "playback did not advance after seek"
        );
        if view.frame <= target {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let displayed_pts = view.info.frame_time_ns(view.frame).unwrap();
    view.update_clock_from_status(None, Instant::now());
    assert!(view.frame > target);
    assert!(displayed_pts > target_pts);
    assert!(view.clock_seconds > target_seconds);
    assert!(view.seconds() >= view.frame_seconds(view.frame));
}

#[test]
fn playing_seek_long_tail_keeps_target_pts_until_picture_then_rebuilds_audio() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.play(true);
    let last = view.info.frame_count - 1;
    view.seek(last).unwrap();
    view.worker.cancel();
    view.pending = None;
    view.warmup = None;
    let target_seconds = view.frame_seconds(last);
    let first_sample = (target_seconds * 1000.).ceil() as u64;
    for packet in 0..40 {
        view.chunks
            .push_back(pcm_chunk(first_sample + packet * 100));
    }
    view.feed_audio(&ctx).unwrap();
    assert!(view.audio_resync);
    assert!(view.output.is_none());
    assert!(view.chunks.is_empty());
    assert_eq!(view.seconds(), target_seconds);
    assert!(view.seek_clock_held);

    let step = final_step(&view, vec![pcm_chunk(first_sample + 4000)]);
    view.accept(step).unwrap();
    view.tick(&ctx).unwrap();
    assert!(view.texture.is_some());
    assert_eq!(view.frame, last);
    assert_eq!(view.seconds(), target_seconds);
    assert!(view.seek_clock_held);
    assert!(!view.audio_resync);
    assert_eq!(view.warmup, Some(last));
    assert!(view.pending.is_some());
    assert!(view.output.is_none());
}

#[test]
fn raw_queue_empty_during_interpolation_keeps_output_until_finished() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.chunks.push_back(pcm_chunk(100));
    view.feed_audio(&ctx).unwrap();
    view.playing = true;
    view.clock = Clock::Audio;
    let now = Instant::now();
    let draining = audio_status(0.199, 0.);
    view.update_clock_from_status(Some(&draining), now);
    assert!(view.output.is_some());
    assert!(matches!(view.clock, Clock::Audio));
    assert_eq!(view.clock_seconds, 0.199);

    let finished = video_output::Status {
        finished: true,
        playing: false,
        ..audio_status(0.2, 0.)
    };
    view.update_clock_from_status(Some(&finished), now);
    assert!(view.output.is_none());
    assert!(matches!(view.clock, Clock::Wall));
    assert_eq!(view.clock_seconds, 0.2);
    assert!(
        view.audio_eof,
        "Completion survives releasing the output owner"
    );
    view.seek(0).unwrap();
    assert!(
        !view.audio_eof,
        "A new transport must not inherit old EOF evidence"
    );
}

#[test]
fn device_failure_button_rebuilds_autonomous_transport_without_reusing_generation() {
    // Suppress device actors on both the UI thread and (inside runtime) its
    // autonomous thread; this test exercises real queues, not OS hardware.
    video_output::test_without_device(|| {
        use egui_kittest::{Harness, kittest::Queryable as _};

        for language in [
            crate::i18n::Language::Chinese,
            crate::i18n::Language::English,
        ] {
            let _language = crate::i18n::enter(language);
            for size in [[900., 650.], [640., 480.]] {
                for was_playing in [false, true] {
                    let mut harness = Harness::builder()
                        .with_size(size)
                        .with_pixels_per_point(1.25)
                        .with_accessibility_check(false)
                        .with_context_setup(|ctx| {
                            theme::install(ctx);
                            ctx.add_font_provider(Arc::new(
                                egui_system_font_provider::SystemFontProvider::new(),
                            ));
                        })
                        .build_ui_state(
                            |ui, browser| browser.preview_video(ui),
                            Browser::new(
                                egui::Context::default(),
                                None,
                                &AssetSelection::default(),
                            )
                            .unwrap(),
                        );
                    let ctx = harness.ctx.clone();
                    harness.state_mut().accept_video(resource(), &ctx);
                    settle_handle(harness.state().video_view.as_ref().unwrap(), &ctx);
                    harness
                        .state()
                        .video_view
                        .as_ref()
                        .unwrap()
                        .state_mut()
                        .seek(4)
                        .unwrap();
                    settle_handle(harness.state().video_view.as_ref().unwrap(), &ctx);

                    for attempt in 0..3 {
                        let (generation, old_texture, frame, track) = {
                            let mut view = harness.state().video_view.as_ref().unwrap().state_mut();
                            let generation = view.generation;
                            let old_texture = view.texture.as_ref().unwrap().id();
                            let frame = view.frame;
                            let track = view.track;
                            assert!(view.output.is_some());
                            // Inject the production device-status/error boundary
                            // while holding only the short-lived state guard.
                            view.playing = was_playing;
                            view.clock = Clock::Waiting;
                            view.chunks.push_back(pcm_chunk(100));
                            let status = video_output::Status {
                                ready: false,
                                playing: false,
                                error: Some(format!("device disconnected {attempt}")),
                                ..audio_status(view.frame_seconds(frame), 0.)
                            };
                            view.update_clock_from_status(Some(&status), Instant::now());
                            assert!(view.audio_error.is_some());
                            assert!(view.output.is_none());
                            assert!(view.chunks.is_empty());
                            assert!(view.texture.is_some());
                            assert_eq!(view.playing, was_playing);
                            assert!(matches!(view.clock, Clock::Wall));
                            // Freeze only this injected error presentation until
                            // the real retry resets the seek clock. Keep the
                            // fixture's real FPS/PCM timestamps intact; once
                            // rebuilt, the device-free output's Waiting clock
                            // holds the position while we click the pause UI.
                            view.seek_clock_held = was_playing;
                            (generation, old_texture, frame, track)
                        };

                        harness.run_steps(2);
                        let button = harness.get_by_role_and_label(
                            egui::accesskit::Role::Button,
                            tr!(media.retry_audio_device),
                        );
                        button.scroll_to_me();
                        harness.run_steps(2);
                        harness
                            .get_by_role_and_label(
                                egui::accesskit::Role::Button,
                                tr!(media.retry_audio_device),
                            )
                            .click();
                        harness.run_steps(2);
                        {
                            let view = harness.state().video_view.as_ref().unwrap().state();
                            assert!(view.audio_error.is_none());
                            assert_eq!(view.frame, frame);
                            assert_eq!(view.track, track);
                            assert_eq!(view.playing, was_playing);
                            assert!(!view.failed);
                            // A live actor may already have accepted fresh PCM
                            // and uploaded the replacement by the time we read.
                            // Check both legal phases, never require a stalled
                            // pending job or mistake new output for the old one.
                            if view.generation.is_none() {
                                assert!(view.pending.is_some());
                                assert!(view.output.is_none());
                                assert!(view.chunks.is_empty());
                                assert!(view.texture.is_none());
                            } else {
                                assert_ne!(view.generation, generation);
                                assert!(
                                    view.pending.is_some()
                                        || (view.warmup.is_none() && !view.seek_clock_held)
                                );
                                if let Some(texture) = &view.texture {
                                    assert_ne!(texture.id(), old_texture);
                                    assert_eq!(view.uploaded_generation, view.generation);
                                }
                            }
                        }
                        assert!(harness.state().error.is_none());
                        assert!(
                            harness
                                .query_by_label(tr!(media.retry_audio_device))
                                .is_none()
                        );

                        if was_playing {
                            // Pause through the production widget; runtime's
                            // test backend keeps any intervening pump device-free.
                            harness
                                .get_by_role_and_label(
                                    egui::accesskit::Role::Button,
                                    tr!(common.pause),
                                )
                                .scroll_to_me();
                            harness.run_steps(2);
                            harness
                                .get_by_role_and_label(
                                    egui::accesskit::Role::Button,
                                    tr!(common.pause),
                                )
                                .click();
                            harness.run_steps(2);
                        }
                        assert!(!harness.state().video_view.as_ref().unwrap().state().playing);
                        settle_handle(harness.state().video_view.as_ref().unwrap(), &ctx);
                        {
                            let view = harness.state().video_view.as_ref().unwrap().state();
                            assert_ne!(view.generation, generation);
                            assert_eq!(view.frame, frame);
                            assert_eq!(view.track, track);
                            assert!(view.texture.is_some());
                            assert_ne!(view.texture.as_ref().unwrap().id(), old_texture);
                            assert!(view.audio_error.is_none());
                            assert!(!view.failed);
                            assert!(view.chunks.is_empty());
                            assert!(!view.output.as_ref().unwrap().status().ready);
                        }
                        harness.run();
                    }
                    harness.state_mut().unmount();
                    assert!(harness.state().video_view.is_none());
                }
            }
        }
    });
}

#[test]
fn natural_end_acknowledges_callback_finishing_after_initial_tick_snapshot() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.chunks.push_back(pcm_chunk(100));
    view.feed_audio(&ctx).unwrap();
    view.playing = true;
    view.clock = Clock::Audio;
    let duration = view.frame_seconds(view.info.frame_count);
    let now = Instant::now();
    let draining = audio_status(duration, 0.);
    // The first tick snapshot can still see interpolation draining, including
    // the case where its clock already reaches the declared media duration.
    view.update_clock_from_status(Some(&draining), now);
    view.finish_playback_from_status(Some(&draining), now);
    assert!(view.playing);
    assert!(view.output.is_some());
    assert!(!view.audio_eof);

    // Deterministically represent the callback changing between the two reads.
    let finished = video_output::Status {
        finished: true,
        playing: false,
        ..audio_status(duration, 0.)
    };
    view.finish_playback_from_status(Some(&finished), Instant::now());
    assert!(!view.playing);
    assert!(
        view.audio_eof,
        "Natural pause must not precede EOF acknowledgement"
    );
    assert!(view.output.is_none());
    assert!(view.clock_seconds >= duration);
    view.seek(0).unwrap();
    assert!(!view.audio_eof);
}

#[test]
fn natural_end_without_audio_stops_without_fabricating_audio_eof() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.playing = true;
    view.clock = Clock::Wall;
    view.clock_seconds = view.frame_seconds(view.info.frame_count);
    view.finish_playback_from_status(None, Instant::now());
    assert!(!view.playing);
    assert!(!view.audio_eof);
    assert!(view.output.is_none());
}

#[test]
fn early_end_poll_preserves_seek_presentation_clock_anchor() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.playing = true;
    view.clock = Clock::Wall;
    view.clock_seconds = view.frame_seconds(view.info.frame_count - 1);
    let anchor = view.clock_at;
    let position = view.clock_seconds;
    let poll_at = anchor + Duration::from_millis(10);
    assert!(view.seconds_at(None, poll_at) < view.frame_seconds(view.info.frame_count));

    view.finish_playback_from_status(None, poll_at);

    assert!(view.playing);
    assert_eq!(view.clock_seconds, position);
    assert_eq!(view.clock_at, anchor);
    assert!(!view.audio_eof);
}

#[test]
fn early_audio_end_releases_output_but_preserves_remaining_picture_time() {
    let ctx = egui::Context::default();
    let mut view = idle_transport(&ctx);
    view.chunks.push_back(pcm_chunk(100));
    view.feed_audio(&ctx).unwrap();
    view.playing = true;
    view.clock = Clock::Audio;
    let duration = view.frame_seconds(view.info.frame_count);
    let now = Instant::now();
    let finished = video_output::Status {
        finished: true,
        playing: false,
        ..audio_status(duration / 2., 0.)
    };

    view.finish_playback_from_status(Some(&finished), now);

    assert!(view.audio_eof);
    assert!(view.output.is_none());
    assert!(view.playing);
    assert!(matches!(view.clock, Clock::Wall));
    assert_eq!(view.clock_seconds, duration / 2.);
    assert_eq!(view.clock_at, now);

    view.finish_playback_from_status(None, now + Duration::from_secs(1));
    assert!(!view.playing);
}

#[test]
fn autonomous_hidden_video_keeps_latest_picture_and_ui_only_uploads_once() {
    let ctx = egui::Context::default();
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    let mut core = idle_transport(&ctx);
    core.track = None;
    core.info.fps_num = 1;
    core.info.fps_den = 60;
    core.info.frame_count = 100;
    core.next_frame = 100;
    core.reached = true;
    core.clock = Clock::Wall;
    let size = core.info.width as usize * core.info.height as usize * 4;
    browser.video_view = Some(VideoView::from_state(core, &ctx).unwrap());
    let mut hidden = egui::RawInput::default();
    hidden
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .minimized = Some(true);
    ctx.tex_manager().write().take_delta().clear();

    for frame in 1..=20 {
        let ticks = {
            let mut view = browser.video_view.as_ref().unwrap().state_mut();
            let ticks = view.transport_ticks;
            view.playing = true;
            view.clock_seconds = view.frame_seconds(frame) + 1.;
            view.clock_at = Instant::now();
            view.picture = Some(VideoFrame {
                index: frame,
                pts_ns: 0,
                rgba: vec![frame as u8; size],
            });
            ticks
        };
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let presented = {
                let view = browser.video_view.as_ref().unwrap().state();
                assert!(!view.failed);
                view.frame == frame
                    && view
                        .upload
                        .as_ref()
                        .is_some_and(|upload| upload.index == frame)
            };
            if presented {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "actor did not present injected picture"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        // The picture must arrive without run_logic/poll_video advancing it.
        let _ = ctx.run_logic(&hidden, |ctx| browser.poll_video(ctx));
        {
            let view = browser.video_view.as_ref().unwrap().state();
            assert_eq!(view.frame, frame);
            assert_eq!(view.upload.as_ref().unwrap().index, frame);
            assert_eq!(view.upload.as_ref().unwrap().rgba.len(), size);
            assert!(
                view.transport_ticks > ticks,
                "actor did not advance transport"
            );
            assert_eq!(view.texture_uploads, 0);
            assert!(view.texture.is_none());
        }
        let mut delta = ctx.tex_manager().write().take_delta();
        assert!(delta.set.is_empty());
        delta.clear();
    }

    // Quiesce the actor before comparing exact counters. Autonomous scheduling
    // makes an exact number of playing ticks meaningless, but neither logic
    // nor paint may add a tick to this fully idle owner.
    browser.video_view.as_ref().unwrap().pause();
    let ticks = browser.video_view.as_ref().unwrap().state().transport_ticks;
    let _ = ctx.run_logic(&hidden, |ctx| browser.poll_video(ctx));
    assert_eq!(
        browser.video_view.as_ref().unwrap().state().transport_ticks,
        ticks
    );
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| browser.preview_video(ui));
    output.textures_delta.clear();
    {
        let view = browser.video_view.as_ref().unwrap().state();
        assert_eq!(
            view.transport_ticks, ticks,
            "UI must not advance transport again"
        );
        assert_eq!(view.texture_uploads, 1);
        assert!(view.upload.is_none());
        assert!(view.texture.is_some());
        assert_eq!(view.frame, 20);
        assert_eq!(view.uploaded_frame, Some(20));
        assert_eq!(view.uploaded_generation, view.generation);
    }
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| browser.preview_video(ui));
    output.textures_delta.clear();
    {
        let view = browser.video_view.as_ref().unwrap().state();
        assert_eq!(
            view.transport_ticks, ticks,
            "repaint must not tick transport"
        );
        assert_eq!(
            view.texture_uploads, 1,
            "repaint must not upload the same picture twice"
        );
    }

    // This is the same explicit pause boundary used when switching to the map.
    browser.video_view.as_ref().unwrap().state_mut().playing = true;
    browser.hide();
    let paused = browser.video_view.as_ref().unwrap().state().clock_seconds;
    let _ = ctx.run_logic(&hidden, |ctx| browser.poll_video(ctx));
    let view = browser.video_view.as_ref().unwrap().state();
    assert!(!view.playing);
    assert_eq!(view.clock_seconds, paused);
}

#[test]
fn autonomous_hidden_seek_decodes_without_polling_or_gpu_and_replaces_pending_upload() {
    let ctx = egui::Context::default();
    let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
    browser.accept_video(resource(), &ctx);
    let hidden = egui::RawInput::default();
    for target in [0, 8, 2] {
        if target != 0 {
            let mut view = browser.video_view.as_ref().unwrap().state_mut();
            view.seek(target).unwrap();
            assert!(view.upload.is_none(), "seek must discard stale upload");
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let ready = {
                let view = browser.video_view.as_ref().unwrap().state();
                assert!(!view.failed, "hidden seek failed");
                if view.pending.is_none()
                    && view.warmup.is_none()
                    && let Some(upload) = &view.upload
                {
                    assert_eq!(view.frame, target);
                    assert_eq!(upload.index, target);
                    assert_eq!(view.clock_seconds, view.frame_seconds(target));
                    assert!(!view.seek_clock_held);
                    assert!(view.texture.is_none());
                    assert_eq!(view.texture_uploads, 0);
                    assert!(!view.output.as_ref().unwrap().status().ready);
                    true
                } else {
                    false
                }
            };
            if ready {
                break;
            }
            assert!(Instant::now() < deadline, "hidden decode did not settle");
            std::thread::sleep(Duration::from_millis(2));
        }
        // Poll only after the autonomous paused seek is fully complete.
        let _ = ctx.run_logic(&hidden, |ctx| browser.poll_video(ctx));
        assert!(browser.error.is_none());
    }
    let mut output = ctx.run_ui(egui::RawInput::default(), |ui| browser.preview_video(ui));
    output.textures_delta.clear();
    let view = browser.video_view.as_ref().unwrap().state();
    assert!(view.upload.is_none());
    assert_eq!(view.texture_uploads, 1);
    assert_eq!(view.frame, 2);
    assert_eq!(view.uploaded_frame, Some(2));
    assert_eq!(view.uploaded_generation, view.generation);
}
