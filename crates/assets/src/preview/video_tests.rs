use super::*;
use std::cell::Cell;
use vera20k_core::{assets::mix_archive::MixArchive, test_fixture};

fn set_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

// BIKk constant-plane packets use the production decode_plane fill branch.
fn solid_packet(y: u8) -> Vec<u8> {
    let mut bytes = 0u32.to_le_bytes().to_vec();
    for color in [y, 128, 128] {
        bytes.extend_from_slice(&(1u32 | (u32::from(color) << 1)).to_le_bytes());
    }
    bytes
}

fn oracle(index: usize) -> Vec<u8> {
    let corpus = test_fixture::json("tools/bink_audio_oracle.json");
    test_fixture::unhex(corpus["synthetic"][index]["bik_hex"].as_str().unwrap())
}

fn bink(video: &[Vec<u8>], sound: Option<usize>, tracks: usize) -> Vec<u8> {
    let source = sound.map(oracle);
    let parsed = source
        .as_ref()
        .map(|data| BinkFile::parse(Arc::from(data.as_slice())).unwrap());
    let packet = parsed
        .as_ref()
        .map(|file| file.audio_packets(0).unwrap()[0].bytes.to_vec());
    let mut bytes = vec![0; 48 + 12 * tracks + 4 * video.len()];
    bytes[..4].copy_from_slice(b"BIKk");
    set_u32(&mut bytes, 8, video.len() as u32);
    set_u32(&mut bytes, 20, 16);
    set_u32(&mut bytes, 24, 16);
    set_u32(&mut bytes, 28, 30);
    set_u32(&mut bytes, 32, 1);
    set_u32(&mut bytes, 40, tracks as u32);
    for track in 0..tracks {
        let descriptor = source
            .as_ref()
            .map(|data| &data[48..52])
            .unwrap_or(&[0x11, 0x2b, 0, 0]);
        bytes[48 + 4 * tracks + 4 * track..52 + 4 * tracks + 4 * track].copy_from_slice(descriptor);
    }
    let mut largest = 0;
    for (index, picture) in video.iter().enumerate() {
        let offset = bytes.len();
        set_u32(&mut bytes, 48 + 12 * tracks + index * 4, offset as u32 | 1);
        for _ in 0..tracks {
            let audio = packet.as_deref().unwrap_or(&[]);
            bytes.extend_from_slice(&(audio.len() as u32).to_le_bytes());
            bytes.extend_from_slice(audio);
        }
        bytes.extend_from_slice(picture);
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

fn silent(frames: usize) -> Vec<u8> {
    bink(
        &(0..frames)
            .map(|i| solid_packet(32 + i as u8))
            .collect::<Vec<_>>(),
        None,
        0,
    )
}

fn open(bytes: Vec<u8>, limits: VideoLimits) -> VideoSession {
    VideoSession::open(bytes.into(), VideoFormat::Bink, limits, &|| false).unwrap()
}

fn open_error(bytes: Vec<u8>, format: VideoFormat, limits: VideoLimits, expected: &str) {
    let error = VideoSession::open(bytes.into(), format, limits, &|| false)
        .err()
        .unwrap();
    assert!(error.to_string().contains(expected), "{error:#}");
}

fn finish(session: &mut VideoSession, target: usize, mode: VideoAudioMode) -> VideoStep {
    for _ in 0..1000 {
        let step = session.step(target, mode, &|| false).unwrap();
        assert!(step.packets_decoded <= session.limits.max_step_packets);
        if step.reached_target {
            return step;
        }
        assert!(step.packets_decoded > 0, "step must make progress");
    }
    panic!("bounded test replay did not finish");
}

#[test]
fn silent_bink_decodes_target_without_pcm_and_preserves_clock() {
    let mut session = open(silent(3), VideoLimits::default());
    assert_eq!(session.info().frame_count, 3);
    assert!(session.info().audio_tracks.is_empty());
    let step = finish(&mut session, 2, VideoAudioMode::Emit);
    let frame = step.frame.unwrap();
    assert_eq!(frame.index, 2);
    assert_eq!(frame.pts_ns, 66_666_666);
    assert_eq!(frame.rgba.len(), 16 * 16 * 4);
    assert_eq!(&frame.rgba[..4], &[34, 34, 34, 255]);
    assert!(step.audio.is_empty());
    assert_eq!(session.info().frame_time_ns(3).unwrap(), 100_000_000);
    assert!(session.info().frame_time_ns(4).is_err());
    assert_eq!(session.info().frame_at_ns(100_000_000), 2);
    assert_eq!(session.info().frame_at_ns(33_333_334), 1);
}

#[test]
fn bounded_seek_advances_one_packet_per_call_and_rewinds_deterministically() {
    let limits = VideoLimits {
        max_step_packets: 1,
        ..VideoLimits::default()
    };
    let mut session = open(silent(5), limits);
    for next in 1..5 {
        let progress = session.step(4, VideoAudioMode::Discard, &|| false).unwrap();
        assert_eq!(progress.next_frame, next);
        assert!(!progress.reached_target);
        assert!(progress.frame.is_none());
    }
    let final_step = session.step(4, VideoAudioMode::Discard, &|| false).unwrap();
    assert!(final_step.reached_target);
    assert!(final_step.frame.is_some());
    let repeat = session.step(4, VideoAudioMode::Emit, &|| false).unwrap();
    assert_eq!(repeat.packets_decoded, 0);
    assert!(repeat.frame.is_none());
    let back = session.step(0, VideoAudioMode::Discard, &|| false).unwrap();
    assert!(back.reset);
    assert_eq!(back.generation, 1);
    assert_eq!(&back.frame.unwrap().rgba[..4], &[32, 32, 32, 255]);
    session.rewind();
    let rewound = session.step(0, VideoAudioMode::Discard, &|| false).unwrap();
    assert!(rewound.reset);
    assert_eq!(rewound.generation, 2);
}

#[test]
fn all_four_bink_audio_variants_match_core_packet_pcm() {
    for index in 0..4 {
        let data = bink(&[solid_packet(40)], Some(index), 1);
        let file = BinkFile::parse(Arc::from(data.as_slice())).unwrap();
        let mut decoder = BinkAudioDecoder::new(file.header.audio_tracks[0]).unwrap();
        let reference = decoder
            .decode_packet(file.audio_packets(0).unwrap()[0].bytes)
            .unwrap();
        let mut session = open(data, VideoLimits::default());
        let step = finish(&mut session, 0, VideoAudioMode::Emit);
        assert_eq!(step.audio.len(), 1);
        let chunk = &step.audio[0];
        assert_eq!(chunk.samples, reference);
        assert_eq!(chunk.sample_rate, 11_025);
        assert_eq!(chunk.channels, decoder.channels());
        assert_eq!(chunk.start_sample_frame, 0);
        assert_eq!(chunk.pts_ns, 0);
        assert_eq!(chunk.source_time_ns, None);
        assert!(
            session
                .step(0, VideoAudioMode::Emit, &|| false)
                .unwrap()
                .audio
                .is_empty()
        );
    }
}

#[test]
fn discarded_audio_preserves_sample_clock_without_duplicate_output() {
    let mut session = open(
        bink(&[solid_packet(32), solid_packet(33)], Some(0), 1),
        VideoLimits::default(),
    );
    let discarded = finish(&mut session, 0, VideoAudioMode::Discard);
    assert!(discarded.audio.is_empty());
    let emitted = finish(&mut session, 1, VideoAudioMode::Emit);
    assert_eq!(emitted.audio[0].start_sample_frame, 1440);
    assert_eq!(emitted.audio[0].pts_ns, 1440 * 1_000_000_000 / 11_025);
    assert_eq!(emitted.audio[0].packet_index, 1);
}

#[test]
fn per_step_pcm_work_is_bounded_even_when_discarding() {
    let limits = VideoLimits {
        max_packet_pcm_bytes: 5760,
        max_step_pcm_bytes: 5760,
        ..VideoLimits::default()
    };
    let mut session = open(bink(&[solid_packet(32)], Some(0), 2), limits);
    let first = session.step(0, VideoAudioMode::Discard, &|| false).unwrap();
    assert_eq!(first.packets_decoded, 1);
    assert_eq!(first.next_frame, 0);
    assert!(first.audio.is_empty());
    let second = session.step(0, VideoAudioMode::Emit, &|| false).unwrap();
    assert!(second.reached_target);
    assert_eq!(second.audio.len(), 1);
    assert_eq!(second.audio[0].track_index, 1);
}

#[test]
fn empty_bink_audio_slots_are_legal_silence() {
    let mut session = open(bink(&[solid_packet(64)], None, 2), VideoLimits::default());
    let step = finish(&mut session, 0, VideoAudioMode::Emit);
    assert!(step.audio.is_empty());
    assert_eq!(step.packets_decoded, 1);
}

#[test]
fn damaged_later_video_is_lazy_and_failure_replays_earlier_frame() {
    let mut session = open(
        bink(&[solid_packet(32), vec![0, 0]], None, 0),
        VideoLimits::default(),
    );
    assert!(
        finish(&mut session, 0, VideoAudioMode::Emit)
            .frame
            .is_some()
    );
    assert!(session.step(1, VideoAudioMode::Emit, &|| false).is_err());
    let recovered = finish(&mut session, 0, VideoAudioMode::Emit);
    assert!(recovered.reset);
    assert_eq!(recovered.generation, 1);
    assert_eq!(&recovered.frame.unwrap().rgba[..4], &[32, 32, 32, 255]);
}

#[test]
fn pcm_declaration_bomb_and_incomplete_channel_tail_fail_before_decode() {
    for (declared, message) in [(u32::MAX - 3, "PCM limit"), (3, "incomplete")] {
        let mut data = bink(&[solid_packet(32)], Some(0), 1);
        let file = BinkFile::parse(Arc::from(data.as_slice())).unwrap();
        let at = file.frame_index[0].offset as usize + 4;
        set_u32(&mut data, at, declared);
        let mut session = open(data, VideoLimits::default());
        let error = session
            .step(0, VideoAudioMode::Emit, &|| false)
            .unwrap_err();
        assert!(error.to_string().contains(message), "{error:#}");
        assert!(session.needs_reset);
    }
}

#[test]
fn cancellation_at_open_and_during_step_is_recoverable() {
    assert!(
        VideoSession::open(
            silent(2).into(),
            VideoFormat::Bink,
            VideoLimits::default(),
            &|| true
        )
        .is_err()
    );
    let mut session = open(silent(3), VideoLimits::default());
    let checks = Cell::new(0);
    let cancelled = || {
        checks.set(checks.get() + 1);
        checks.get() >= 5
    };
    assert!(
        session
            .step(2, VideoAudioMode::Discard, &cancelled)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    let resumed = finish(&mut session, 0, VideoAudioMode::Discard);
    assert!(resumed.reset);
    assert_eq!(resumed.generation, 1);
}

#[test]
fn cancellation_between_audio_tracks_rewinds_partial_output() {
    let data = bink(&[solid_packet(32)], Some(0), 2);
    let mut session = open(
        data,
        VideoLimits {
            max_step_packets: 1,
            ..VideoLimits::default()
        },
    );
    let first = session.step(0, VideoAudioMode::Emit, &|| false).unwrap();
    assert_eq!(first.audio[0].track_index, 0);
    assert!(session.step(0, VideoAudioMode::Emit, &|| true).is_err());
    let resumed = session.step(0, VideoAudioMode::Emit, &|| false).unwrap();
    assert!(resumed.reset);
    assert_eq!(resumed.audio[0].track_index, 0);
    assert_eq!(resumed.audio[0].start_sample_frame, 0);
}

#[test]
fn invalid_target_preserves_session_position() {
    let mut session = open(silent(1), VideoLimits::default());
    assert!(session.step(1, VideoAudioMode::Discard, &|| false).is_err());
    assert_eq!(session.next_frame(), 0);
    assert!(!session.needs_reset);
    assert!(
        finish(&mut session, 0, VideoAudioMode::Discard)
            .frame
            .is_some()
    );
}

#[test]
fn bink_preflight_rejects_input_dimensions_frames_tracks_and_packet_limits() {
    let data = silent(2);
    open_error(
        data.clone(),
        VideoFormat::Bink,
        VideoLimits {
            max_input_bytes: data.len() - 1,
            ..VideoLimits::default()
        },
        "input byte limit",
    );
    open_error(
        data.clone(),
        VideoFormat::Bink,
        VideoLimits {
            max_width: 15,
            ..VideoLimits::default()
        },
        "dimension limit",
    );
    open_error(
        data.clone(),
        VideoFormat::Bink,
        VideoLimits {
            max_pixels: 255,
            ..VideoLimits::default()
        },
        "pixel limit",
    );
    open_error(
        data.clone(),
        VideoFormat::Bink,
        VideoLimits {
            max_frames: 1,
            ..VideoLimits::default()
        },
        "frame count limit",
    );
    open_error(
        data,
        VideoFormat::Bink,
        VideoLimits {
            max_packet_bytes: 15,
            ..VideoLimits::default()
        },
        "packet byte limit",
    );
    open_error(
        bink(&[solid_packet(32)], None, 2),
        VideoFormat::Bink,
        VideoLimits {
            max_audio_tracks: 1,
            ..VideoLimits::default()
        },
        "audio track limit",
    );
}

#[test]
fn working_budget_accepts_exact_boundary_and_rejects_one_less() {
    let data = silent(1);
    let working = open(data.clone(), VideoLimits::default())
        .info()
        .reserved_working_bytes;
    open(
        data.clone(),
        VideoLimits {
            max_working_bytes: working,
            ..VideoLimits::default()
        },
    );
    open_error(
        data,
        VideoFormat::Bink,
        VideoLimits {
            max_working_bytes: working - 1,
            ..VideoLimits::default()
        },
        "working byte limit",
    );
}

#[test]
fn progress_limits_and_budget_overflow_are_rejected() {
    open_error(
        silent(1),
        VideoFormat::Bink,
        VideoLimits {
            max_step_packets: 0,
            ..VideoLimits::default()
        },
        "must be positive",
    );
    open_error(
        silent(1),
        VideoFormat::Bink,
        VideoLimits {
            max_step_pcm_bytes: 1,
            ..VideoLimits::default()
        },
        "cannot make progress",
    );
    open_error(
        silent(1),
        VideoFormat::Bink,
        VideoLimits {
            max_step_packets: usize::MAX,
            ..VideoLimits::default()
        },
        "overflow",
    );
}

#[test]
fn damaged_bink_audio_tail_fails_without_publishing_a_partial_batch() {
    let mut data = bink(&[solid_packet(32)], Some(0), 1);
    let file = BinkFile::parse(Arc::from(data.as_slice())).unwrap();
    let start = file.frame_index[0].offset as usize;
    let size = file.audio_packets(0).unwrap()[0].bytes.len();
    data.drain(start + 8..start + 4 + size);
    set_u32(&mut data, start, 4);
    let length = data.len();
    set_u32(&mut data, 4, length as u32 - 8);
    set_u32(&mut data, 12, (length - start) as u32);
    let mut session = open(data, VideoLimits::default());
    assert!(session.step(0, VideoAudioMode::Emit, &|| false).is_err());
    assert!(session.needs_reset);
}

fn test_plane(range: ColorRange) -> BinkFrame {
    BinkFrame {
        width: 3,
        height: 3,
        color_range: range,
        y: vec![16, 64, 235, 247, 32, 128, 200, 247, 64, 180, 255].into_boxed_slice(),
        stride_y: 4,
        u: vec![16, 240, 247, 64, 192].into_boxed_slice(),
        stride_uv: 3,
        v: vec![240, 16, 247, 192, 64].into_boxed_slice(),
    }
}

// Independently indexed reference of locked render/bink_movie.rs conversion.
fn production_rgb(y: u8, u: u8, v: u8, range: ColorRange) -> [u8; 4] {
    let y = i32::from(y);
    let u = i32::from(u) - 128;
    let v = i32::from(v) - 128;
    let clamp = |value: i32| value.clamp(0, 255) as u8;
    match range {
        ColorRange::Mpeg => [
            clamp(((y - 16) * 298 + v * 409 + 128) >> 8),
            clamp(((y - 16) * 298 - u * 100 - v * 208 + 128) >> 8),
            clamp(((y - 16) * 298 + u * 516 + 128) >> 8),
            255,
        ],
        ColorRange::Jpeg => [
            clamp(y + ((v * 359 + 128) >> 8)),
            clamp(y + ((u * -88 - v * 183 + 128) >> 8)),
            clamp(y + ((u * 454 + 128) >> 8)),
            255,
        ],
    }
}

#[test]
fn odd_yuv_strides_skip_padding_and_match_both_production_ranges() {
    for range in [ColorRange::Mpeg, ColorRange::Jpeg] {
        let frame = test_plane(range);
        let rgba = frame_rgba(&frame, &|| false).unwrap();
        assert_eq!(rgba.len(), 36);
        for row in 0..3 {
            for col in 0..3 {
                let expected = production_rgb(
                    frame.y[row * 4 + col],
                    frame.u[row / 2 * 3 + col / 2],
                    frame.v[row / 2 * 3 + col / 2],
                    range,
                );
                assert_eq!(
                    &rgba[(row * 3 + col) * 4..(row * 3 + col + 1) * 4],
                    &expected
                );
            }
        }
    }
}

#[test]
fn range_formula_matches_production_at_extremes_and_midpoints() {
    for range in [ColorRange::Mpeg, ColorRange::Jpeg] {
        for y in [0, 16, 64, 128, 235, 255] {
            for u in [0, 16, 128, 240, 255] {
                for v in [0, 16, 128, 240, 255] {
                    let frame = BinkFrame {
                        width: 1,
                        height: 1,
                        color_range: range,
                        y: vec![y].into_boxed_slice(),
                        stride_y: 1,
                        u: vec![u].into_boxed_slice(),
                        v: vec![v].into_boxed_slice(),
                        stride_uv: 1,
                    };
                    assert_eq!(
                        frame_rgba(&frame, &|| false).unwrap(),
                        production_rgb(y, u, v, range)
                    );
                }
            }
        }
    }
}

#[test]
fn yuv_rejects_short_stride_and_planes_and_cancels_each_row() {
    let mut frame = test_plane(ColorRange::Mpeg);
    frame.stride_y = 2;
    assert!(
        frame_rgba(&frame, &|| false)
            .unwrap_err()
            .to_string()
            .contains("stride")
    );
    frame.stride_y = 4;
    frame.u = vec![0; 4].into_boxed_slice();
    assert!(
        frame_rgba(&frame, &|| false)
            .unwrap_err()
            .to_string()
            .contains("plane")
    );
    let frame = test_plane(ColorRange::Mpeg);
    let checks = Cell::new(0);
    let cancel = || {
        checks.set(checks.get() + 1);
        checks.get() == 3
    };
    assert!(
        frame_rgba(&frame, &cancel)
            .unwrap_err()
            .to_string()
            .contains("cancelled")
    );
    assert_eq!(checks.get(), 3);
}

fn element_bytes(id: &[u8], body: &[u8]) -> Vec<u8> {
    assert!(body.len() < 16_383);
    let mut result = id.to_vec();
    if body.len() < 127 {
        result.push(body.len() as u8 | 0x80);
    } else {
        result.extend_from_slice(&((body.len() as u16) | 0x4000).to_be_bytes());
    }
    result.extend_from_slice(body);
    result
}

fn scan_fixture(tracks: usize, blocks: usize, unknown_cluster: bool) -> Vec<u8> {
    let mut entries = Vec::new();
    for i in 0..tracks {
        let mut entry = element_bytes(&[0x83], &[if i == 0 { 1 } else { 2 }]);
        entry.extend(element_bytes(
            &[0x86],
            if i == 0 { b"V_AV1" } else { b"A_OPUS" },
        ));
        let mut picture = element_bytes(&[0xb0], &[16]);
        picture.extend(element_bytes(&[0xba], &[16]));
        entry.extend(element_bytes(&[0xe0], &picture));
        entries.extend(element_bytes(&[0xae], &entry));
    }
    let mut segment = element_bytes(&[0x16, 0x54, 0xae, 0x6b], &entries);
    let mut cluster = Vec::new();
    for _ in 0..blocks {
        cluster.extend(element_bytes(&[0xa3], &[0x81, 0, 0, 0, 1, 2, 3]));
    }
    if unknown_cluster {
        segment.extend_from_slice(&[0x1f, 0x43, 0xb6, 0x75, 0xff]);
        segment.extend(cluster);
        // Forces the unknown cluster terminator path.
        segment.extend(element_bytes(&[0x15, 0x49, 0xa9, 0x66], &[]));
    } else {
        segment.extend(element_bytes(&[0x1f, 0x43, 0xb6, 0x75], &cluster));
    }
    let mut result = element_bytes(&[0x1a, 0x45, 0xdf, 0xa3], &[]);
    result.extend(element_bytes(&[0x18, 0x53, 0x80, 0x67], &segment));
    result
}

#[test]
fn allocation_free_webm_guard_bounds_all_tracks_blocks_packets_and_elements() {
    let bytes = scan_fixture(3, 4, false);
    let defaults = VideoLimits::default();
    let scan = WebmScan::run(&bytes, &defaults, &|| false).unwrap();
    assert_eq!((scan.tracks, scan.audio_tracks, scan.blocks), (3, 2, 4));
    for limits in [
        VideoLimits {
            max_tracks: 2,
            ..defaults
        },
        VideoLimits {
            max_audio_tracks: 1,
            ..defaults
        },
        VideoLimits {
            max_blocks: 3,
            ..defaults
        },
        VideoLimits {
            max_packet_bytes: 2,
            ..defaults
        },
        VideoLimits {
            max_elements: 1,
            ..defaults
        },
        VideoLimits {
            max_width: 15,
            ..defaults
        },
    ] {
        assert!(WebmScan::run(&bytes, &limits, &|| false).is_err());
    }
    let checks = Cell::new(0);
    assert!(
        WebmScan::run(&bytes, &defaults, &|| {
            checks.set(checks.get() + 1);
            checks.get() > 3
        })
        .is_err()
    );
}

#[test]
fn unknown_size_cluster_terminates_at_next_segment_child() {
    let scan = WebmScan::run(&scan_fixture(1, 2, true), &VideoLimits::default(), &|| {
        false
    })
    .unwrap();
    assert_eq!(scan.blocks, 2);
    assert_eq!(scan.video, Some((16, 16)));
}

#[test]
fn malformed_ebml_is_rejected_without_allocation() {
    for bytes in [
        vec![0],
        vec![0x1a],
        vec![0x81, 0x8f, 0],
        vec![0x18, 0x53, 0x80, 0x67, 0x81, 0x00],
    ] {
        assert!(WebmScan::run(&bytes, &VideoLimits::default(), &|| false).is_err());
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn webm(limits: VideoLimits) -> VideoSession {
    VideoSession::open(
        Arc::from(test_fixture::bytes("tests/fixtures/webm/solid_sine.webm")),
        VideoFormat::Webm,
        limits,
        &|| false,
    )
    .unwrap()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn real_webm_fixture_streams_frames_and_opus_preskip_in_bounded_steps() {
    let mut session = webm(VideoLimits {
        max_step_packets: 1,
        ..VideoLimits::default()
    });
    assert_eq!(
        (
            session.info().width,
            session.info().height,
            session.info().frame_count
        ),
        (32, 16, 10)
    );
    assert!(session.info().codec_workspace_is_estimated);
    let mut chunks = Vec::new();
    for target in 0..10 {
        loop {
            let step = session
                .step(target, VideoAudioMode::Emit, &|| false)
                .unwrap();
            assert_eq!(step.packets_decoded, 1);
            chunks.extend(step.audio);
            if step.reached_target {
                assert_eq!(step.frame.unwrap().index, target);
                break;
            }
        }
    }
    assert_eq!(chunks.len(), 34);
    assert_eq!(chunks[0].samples.len(), (960 - 312) * 2);
    assert_eq!(chunks[0].source_time_ns, Some(0));
    assert_eq!(chunks[1].source_time_ns, Some(21_000_000));
    assert_eq!(chunks[1].start_sample_frame, 648);
    assert_eq!(chunks[1].pts_ns, 13_500_000);
    assert_eq!(
        chunks.iter().map(|c| c.samples.len()).sum::<usize>(),
        (34 * 960 - 312) * 2
    );
    let replay = finish(&mut session, 0, VideoAudioMode::Discard);
    assert_eq!(replay.generation, 1);
    assert!(replay.audio.is_empty());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn real_webm_damaged_later_packet_is_lazy_and_rewind_recovers() {
    let mut bytes: Arc<[u8]> =
        Arc::from(test_fixture::bytes("tests/fixtures/webm/solid_sine.webm"));
    let movie = WebmMovie::parse(bytes.clone()).unwrap();
    let packet = movie.video_packet(9).unwrap();
    let start = packet.as_ptr() as usize - bytes.as_ptr() as usize;
    let end = start + packet.len();
    Arc::make_mut(&mut bytes)[start..end].fill(0);
    let mut session =
        VideoSession::open(bytes, VideoFormat::Webm, VideoLimits::default(), &|| false).unwrap();
    finish(&mut session, 0, VideoAudioMode::Discard);
    let mut failed = false;
    for _ in 0..100 {
        match session.step(9, VideoAudioMode::Discard, &|| false) {
            Err(_) => {
                failed = true;
                break;
            }
            Ok(step) => assert!(!step.reached_target),
        }
    }
    assert!(failed);
    assert!(finish(&mut session, 0, VideoAudioMode::Discard).reset);
}

#[test]
fn real_webm_preflight_refuses_oversized_packet_before_codec_allocation() {
    open_error(
        test_fixture::bytes("tests/fixtures/webm/solid_sine.webm").to_vec(),
        VideoFormat::Webm,
        VideoLimits {
            max_packet_bytes: 1,
            ..VideoLimits::default()
        },
        "packet byte limit",
    );
}

#[test]
#[ignore = "opt-in retail archive at RA2_VIDEO_MIX or D:/rc2/yl/movies01.mix"]
fn retail_bink_archive_streams_first_three_frames() {
    // Archive mapping/copy belongs to fixture setup, outside the session ledger.
    let path = std::env::var_os("RA2_VIDEO_MIX")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "D:/rc2/yl/movies01.mix".into());
    let archive = MixArchive::load(&path).unwrap();
    let bytes: Arc<[u8]> = Arc::from(archive.get_by_name("A00_F00E.BIK").unwrap());
    let mut session =
        VideoSession::open(bytes, VideoFormat::Bink, VideoLimits::default(), &|| false).unwrap();
    for target in 0..3 {
        assert!(
            finish(&mut session, target, VideoAudioMode::Emit)
                .frame
                .is_some()
        );
    }
}
