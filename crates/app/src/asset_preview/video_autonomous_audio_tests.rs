//! Real codec and production callback with no UI passes or physical device.
use super::*;
use preview::video::{VideoFormat, VideoLimits, VideoSession};

fn fixture() -> (preview::VideoResource, Vec<f32>) {
    let bytes: Arc<[u8]> = Arc::from(vera20k_core::test_fixture::bytes(
        "tests/fixtures/webm/solid_sine.webm",
    ));
    let session = VideoSession::open(
        bytes.clone(),
        VideoFormat::Webm,
        VideoLimits::default(),
        &|| false,
    )
    .unwrap();
    let info = session.info().clone();
    let mut oracle =
        VideoSession::open(bytes, VideoFormat::Webm, VideoLimits::default(), &|| false).unwrap();
    let mut pcm = Vec::new();
    loop {
        let step = oracle
            .step(info.frame_count - 1, VideoAudioMode::Emit, &|| false)
            .unwrap();
        for chunk in step.audio {
            if chunk.track_index == 0 {
                pcm.extend(chunk.samples);
            }
        }
        if step.reached_target {
            break;
        }
    }
    (
        preview::VideoResource {
            name: "autonomous.webm".into(),
            resolved_name: "autonomous.webm".into(),
            source: "real-codec-fixture".into(),
            info,
            session,
            fallback_note: None,
        },
        pcm,
    )
}

fn wait(mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "autonomous audio timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn autonomous_video_audio_is_exact_with_250ms_ui_consumption() {
    let ctx = egui::Context::default();
    ctx.tex_manager().write().take_delta().clear();
    let (resource, expected) = fixture();
    let rate = resource.info.audio_tracks[0].sample_rate as usize;
    let channels = resource.info.audio_tracks[0].channels as usize;
    let frames = resource.info.frame_count;
    let view = VideoView::new(resource, &ctx).unwrap();
    wait(|| {
        let state = view.state();
        state.pending.is_none() && state.upload.is_some()
    });
    let device = {
        let mut state = view.state_mut();
        let device = state.output.as_ref().unwrap().test_device();
        state.play(true);
        device
    };
    // The device consumes continuously. The observing thread deliberately
    // neither runs egui nor polls Browser/transport between 250ms observations.
    let expected_samples = expected.len();
    let consumer = std::thread::spawn(move || {
        let mut device = device;
        let mut actual = Vec::new();
        let started = Instant::now();
        let quantum = (rate / 100).max(1);
        while actual.len() < expected_samples {
            let target_frames =
                (actual.len() / channels + quantum).min(expected_samples / channels);
            let deadline = started + Duration::from_secs_f64(target_frames as f64 / rate as f64);
            if let Some(delay) = deadline.checked_duration_since(Instant::now()) {
                std::thread::sleep(delay);
            }
            let part = device.consume_frames(target_frames - actual.len() / channels);
            assert!(
                !part.is_empty(),
                "callback stopped before its complete PCM tail"
            );
            actual.extend(part);
        }
        (device, actual)
    });
    while !consumer.is_finished() {
        std::thread::sleep(Duration::from_millis(250));
        assert!(view.take_error().is_none());
        let state = view.state();
        assert_eq!(state.texture_uploads, 0);
        assert!(state.texture.is_none());
        let (bytes, packets, limit, packet_limit) = state
            .output
            .as_ref()
            .map(|output| output.smoke_queue_usage())
            .unwrap_or((0, 0, 0, 0));
        assert!(bytes <= limit && packets <= packet_limit);
        assert!((state.seconds() - state.frame_seconds(state.frame)).abs() < 0.3);
    }
    let (mut device, actual) = consumer.join().unwrap();
    assert_eq!(actual.len(), expected.len());
    assert_eq!(
        actual
            .iter()
            .map(|sample| sample.to_bits())
            .collect::<Vec<_>>(),
        expected
            .iter()
            .map(|sample| sample.to_bits())
            .collect::<Vec<_>>(),
        "autonomous scheduling must not drop, duplicate or relabel PCM"
    );
    wait(|| {
        let state = view.state();
        state.next_frame == frames && state.pending.is_none() && state.picture.is_none()
    });
    assert!(
        device.consume_frames(1).is_empty(),
        "the callback must acknowledge real EOF"
    );
    wait(|| !view.state().playing);
    let state = view.state();
    assert!(state.audio_eof);
    assert_eq!(state.frame, frames - 1);
    assert_eq!(state.texture_uploads, 0);
    assert!(state.upload.is_some());
    let mut delta = ctx.tex_manager().write().take_delta();
    let no_uploads = delta.set.is_empty();
    let no_frees = delta.free.is_empty();
    delta.clear();
    assert!(no_uploads);
    assert!(no_frees);
}
