//! Actor regressions: real bounded Bink decoding, no UI/logic transport ticks.
use super::*;
use ra2_map_assets::preview::video::{VideoFormat, VideoFrame, VideoLimits, VideoSession};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(10);

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    ctx.tex_manager().write().take_delta().clear();
    ctx
}

fn set_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn color(index: usize) -> u8 {
    32 + (index % 160) as u8
}

// The real decoder's BIKk constant-plane branch: independent 16x16 pictures,
// no audio, installed game files, oracle files, or mock decoding involved.
fn bink(frames: usize, fps: u32, damaged: Option<usize>) -> Arc<[u8]> {
    let mut bytes = vec![0; 48 + 4 * frames];
    bytes[..4].copy_from_slice(b"BIKk");
    set_u32(&mut bytes, 8, frames as u32);
    set_u32(&mut bytes, 20, 16);
    set_u32(&mut bytes, 24, 16);
    set_u32(&mut bytes, 28, fps);
    set_u32(&mut bytes, 32, 1);
    let mut largest = 0;
    for index in 0..frames {
        let offset = bytes.len();
        set_u32(&mut bytes, 48 + 4 * index, offset as u32 | 1);
        if damaged == Some(index) {
            // Valid container/index, truncated codec packet: fail on decoding,
            // not on opening, so the same owner can rewind to an intact frame.
            bytes.extend_from_slice(&[0, 0]);
        } else {
            bytes.extend_from_slice(&0u32.to_le_bytes());
            for plane in [color(index), 128, 128] {
                bytes.extend_from_slice(&(1u32 | (u32::from(plane) << 1)).to_le_bytes());
            }
        }
        largest = largest.max(bytes.len() - offset);
    }
    let length = bytes.len();
    set_u32(&mut bytes, 4, length as u32 - 8);
    set_u32(&mut bytes, 12, largest as u32);
    bytes.into()
}

fn resource(input: Arc<[u8]>) -> VideoResource {
    let session = VideoSession::open(
        input,
        VideoFormat::Bink,
        VideoLimits {
            // Multi-frame paused warmups must really continue in the actor;
            // one target request cannot hide the scheduling under a big batch.
            max_step_packets: 1,
            ..VideoLimits::default()
        },
        &|| false,
    )
    .unwrap();
    VideoResource {
        name: "runtime-fixture.bik".into(),
        resolved_name: "runtime-fixture.bik".into(),
        source: "authored actor regression".into(),
        info: session.info().clone(),
        session,
        fallback_note: None,
    }
}

fn wait_until(label: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {label}");
        // Every predicate releases its state guard before this sleep.
        thread::sleep(Duration::from_millis(1));
    }
}

fn wait_picture(view: &VideoView, target: usize) {
    wait_until("actor picture ready", || {
        let state = view.state();
        assert!(!state.failed, "actor failed before target {target}");
        !state.playing
            && state.pending.is_none()
            && state.warmup.is_none()
            && !state.seek_clock_held
            && state.frame == target
            && state
                .upload
                .as_ref()
                .is_some_and(|frame| frame.index == target)
    });
}

fn assert_no_texture_work(view: &VideoView, ctx: &egui::Context) {
    {
        let state = view.state();
        assert!(state.texture.is_none());
        assert_eq!(state.texture_uploads, 0);
        assert!(state.uploaded_frame.is_none());
        assert!(state.uploaded_generation.is_none());
    }
    let mut delta = ctx.tex_manager().write().take_delta();
    let no_uploads = delta.set.is_empty();
    let no_frees = delta.free.is_empty();
    delta.clear();
    assert!(no_uploads, "actor created a texture upload");
    assert!(no_frees, "actor changed GPU texture ownership");
}

fn playback_without_ui(fps: u32) {
    let ctx = context();
    let view = VideoView::new(resource(bink(240, fps, None)), &ctx).unwrap();
    wait_picture(&view, 0);
    assert_no_texture_work(&view, &ctx);
    {
        let mut state = view.state_mut();
        state.upload.take();
        state.play(true);
    }
    let started = Instant::now();
    let mut previous = 0;
    // No run_ui, run_logic, poll_video, tick, or advance. Read/consume only once
    // per 250 ms; the pump must produce all intermediate decode work itself.
    for _ in 0..4 {
        thread::sleep(Duration::from_millis(250));
        let (frame, seconds, frame_seconds, uploaded) = {
            let mut state = view.state_mut();
            assert!(state.playing);
            assert!(!state.failed);
            assert!(state.chunks.is_empty());
            assert!(state.output.is_none());
            (
                state.frame,
                state.seconds(),
                state.frame_seconds(state.frame),
                state
                    .upload
                    .take()
                    .expect("latest frame between slow reads"),
            )
        };
        assert_eq!(uploaded.index, frame);
        assert_eq!(
            &uploaded.rgba[..4],
            &[color(frame), color(frame), color(frame), 255]
        );
        assert!(frame > previous, "actor stalled between slow consumers");
        assert!(
            frame_seconds <= seconds + 0.000_001,
            "presented a future frame"
        );
        // A little scheduler slack, but not cumulative drift: the old one-step
        // 10 ms pump falls at least 20 frames behind 120 fps by the fourth read.
        assert!(
            seconds - frame_seconds <= 0.075,
            "{fps} fps fell behind: frame {frame}, clock {seconds:.3}, picture {frame_seconds:.3}"
        );
        assert!((seconds - started.elapsed().as_secs_f64()).abs() < 0.075);
        assert!(view.take_error().is_none());
        assert_no_texture_work(&view, &ctx);
        previous = frame;
    }
    view.pause();
}

