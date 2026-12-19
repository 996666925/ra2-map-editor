use super::*;
use crate::{preview::video::VideoStep, test_support::Fixture};
use std::fs;
use vera20k_core::{
    assets::{bink_file::BinkFile, mix_hash::mix_hash, webm_file::WebmMovie},
    test_fixture,
};

fn backend(fixture: &Fixture, limits: PreviewLimits) -> Backend {
    Backend::open(
        &PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        },
        limits,
        &|| false,
    )
    .unwrap()
}

fn set_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn solid_packet(y: u8) -> Vec<u8> {
    let mut bytes = 0u32.to_le_bytes().to_vec();
    for color in [y, 128, 128] {
        bytes.extend_from_slice(&(1 | (u32::from(color) << 1)).to_le_bytes());
    }
    bytes
}

// Same production BIKk constant-plane branch as the CPU session fixtures.
// Optional audio comes from the pinned production Bink audio oracle.
fn bink(pictures: &[Vec<u8>], tracks: usize) -> Vec<u8> {
    let sound = (tracks > 0).then(|| {
        let corpus = test_fixture::json("tools/bink_audio_oracle.json");
        test_fixture::unhex(corpus["synthetic"][0]["bik_hex"].as_str().unwrap())
    });
    let sound_file = sound
        .as_ref()
        .map(|data| BinkFile::parse(Arc::from(data.as_slice())).unwrap());
    let audio = sound_file
        .as_ref()
        .map(|file| file.audio_packets(0).unwrap()[0].bytes.to_vec());
    let mut bytes = vec![0; 48 + 12 * tracks + 4 * pictures.len()];
    bytes[..4].copy_from_slice(b"BIKk");
    set_u32(&mut bytes, 8, pictures.len() as u32);
    set_u32(&mut bytes, 20, 16);
    set_u32(&mut bytes, 24, 16);
    set_u32(&mut bytes, 28, 30);
    set_u32(&mut bytes, 32, 1);
    set_u32(&mut bytes, 40, tracks as u32);
    if let Some(sound) = &sound {
        for track in 0..tracks {
            bytes[48 + 4 * tracks + 4 * track..52 + 4 * tracks + 4 * track]
                .copy_from_slice(&sound[48..52]);
        }
    }
    let mut largest = 0;
    for (index, picture) in pictures.iter().enumerate() {
        let offset = bytes.len();
        set_u32(&mut bytes, 48 + 12 * tracks + 4 * index, offset as u32 | 1);
        for _ in 0..tracks {
            let audio = audio.as_deref().unwrap();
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

fn silent() -> Vec<u8> {
    bink(&[solid_packet(40), solid_packet(41)], 0)
}

fn webm() -> &'static [u8] {
    test_fixture::bytes("tests/fixtures/webm/solid_sine.webm")
}

fn broken_first_webm_picture() -> Vec<u8> {
    let bytes: Arc<[u8]> = Arc::from(webm());
    let movie = WebmMovie::parse(bytes.clone()).unwrap();
    let packet = movie.video_packet(0).unwrap();
    let start = packet.as_ptr() as usize - bytes.as_ptr() as usize;
    let mut damaged = bytes.to_vec();
    damaged[start..start + packet.len()].fill(0xff);
    assert!(WebmMovie::parse(Arc::from(damaged.as_slice())).is_ok());
    damaged
}

fn first_worker_step(resource: &mut VideoResource) -> VideoStep {
    for _ in 0..FIRST_FRAME_PROBE_STEPS {
        let step = resource
            .session
            .step(0, VideoAudioMode::Emit, &|| false)
            .unwrap();
        if step.reached_target {
            return step;
        }
    }
    panic!("fixture first frame did not complete");
}

fn mix(fixture: &Fixture, name: &str, bytes: &[u8]) {
    let mut archive = Vec::new();
    archive.extend(1u16.to_le_bytes());
    archive.extend((bytes.len() as u32).to_le_bytes());
    archive.extend(mix_hash(name).to_le_bytes());
    archive.extend(0u32.to_le_bytes());
    archive.extend((bytes.len() as u32).to_le_bytes());
    archive.extend_from_slice(bytes);
    fs::write(fixture.0.join("ra2md.mix"), archive).unwrap();
}

#[test]
fn silent_bik_is_probed_then_rewound_for_worker_zero() {
    let fixture = Fixture::with_startup_archives();
    let bytes = silent();
    fs::write(fixture.0.join("clip.bik"), &bytes).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut resource = backend.open_video("  clip.bik  ", &|| false).unwrap();
    assert_eq!(resource.name, "clip.bik");
    assert_eq!(resource.resolved_name, "clip.bik");
    assert!(resource.source.starts_with("loose:"));
    assert_eq!(resource.info.format, VideoFormat::Bink);
    assert_eq!(resource.info.frame_count, 2);
    assert!(resource.info.audio_tracks.is_empty());
    assert!(resource.fallback_note.is_none());
    assert_eq!(resource.session.next_frame(), 1); // rewind is deliberately deferred
    let step = first_worker_step(&mut resource);
    assert!(step.reset);
    assert_eq!(step.generation, 1);
    let picture = step.frame.unwrap();
    assert_eq!(picture.index, 0);
    assert_eq!(picture.pts_ns, 0);
    assert_eq!(&picture.rgba[..4], &[40, 40, 40, 255]);
    assert_eq!(backend.retained.len(), 1);
    assert_eq!(backend.retained["clip.bik"], bytes.len());
    assert!(
        resource.info.reserved_working_bytes + bytes.len()
            <= VideoLimits::default().max_working_bytes
    );
}

#[test]
fn valid_webm_replaces_case_insensitive_bik_without_reading_original() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    fs::write(fixture.0.join("clip.bik"), b"bad original").unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut resource = backend.open_video("CLIP.BIK", &|| false).unwrap();
    assert_eq!(resource.name, "CLIP.BIK");
    assert_eq!(resource.resolved_name, "CLIP.webm");
    assert_eq!(resource.info.format, VideoFormat::Webm);
    assert_eq!(resource.info.frame_count, 10);
    assert_eq!(resource.info.audio_tracks.len(), 1);
    assert!(resource.fallback_note.is_none());
    assert_eq!(backend.retained.len(), 1);
    assert_eq!(backend.retained["clip.webm"], webm().len());
    let step = first_worker_step(&mut resource);
    assert!(step.reset);
    assert_eq!(step.generation, 1);
    assert_eq!(step.frame.unwrap().rgba.len(), 32 * 16 * 4);
    assert!(!step.audio.is_empty()); // probe PCM was discarded, rewind restores it
    assert_eq!(step.audio[0].start_sample_frame, 0);
}

#[test]
fn replacement_can_supply_a_missing_bik() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let resource = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(resource.resolved_name, "clip.webm");
    assert!(!backend.retained.contains_key("clip.bik"));
}

