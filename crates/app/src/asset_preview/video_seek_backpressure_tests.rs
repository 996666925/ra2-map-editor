//! Child of video_seek_tests: real codec PCM oracles and bounded seek warmup.
use super::*;

fn decoded_through(bytes: Arc<[u8]>, format: VideoFormat, target: usize) -> Vec<f32> {
    let mut session = VideoSession::open(bytes, format, VideoLimits::default(), &|| false).unwrap();
    let mut samples = Vec::new();
    for _ in 0..4096 {
        let step = session
            .step(target, preview::video::VideoAudioMode::Emit, &|| false)
            .unwrap();
        for chunk in step.audio {
            if chunk.track_index == 0 {
                samples.extend(chunk.samples);
            }
        }
        if step.reached_target {
            return samples;
        }
    }
    panic!("from-zero PCM oracle did not reach frame {target}");
}

fn pcm_bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|sample| sample.to_bits()).collect()
}

fn assert_exact_seek_suffix(bytes: Arc<[u8]>, format: VideoFormat, targets: &[usize]) {
    video_output::test_without_device(|| {
        let ctx = egui::Context::default();
        let mut preview = view(bytes.clone(), format, &ctx);
        settle(&mut preview, &ctx);
        let rate = preview.info.audio_tracks[0].sample_rate;
        let channels = usize::from(preview.info.audio_tracks[0].channels);
        for &target in targets {
            let oracle = decoded_through(bytes.clone(), format, target);
            let skip = (preview.frame_seconds(target) * f64::from(rate)).ceil() as usize * channels;
            assert!(skip < oracle.len(), "oracle has no PCM after seek target");
            preview.seek(target).unwrap();
            settle(&mut preview, &ctx);
            let output = preview
                .output
                .as_ref()
                .expect("seek lost the overlapping PCM");
            assert!(!output.status().ready, "test must not open an audio device");
            let actual = output.test_take_queued_pcm();
            assert_eq!(
                pcm_bits(&actual),
                pcm_bits(&oracle[skip..]),
                "frame {target}: seek must preserve exact decoded PCM, not just relabel its timestamp"
            );
            assert_eq!(output.test_queue_usage(), (0, 0));
        }
    });
}

#[test]
fn bink_seek_pcm_is_the_exact_from_zero_decoded_suffix() {
    assert_exact_seek_suffix(
        overlapping_bink().into(),
        VideoFormat::Bink,
        &[1, 6, 2, 10, 0],
    );
}

#[test]
fn webm_seek_pcm_is_the_exact_from_zero_decoded_suffix() {
    assert_exact_seek_suffix(
        Arc::from(test_fixture::bytes("tests/fixtures/webm/solid_sine.webm")),
        VideoFormat::Webm,
        &[1, 8, 2, 6, 0],
    );
}

/// Reuse the parent's real encoded audio/video packets, but supply enough
/// overlapping audio to cross the 32-packet queue cap in multiple worker steps.
fn long_prebuffer_bink() -> Arc<[u8]> {
    let source = overlapping_bink();
    let file = BinkFile::parse(Arc::from(source.as_slice())).unwrap();
    let audio = file.audio_packets(0).unwrap()[0].bytes;
    let frames = 96;
    let mut bytes = source[..60].to_vec();
    bytes.resize(60 + 4 * frames, 0);
    set_u32(&mut bytes, 8, frames as u32);
    // At target 80 the first retained packet is number 8. That aligns the
    // eight-frame worker batches so the full 32-packet queue is observable
    // before the following batch exercises backpressure.
    set_u32(&mut bytes, 28, 75);
    let mut largest = 0;
    for index in 0..frames {
        let offset = bytes.len();
        set_u32(&mut bytes, 60 + 4 * index, offset as u32 | 1);
        bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
        bytes.extend_from_slice(audio);
        bytes.extend_from_slice(file.video_packet(index % 12).unwrap());
        largest = largest.max(bytes.len() - offset);
    }
    let length = bytes.len();
    set_u32(&mut bytes, 4, length as u32 - 8);
    set_u32(&mut bytes, 12, largest as u32);
    bytes.into()
}