#[test]
fn actor_30fps_tracks_clock_with_250ms_consumption_and_no_ui() {
    playback_without_ui(30);
}

#[test]
fn actor_120fps_is_not_limited_to_100_decode_steps_per_second() {
    playback_without_ui(120);
}

#[test]
fn future_picture_wait_uses_existing_clock_and_has_a_one_ms_floor() {
    let ctx = context();
    let mut state = VideoState::new(resource(bink(48, 120, None)), &ctx).unwrap();
    state.play(true);
    state.picture = Some(VideoFrame {
        index: 1,
        pts_ns: 8_333_333,
        rgba: vec![0; 16 * 16 * 4],
    });
    let timeout = wait_duration(&state);
    assert!(timeout < PUMP_INTERVAL);
    assert!(timeout >= Duration::from_millis(1));
    state.clock_seconds = 1.;
    assert_eq!(wait_duration(&state), Duration::from_millis(1));
    state.play(false);
    assert_eq!(wait_duration(&state), PUMP_INTERVAL);
}

#[test]
fn paused_actor_sleeps_then_wakes_for_play_and_exact_multibatch_seek() {
    let ctx = context();
    let view = VideoView::new(resource(bink(96, 30, None)), &ctx).unwrap();
    wait_picture(&view, 0);
    let idle_ticks = view.state().transport_ticks;
    thread::sleep(Duration::from_millis(40));
    assert_eq!(
        view.state().transport_ticks,
        idle_ticks,
        "paused idle pump spun"
    );
    view.state_mut().play(true);
    wait_until("idle actor woke for play", || view.state().frame >= 2);
    view.pause();
    wait_until("pause drained in-flight response", || {
        let state = view.state();
        !state.playing && state.pending.is_none() && state.warmup.is_none()
    });
    let (paused_frame, paused_seconds, paused_ticks) = {
        let state = view.state();
        (state.frame, state.seconds(), state.transport_ticks)
    };
    thread::sleep(Duration::from_millis(40));
    {
        let state = view.state();
        assert_eq!(state.frame, paused_frame);
        assert_eq!(state.seconds(), paused_seconds);
        assert_eq!(state.transport_ticks, paused_ticks);
    }
    view.state_mut().seek(40).unwrap();
    wait_picture(&view, 40);
    {
        let state = view.state();
        assert_eq!(state.seconds(), state.frame_seconds(40));
        assert_eq!(state.upload.as_ref().unwrap().rgba[0], color(40));
        assert!(state.chunks.is_empty());
    }
    assert_no_texture_work(&view, &ctx);
}

#[test]
fn replacing_and_cancelling_seek_cannot_publish_old_epoch_pictures() {
    let ctx = context();
    let view = VideoView::new(resource(bink(192, 120, None)), &ctx).unwrap();
    wait_picture(&view, 0);
    let original_generation = view.state().generation.unwrap();
    {
        let mut state = view.state_mut();
        state.seek(180).unwrap();
        let replaced = state.pending.unwrap();
        state.seek(5).unwrap();
        assert!(state.pending.unwrap() > replaced);
    }
    wait_picture(&view, 5);
    assert!(view.state().generation.unwrap() > original_generation);
    {
        let mut state = view.state_mut();
        state.seek(180).unwrap();
        // The same cancellation path used by wrapper errors/shutdown. Even a
        // racing successful old response must not repopulate this failed state.
        state.fail();
    }
    thread::sleep(Duration::from_millis(40));
    {
        let state = view.state();
        assert!(state.failed);
        assert!(state.pending.is_none());
        assert!(state.warmup.is_none());
        assert!(state.picture.is_none());
        assert!(state.paused_picture.is_none());
        assert!(state.upload.is_none());
        assert!(state.chunks.is_empty());
        assert!(state.output.is_none());
    }
    view.state_mut().seek(7).unwrap();
    wait_picture(&view, 7);
    assert!(view.take_error().is_none());
    assert_no_texture_work(&view, &ctx);
}