#[test]
fn bad_replacement_header_falls_back_and_releases_its_snapshot() {
    use ra2_map_i18n::{Language, enter};

    let _chinese = enter(Language::Chinese);
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), b"broken container").unwrap();
    fs::write(fixture.0.join("clip.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let resource = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(resource.info.format, VideoFormat::Bink);
    let note = resource.fallback_note.unwrap();
    assert!(note.contains("无法预览替换文件 clip.webm"));
    assert!(note.contains("loose:"));
    let chinese = note.to_string();
    {
        let _english = enter(Language::English);
        assert!(note.contains("Cannot preview the WebM replacement clip.webm"));
        assert!(note.contains("Open video clip.webm from loose:"));
        assert!(note.contains("clip.bik"));
    }
    assert_eq!(note.as_str(), chinese);
    assert_eq!(backend.retained.len(), 1);
    assert!(backend.retained.contains_key("clip.bik"));
    assert!(!backend.retained.contains_key("clip.webm"));
}

#[test]
fn parsed_but_undecodable_first_webm_picture_falls_back() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), broken_first_webm_picture()).unwrap();
    fs::write(fixture.0.join("clip.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let resource = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(resource.info.format, VideoFormat::Bink);
    assert!(resource.fallback_note.unwrap().contains("First picture"));
    assert!(!backend.retained.contains_key("clip.webm"));
}

#[test]
fn explicit_bad_webm_errors_even_with_a_valid_bik() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), broken_first_webm_picture()).unwrap();
    fs::write(fixture.0.join("clip.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let error = backend.open_video("clip.webm", &|| false).err().unwrap();
    assert!(format!("{error:#}").contains("First picture of clip.webm"));
    assert!(!backend.retained.contains_key("clip.bik"));
}

#[test]
fn missing_and_failed_originals_report_both_attempts() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), b"bad replacement").unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let error = backend.open_video("clip.bik", &|| false).err().unwrap();
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("clip.webm"));
    assert!(diagnostic.contains("Missing video resource clip.bik"));
    fs::write(fixture.0.join("clip.bik"), b"bad original").unwrap();
    let error = backend.open_video("clip.bik", &|| false).err().unwrap();
    let diagnostic = format!("{error:#}");
    assert!(diagnostic.contains("clip.webm"));
    assert!(diagnostic.contains("Open video clip.bik"));
}