fn assert_one_pending_pcm_batch(preview: &VideoState) {
    let limits = VideoLimits::default();
    assert!(
        preview.chunks.len() <= limits.max_step_packets,
        "UI accumulated multiple unconsumed worker batches: {} chunks",
        preview.chunks.len()
    );
    let bytes = preview
        .chunks
        .iter()
        .map(|chunk| chunk.samples.len() * size_of::<f32>())
        .sum::<usize>();
    assert!(
        bytes <= limits.max_step_pcm_bytes,
        "UI PCM batch exceeded its budget"
    );
    if let Some(output) = &preview.output {
        let (packets, bytes) = output.test_queue_usage();
        let (max_packets, max_bytes) = video_output::VideoOutput::test_queue_limits();
        assert!(packets <= max_packets && bytes <= max_bytes);
        assert!(!output.status().ready, "test must not open an audio device");
    }
}

fn paused_pressure_view(bytes: Arc<[u8]>, ctx: &egui::Context, target: usize) -> VideoState {
    let mut preview = view(bytes, VideoFormat::Bink, ctx);
    settle(&mut preview, ctx);
    preview.seek(target).unwrap();
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut saw_full_queue = false;
    let mut saw_resync = false;
    loop {
        preview.tick(ctx).unwrap();
        assert_one_pending_pcm_batch(&preview);
        saw_full_queue |= preview.output.as_ref().is_some_and(|output| {
            output.test_queue_usage().0 == video_output::VideoOutput::test_queue_limits().0
        });
        saw_resync |= preview.audio_resync;
        if preview.warmup.is_none()
            && preview.pending.is_none()
            && preview.texture.is_some()
            && preview.frame == target
        {
            break;
        }
        assert!(Instant::now() < deadline, "paused warmup did not finish");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        saw_full_queue,
        "fixture never reached the output packet cap"
    );
    assert!(
        saw_resync,
        "paused overflow must defer audio until it can drain"
    );
    assert!(preview.audio_resync);
    assert!(preview.output.is_none());
    assert!(preview.chunks.is_empty());
    assert!(!preview.playing);
    assert!(preview.audio_error.is_none());
    assert_eq!(preview.seconds(), preview.frame_seconds(target));
    preview
}

#[test]
fn paused_multibatch_warmup_is_bounded_and_finishes_without_an_audio_device() {
    video_output::test_without_device(|| {
        let ctx = egui::Context::default();
        let preview = paused_pressure_view(long_prebuffer_bink(), &ctx, 80);
        assert!(preview.texture.is_some());
        assert!(preview.pending.is_none());
    });
}

