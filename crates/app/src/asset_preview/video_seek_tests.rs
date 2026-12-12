//! Audio packets may cover time beyond the video frame carrying them.
use super::*;
use preview::video::{VideoFormat, VideoLimits, VideoSession};
use vera20k_core::{assets::bink_file::BinkFile, test_fixture};

fn set_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn overlapping_bink() -> Vec<u8> {
    let oracle = test_fixture::json("tools/bink_audio_oracle.json");
    let source = test_fixture::unhex(oracle["synthetic"][0]["bik_hex"].as_str().unwrap());
    let file = BinkFile::parse(Arc::from(source.as_slice())).unwrap();
    let audio = file.audio_packets(0).unwrap()[0].bytes.to_vec();
    let frames = 12;
    let mut bytes = vec![0; 60 + 4 * frames];
    bytes[..4].copy_from_slice(b"BIKk");
    set_u32(&mut bytes, 8, frames as u32);
    set_u32(&mut bytes, 20, 16);
    set_u32(&mut bytes, 24, 16);
    // The decoded audio packet spans more than one video frame, like the
    // initial buffered packet in the installed EA_WWLOGO.BIK.
    set_u32(&mut bytes, 28, 60);
    set_u32(&mut bytes, 32, 1);
    set_u32(&mut bytes, 40, 1);
    bytes[52..56].copy_from_slice(&source[48..52]);
    let mut largest = 0;
    for index in 0..frames {
        let offset = bytes.len();
        set_u32(&mut bytes, 60 + 4 * index, offset as u32 | 1);
        bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&audio);
        bytes.extend_from_slice(&0u32.to_le_bytes());
        for color in [32 + index as u32, 128, 128] {
            bytes.extend_from_slice(&(1u32 | (color << 1)).to_le_bytes());
        }
        if !bytes.len().is_multiple_of(2) {
            bytes.push(0);
        }
        largest = largest.max(bytes.len() - offset);
    }
    let length = bytes.len();
    set_u32(&mut bytes, 4, length as u32 - 8);
    set_u32(&mut bytes, 12, largest as u32);
    bytes
}

fn view(bytes: Arc<[u8]>, format: VideoFormat, ctx: &egui::Context) -> VideoState {
    let session = VideoSession::open(bytes, format, VideoLimits::default(), &|| false).unwrap();
    VideoState::new(
        preview::VideoResource {
            name: "seek-fixture".into(),
            resolved_name: "seek-fixture".into(),
            source: "authored seek regression".into(),
            info: session.info().clone(),
            session,
            fallback_note: None,
        },
        ctx,
    )
    .unwrap()
}

fn settle(view: &mut VideoState, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        view.tick(ctx).unwrap();
        if view.pending.is_none() && view.texture.is_some() {
            return;
        }
        assert!(Instant::now() < deadline, "seek decode timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn assert_seek_audio_starts_at_target(mut view: VideoState, ctx: &egui::Context, frames: &[usize]) {
    settle(&mut view, ctx);
    let rate = view.info.audio_tracks[0].sample_rate;
    for &frame in frames {
        view.seek(frame).unwrap();
        settle(&mut view, ctx);
        let output = view
            .output
            .as_ref()
            .expect("seek retained no overlapping PCM")
            .status();
        let expected = (view.frame_seconds(frame) * f64::from(rate)).ceil() / f64::from(rate);
        assert!(
            (output.seconds - expected).abs() <= 1e-9,
            "frame {frame}: first queued PCM starts {} but requested {expected}",
            output.seconds
        );
        assert!(output.pending_seconds > 0.);
        assert!(
            !output.ready,
            "paused seek must not open physical audio hardware"
        );
        assert!(!view.playing);
        assert!(!view.audio_resync);
        assert_eq!(view.frame, frame);
    }
}

#[test]
fn bink_seek_retains_audio_carried_by_preceding_video_frames() {
    let ctx = egui::Context::default();
    let view = view(overlapping_bink().into(), VideoFormat::Bink, &ctx);
    assert_seek_audio_starts_at_target(view, &ctx, &[1, 6, 2, 10, 0]);
}

#[test]
fn webm_seek_retains_opus_packet_tail_crossing_the_target() {
    let ctx = egui::Context::default();
    let view = view(
        Arc::from(test_fixture::bytes("tests/fixtures/webm/solid_sine.webm")),
        VideoFormat::Webm,
        &ctx,
    );
    assert_seek_audio_starts_at_target(view, &ctx, &[1, 8, 2, 6, 0]);
}

#[path = "video_seek_backpressure_tests.rs"]
mod backpressure_tests;