#[test]
fn failed_decode_error_is_not_delivered_after_same_actor_seek_retry() {
    let ctx = context();
    let view = VideoView::new(resource(bink(48, 30, Some(1))), &ctx).unwrap();
    wait_picture(&view, 0);
    view.state_mut().seek(1).unwrap();
    wait_until("damaged packet reported", || view.state().failed);
    assert!(view.shared.error.lock().unwrap().is_some());
    // Intentionally do not consume the error. Restoring state must atomically
    // invalidate this mailbox entry before Browser's next take_error.
    view.state_mut().seek(0).unwrap();
    assert!(
        view.take_error().is_none(),
        "stale failure escaped after retry"
    );
    wait_picture(&view, 0);
    thread::sleep(Duration::from_millis(30));
    assert!(!view.state().failed);
    assert!(view.take_error().is_none());
    // A new genuine failure still reaches the mailbox exactly once.
    view.state_mut().seek(1).unwrap();
    wait_until("second damaged packet reported", || view.state().failed);
    assert!(view.take_error().is_some());
    assert!(view.take_error().is_none());
    view.state_mut().seek(0).unwrap();
    wait_picture(&view, 0);
}

#[test]
fn from_state_transfers_ownership_and_needs_no_synchronous_pump_handshake() {
    let ctx = context();
    let mut state = VideoState::new(resource(bink(64, 30, None)), &ctx).unwrap();
    state.seek(12).unwrap();
    let view = VideoView::from_state(state, &ctx).unwrap();
    // Immediate guarded mutation is valid whether or not the pump has started.
    // No sleep or wait is performed while this guard owns the mutex.
    {
        let mut state = view.state_mut();
        state.seek(6).unwrap();
        assert!(!state.playing);
    }
    wait_picture(&view, 6);
    assert_no_texture_work(&view, &ctx);
}

#[test]
fn idle_and_active_drop_release_actor_and_decoder_without_strong_wakeup_cycle() {
    for active in [false, true] {
        let ctx = context();
        let input = bink(192, 120, None);
        let input_weak = Arc::downgrade(&input);
        let view = VideoView::new(resource(input), &ctx).unwrap();
        wait_picture(&view, 0);
        let owner_weak = Arc::downgrade(&view.shared);
        if active {
            let mut state = view.state_mut();
            state.play(true);
            state.seek(180).unwrap();
        }
        let (send, done) = mpsc::channel();
        let dropper = thread::spawn(move || {
            drop(view);
            let _ = send.send(());
        });
        assert!(
            done.recv_timeout(Duration::from_secs(1)).is_ok(),
            "drop waited for codec completion (active={active})"
        );
        dropper.join().unwrap();
        wait_until("all actor and decoder ownership released", || {
            owner_weak.strong_count() == 0 && input_weak.strong_count() == 0
        });
    }
}

// Drain the decoder's earlier notification before starting the transport. The
// final paused picture must generate its own wake after entering the UI mailbox.
fn paused_completion_repaints_after_decoder_notification(target: usize) {
    let ctx = context();
    let (decoder_send, decoder_repaint) = mpsc::channel();
    ctx.set_request_repaint_callback(move |_| {
        let _ = decoder_send.send(());
    });
    let mut state = VideoState::new(resource(bink(16, 30, None)), &ctx).unwrap();
    decoder_repaint.recv_timeout(TIMEOUT).unwrap();
    if target != 0 {
        state.seek(target).unwrap();
    }
    // A UI pass can consume the decoder wake before advance accepts the result.
    // It cannot upload a picture that is still in the decoder's response slot.
    for _ in 0..3 {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            state.upload_picture(ui.ctx());
        });
        output.textures_delta.clear();
    }
    assert!(state.texture.is_none());
    let (send, repaint) = mpsc::channel();
    ctx.set_repaint_observer(move |request| {
        // Observe requests before egui coalesces them, and distinguish the
        // transport's completion notification from decoder/timed repaint wakes.
        if request.delay == Duration::ZERO
            && thread::current().name() == Some("resource-video-transport")
        {
            let _ = send.send(());
        }
    });
    let view = VideoView::from_state(state, &ctx).unwrap();
    repaint
        .recv_timeout(TIMEOUT)
        .expect("paused transport did not repaint its completed picture");
    wait_picture(&view, target);
    assert_no_texture_work(&view, &ctx);
    {
        let mut state = view.state_mut();
        assert_eq!(state.upload.as_ref().unwrap().rgba[0], color(target));
        assert!(!active(&state));
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            state.upload_picture(ui.ctx());
        });
        assert_eq!(state.uploaded_frame, Some(target));
        assert_eq!(state.uploaded_generation, state.generation);
        assert_eq!(state.texture_uploads, 1);
        output.textures_delta.clear();
    }
    let ticks = view.state().transport_ticks;
    thread::sleep(Duration::from_millis(40));
    assert_eq!(view.state().transport_ticks, ticks);
    assert!(
        repaint.try_recv().is_err(),
        "settled paused owner kept repainting"
    );
}

#[test]
fn paused_initial_load_repaints_when_final_picture_is_ready() {
    paused_completion_repaints_after_decoder_notification(0);
}

#[test]
fn paused_multibatch_seek_repaints_when_final_picture_is_ready() {
    paused_completion_repaints_after_decoder_notification(8);
}