#[test]
fn later_bik_corruption_is_lazy_and_not_predecoded_by_open() {
    let fixture = Fixture::with_startup_archives();
    fs::write(
        fixture.0.join("clip.bik"),
        bink(&[solid_packet(40), vec![0, 0]], 0),
    )
    .unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut resource = backend.open_video("clip.bik", &|| false).unwrap();
    first_worker_step(&mut resource);
    assert!(
        resource
            .session
            .step(1, VideoAudioMode::Discard, &|| false)
            .is_err()
    );
}

#[test]
fn bounded_winner_read_rejects_oversize_loose_without_archive_fallback() {
    let fixture = Fixture::with_startup_archives();
    mix(&fixture, "clip.webm", webm());
    fs::write(fixture.0.join("clip.webm"), vec![0; webm().len() + 1]).unwrap();
    let mut backend = backend(
        &fixture,
        PreviewLimits {
            max_cached_bytes: webm().len(),
            ..PreviewLimits::default()
        },
    );
    assert!(backend.open_video("clip.webm", &|| false).is_err());
    assert!(backend.retained.is_empty());
}

#[test]
fn oversized_replacement_can_fall_back_with_single_snapshot_budget() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    let original = silent();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    fs::write(fixture.0.join("clip.bik"), &original).unwrap();
    let mut backend = backend(
        &fixture,
        PreviewLimits {
            max_cached_bytes: original.len(),
            ..PreviewLimits::default()
        },
    );
    let resource = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(resource.info.format, VideoFormat::Bink);
    assert!(
        resource
            .fallback_note
            .unwrap()
            .contains("Bounded video read")
    );
    assert_eq!(backend.retained.values().sum::<usize>(), original.len());
}

#[test]
fn exact_shared_cache_boundary_and_zero_budget_are_enforced_before_read() {
    let fixture = Fixture::with_startup_archives();
    let bytes = silent();
    fs::write(fixture.0.join("clip.bik"), &bytes).unwrap();
    for maximum in [0, bytes.len() - 1, bytes.len()] {
        let mut backend = backend(
            &fixture,
            PreviewLimits {
                max_cached_bytes: maximum,
                ..PreviewLimits::default()
            },
        );
        let result = backend.open_video("clip.bik", &|| false);
        assert_eq!(result.is_ok(), maximum == bytes.len());
        assert!(backend.retained.values().sum::<usize>() <= maximum);
        if maximum < bytes.len() {
            assert!(backend.retained.is_empty());
        }
    }
}

#[test]
fn session_reservation_charges_snapshot_beside_arc_at_exact_working_boundary() {
    let data = silent();
    let session = VideoSession::open(
        Arc::from(data.as_slice()),
        VideoFormat::Bink,
        VideoLimits::default(),
        &|| false,
    )
    .unwrap();
    let working = session.info().reserved_working_bytes;
    drop(session);
    for total in [working + data.len() - 1, working + data.len()] {
        let limits = video_session_limits(
            VideoLimits {
                max_working_bytes: total,
                ..VideoLimits::default()
            },
            data.len(),
        )
        .unwrap();
        let result = VideoSession::open(
            Arc::from(data.as_slice()),
            VideoFormat::Bink,
            limits,
            &|| false,
        );
        assert_eq!(result.is_ok(), total == working + data.len());
    }
    assert!(
        video_session_limits(
            VideoLimits {
                max_working_bytes: 1,
                ..VideoLimits::default()
            },
            2,
        )
        .is_err()
    );
    let limits = VideoLimits {
        max_input_bytes: 100,
        max_working_bytes: 90,
        ..VideoLimits::default()
    };
    assert_eq!(video_read_limit(limits, 50), 30);
    assert_eq!(video_read_limit(limits, 20), 20);
}