#[test]
fn retained_picture_rebuild_waits_at_full_output_then_drains_exact_pcm_and_advances() {
    video_output::test_without_device(|| {
        let ctx = egui::Context::default();
        let bytes = long_prebuffer_bink();
        let target = 80;
        let mut preview = paused_pressure_view(bytes.clone(), &ctx, target);
        let texture = preview.texture.as_ref().unwrap().id();
        let rate = preview.info.audio_tracks[0].sample_rate;
        let channels = usize::from(preview.info.audio_tracks[0].channels);
        let skip = (preview.frame_seconds(target) * f64::from(rate)).ceil() as usize * channels;
        let oracle = decoded_through(bytes, VideoFormat::Bink, target);
        preview.toggle_playback().unwrap();
        assert!(preview.playing);
        assert_eq!(preview.texture.as_ref().unwrap().id(), texture);
        assert!(!preview.audio_resync);
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            preview.tick(&ctx).unwrap();
            assert_one_pending_pcm_batch(&preview);
            assert!(
                !preview.audio_resync,
                "retained-picture rebuild must not loop into resync"
            );
            let full = preview.output.as_ref().is_some_and(|output| {
                output.test_queue_usage().0 == video_output::VideoOutput::test_queue_limits().0
            });
            if full && !preview.chunks.is_empty() && preview.pending.is_none() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "rebuild never exercised blocked warmup"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            preview.warmup.is_some(),
            "fixture must fill output before warmup completes"
        );
        let next_frame = preview.next_frame;
        let queued_chunks = preview.chunks.len();
        let queued_samples = preview
            .chunks
            .iter()
            .map(|chunk| chunk.samples.len())
            .sum::<usize>();
        // No device consumes anything: repeatedly ticking may not request or
        // append another batch while one is blocked on the full output queue.
        for _ in 0..16 {
            preview.tick(&ctx).unwrap();
            assert_one_pending_pcm_batch(&preview);
            assert!(preview.pending.is_none());
            assert_eq!(preview.next_frame, next_frame);
            assert_eq!(preview.chunks.len(), queued_chunks);
            assert_eq!(
                preview
                    .chunks
                    .iter()
                    .map(|chunk| chunk.samples.len())
                    .sum::<usize>(),
                queued_samples
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        let mut actual = Vec::new();
        loop {
            if let Some(output) = &preview.output {
                actual.extend(output.test_take_queued_pcm());
            }
            preview.tick(&ctx).unwrap();
            assert_one_pending_pcm_batch(&preview);
            assert!(
                !preview.audio_resync,
                "consuming the queue must finish this rebuild"
            );
            if preview.warmup.is_none()
                && preview.reached
                && preview.next_frame == target + 1
                && preview.picture.is_none()
                && preview.chunks.is_empty()
            {
                if let Some(output) = &preview.output {
                    actual.extend(output.test_take_queued_pcm());
                }
                break;
            }
            assert!(
                Instant::now() < deadline,
                "draining output did not unblock target decode"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(preview.frame, target);
        assert_eq!(preview.texture.as_ref().unwrap().id(), texture);
        assert!(preview.audio_error.is_none());
        assert_eq!(pcm_bits(&actual), pcm_bits(&oracle[skip..]));
        preview.pause();
        preview.worker.cancel();
    });
}

#[test]
fn autonomous_warmup_respects_backpressure_and_keeps_exact_pcm_without_ui() {
    video_output::test_without_device(|| {
        let ctx = egui::Context::default();
        let bytes = long_prebuffer_bink();
        let target = 80;
        // Reuse the existing deterministic setup; exercise the independent
        // owner, not a manually advanced core, for every step after play.
        let core = paused_pressure_view(bytes.clone(), &ctx, target);
        let rate = core.info.audio_tracks[0].sample_rate;
        let channels = usize::from(core.info.audio_tracks[0].channels);
        let skip = (core.frame_seconds(target) * f64::from(rate)).ceil() as usize * channels;
        let oracle = decoded_through(bytes, VideoFormat::Bink, target);
        let actor = VideoView::from_state(core, &ctx).unwrap();
        actor.state_mut().toggle_playback().unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let state = actor.state();
            assert_one_pending_pcm_batch(&state);
            let full = state.output.as_ref().is_some_and(|output| {
                output.test_queue_usage().0 == video_output::VideoOutput::test_queue_limits().0
            });
            if full && !state.chunks.is_empty() && state.pending.is_none() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "autonomous queue did not reach backpressure"
            );
            drop(state);
            std::thread::sleep(Duration::from_millis(2));
        }
        let blocked = {
            let state = actor.state();
            (
                state.next_frame,
                state.chunks.len(),
                state.chunks.iter().map(|p| p.samples.len()).sum::<usize>(),
            )
        };
        std::thread::sleep(Duration::from_millis(250));
        {
            let state = actor.state();
            assert_one_pending_pcm_batch(&state);
            assert_eq!(
                blocked,
                (
                    state.next_frame,
                    state.chunks.len(),
                    state.chunks.iter().map(|p| p.samples.len()).sum::<usize>()
                )
            );
            assert!(state.pending.is_none());
            assert!(!state.audio_resync);
        }
        let mut actual = Vec::new();
        loop {
            let state = actor.state();
            assert_one_pending_pcm_batch(&state);
            if let Some(output) = &state.output {
                actual.extend(output.test_take_queued_pcm());
            }
            let done = state.warmup.is_none()
                && state.reached
                && state.next_frame > target
                && state.chunks.is_empty();
            drop(state);
            if done {
                break;
            }
            assert!(Instant::now() < deadline, "autonomous warmup did not drain");
            std::thread::sleep(Duration::from_millis(2));
        }
        // The autonomous owner may already have prefetched the next frame.
        // Verify the entire requested warmup suffix before any such lookahead.
        let expected = &oracle[skip..];
        assert!(actual.len() >= expected.len());
        assert_eq!(pcm_bits(&actual[..expected.len()]), pcm_bits(expected));
        actor.pause();
        assert!(actor.take_error().is_none());
    });
}