#[test]
fn cache_reuses_same_snapshot_and_drops_it_when_resource_changes() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    fs::write(fixture.0.join("other.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    drop(backend.open_video("clip.webm", &|| false).unwrap());
    fs::write(fixture.0.join("clip.webm"), b"replaced on disk").unwrap();
    drop(backend.open_video("clip.webm", &|| false).unwrap());
    drop(backend.open_video("other.bik", &|| false).unwrap());
    assert_eq!(backend.retained.len(), 1);
    assert!(backend.retained.contains_key("other.bik"));
    assert!(backend.open_video("clip.webm", &|| false).is_err());
    assert_eq!(backend.retained.len(), 1);
    assert_eq!(backend.retained["clip.webm"], b"replaced on disk".len());
}

#[test]
fn cancellation_during_replacement_is_latched_without_bik_fallback_and_can_retry() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    fs::write(fixture.0.join("clip.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let calls = Cell::new(0usize);
    let error = backend
        .open_video("clip.bik", &|| {
            let next = calls.get() + 1;
            calls.set(next);
            next == 12 // true only once, while parsing the replacement
        })
        .err()
        .unwrap();
    assert_eq!(calls.get(), 12); // subsequent checks use the latched value
    assert!(format!("{error:#}").contains("取消"));
    assert!(!backend.retained.contains_key("clip.bik"));
    let mut recovered = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(recovered.info.format, VideoFormat::Webm);
    assert!(first_worker_step(&mut recovered).frame.is_some());
}

#[test]
fn pre_cancel_and_invalid_names_leave_cached_payload_untouched() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    drop(backend.open_video("clip.webm", &|| false).unwrap());
    let before = backend.retained.clone();
    assert!(backend.open_video("clip.webm", &|| true).is_err());
    for invalid in [
        "../clip.bik",
        "C:\\clip.bik",
        "/clip.bik",
        "clip.wav",
        "clip",
        "",
    ] {
        assert!(backend.open_video(invalid, &|| false).is_err(), "{invalid}");
    }
    assert_eq!(backend.retained, before);
}

#[test]
fn bounded_probe_stops_audio_heavy_first_slot_before_unbounded_replay() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    // Eight valid Bink tracks need eight audio calls, then one picture call.
    // A one-packet step makes the independent eight-step probe ceiling exact.
    let mut session = VideoSession::open(
        bink(&[solid_packet(40)], 8).into(),
        VideoFormat::Bink,
        VideoLimits {
            max_step_packets: 1,
            ..VideoLimits::default()
        },
        &|| false,
    )
    .unwrap();
    let error = probe_first_frame(&mut session, &|| false).unwrap_err();
    assert!(error.to_string().contains("preview work budget"));
    assert_eq!(session.next_frame(), 0);
    // The stream remains valid and the session can continue incrementally.
    let step = session.step(0, VideoAudioMode::Discard, &|| false).unwrap();
    assert!(step.reached_target);
    assert!(step.frame.is_some());
}

#[test]
fn replacement_and_original_report_their_actual_mounted_source() {
    let fixture = Fixture::with_startup_archives();
    mix(&fixture, "clip.webm", webm());
    fs::write(fixture.0.join("clip.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let resource = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(resource.resolved_name, "clip.webm");
    assert_eq!(resource.source, "ra2md.mix");
    drop(resource);

    // A loose winner is authoritative even when it is an undecodable override.
    fs::write(fixture.0.join("clip.webm"), b"broken loose winner").unwrap();
    // Reopen to release the old manager and observe the newly added loose entry.
    drop(backend);
    let mut backend = self::backend(&fixture, PreviewLimits::default());
    let resource = backend.open_video("clip.bik", &|| false).unwrap();
    assert_eq!(resource.resolved_name, "clip.bik");
    assert!(resource.source.starts_with("loose:"));
    assert!(resource.source.ends_with("clip.bik"));
    assert!(resource.fallback_note.unwrap().contains("loose:"));
}

#[test]
fn returned_session_remains_valid_after_backend_drops_previous_manager() {
    let fixture = Fixture::with_startup_archives();
    fs::write(fixture.0.join("clip.webm"), webm()).unwrap();
    fs::write(fixture.0.join("other.bik"), silent()).unwrap();
    let mut backend = backend(&fixture, PreviewLimits::default());
    let mut first = backend.open_video("clip.webm", &|| false).unwrap();
    drop(backend.open_video("other.bik", &|| false).unwrap());
    assert!(!backend.retained.contains_key("clip.webm"));
    assert!(first_worker_step(&mut first).frame.is_some());
}

#[test]
#[ignore = "opt-in full installed BIK streams through production backend"]
fn installed_bink_movies_stream_and_seek_through_mounted_backend() {
    let directory = std::env::var_os("RA2_PREVIEW_VIDEO_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| "D:/rc2/yl".into());
    let source = PreviewSource {
        directory,
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    };
    let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    let mut reports = Vec::new();
    let names = std::env::var("RA2_PREVIEW_VIDEO_NAMES")
        .unwrap_or_else(|_| "RA2TS_L.BIK,RA2TS_S.BIK,EA_WWLOGO.BIK".into());
    for name in names
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        let mut resource = backend.open_video(name, &|| false).unwrap();
        assert_eq!(
            resource.resolved_name.to_ascii_lowercase(),
            name.to_ascii_lowercase()
        );
        let mut pcm_samples = 0usize;
        let mut pictures = 0usize;
        let mut checksum = 0u64;
        for frame in 0..resource.info.frame_count {
            loop {
                let step = resource
                    .session
                    .step(frame, VideoAudioMode::Emit, &|| false)
                    .unwrap();
                assert!(step.packets_decoded <= VideoLimits::default().max_step_packets);
                pcm_samples += step
                    .audio
                    .iter()
                    .map(|chunk| chunk.samples.len())
                    .sum::<usize>();
                if step.reached_target {
                    let picture = step.frame.unwrap();
                    assert_eq!(picture.index, frame);
                    assert_eq!(
                        picture.rgba.len(),
                        resource.info.width as usize * resource.info.height as usize * 4
                    );
                    checksum = checksum.wrapping_add(
                        picture
                            .rgba
                            .iter()
                            .map(|value| u64::from(*value))
                            .sum::<u64>(),
                    );
                    pictures += 1;
                    break;
                }
            }
        }
        let generation = resource.session.generation();
        resource.session.rewind();
        let seek = resource.info.frame_count / 2;
        let mut seek_steps = 0;
        loop {
            let step = resource
                .session
                .step(seek, VideoAudioMode::Discard, &|| false)
                .unwrap();
            seek_steps += 1;
            assert!(step.packets_decoded <= VideoLimits::default().max_step_packets);
            assert!(step.audio.is_empty());
            if step.reached_target {
                assert!(step.generation > generation);
                assert_eq!(step.frame.unwrap().index, seek);
                break;
            }
        }
        assert!(pictures > 1);
        assert_eq!(pcm_samples > 0, !resource.info.audio_tracks.is_empty());
        reports.push(serde_json::json!({"name":name,"source":resource.source,"width":resource.info.width,
            "height":resource.info.height,"frames":pictures,"pcm_samples":pcm_samples,"rgba_checksum":checksum,
            "duration_seconds":resource.info.frame_time_ns(pictures).unwrap() as f64 / 1e9,
            "decoded_seek_frame":seek,"bounded_seek_steps":seek_steps,
            "rewind_seek_passed":true,"reserved_working_bytes":resource.info.reserved_working_bytes}));
    }
    assert!(
        !reports.is_empty(),
        "RA2_PREVIEW_VIDEO_NAMES must specify a movie"
    );
    let report = serde_json::json!({"passed":true,"directory":source.directory,"movies":reports,
        "scope":"All frames and a midpoint rewind/seek of named installed BIK files through Backend::open_video. CPU session evidence."});
    let path = std::env::var_os("RA2_PREVIEW_VIDEO_REPORT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/video-installation-audit.json"));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    println!("{report}");
}
