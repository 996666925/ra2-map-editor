use super::*;
use crate::test_support::Fixture;
use std::io::Cursor;

fn image(gain: bool) -> DecodedImage {
    DecodedImage {
        indices: vec![0, 17],
        rgba: vec![0, 0, 0, 0, 10, 20, 30, 255],
        model_remap_gain: gain.then(|| vec![1.0, 0.75]),
        info: AssetInfo {
            name: "单位.shp".into(),
            source: "archive".into(),
            palette: "unit".into(),
            palette_source: "unittem.pal".into(),
            index: 1,
            count: 4,
            offset: [-7, 9],
            width: 2,
            height: 1,
        },
    }
}
fn sample_response(shadow: bool, gain: bool) -> WorkerResponse {
    WorkerResponse::Sample(Box::new(WorkerSample {
        tick: 0,
        body_frame: 0,
        damaged: false,
        slots: vec![],
        body: image(gain),
        shadow: shadow.then(|| image(false)),
    }))
}
fn assert_image(a: &DecodedImage, b: &DecodedImage) {
    assert_eq!(a.indices, b.indices);
    assert_eq!(a.rgba, b.rgba);
    assert_eq!(a.model_remap_gain, b.model_remap_gain);
    assert_eq!(
        serde_json::to_value(&a.info).unwrap(),
        serde_json::to_value(&b.info).unwrap()
    );
}
fn assert_sample(a: &WorkerSample, b: &WorkerSample) {
    assert_eq!(
        (a.tick, a.body_frame, a.damaged),
        (b.tick, b.body_frame, b.damaged)
    );
    assert_eq!(a.slots, b.slots);
    assert_image(&a.body, &b.body);
    match (&a.shadow, &b.shadow) {
        (Some(a), Some(b)) => assert_image(a, b),
        (None, None) => {}
        _ => panic!("shadow presence changed"),
    }
}
fn request_wire(sequence: u64, request: &WorkerRequest) -> Vec<u8> {
    let mut wire = vec![];
    write_frame(
        &mut wire,
        &Frame {
            sequence,
            payload: encode_request(request).unwrap(),
        },
        MAX_REQUEST_BYTES,
    )
    .unwrap();
    wire
}

fn request_parts(payload: &[u8]) -> (serde_json::Value, &[u8]) {
    let length = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    (
        serde_json::from_slice(&payload[4..4 + length]).unwrap(),
        &payload[4 + length..],
    )
}
fn request_payload(metadata: &serde_json::Value, tail: &[u8]) -> Vec<u8> {
    let json = serde_json::to_vec(metadata).unwrap();
    let mut bytes = Vec::from((json.len() as u32).to_le_bytes());
    bytes.extend(json);
    bytes.extend_from_slice(tail);
    bytes
}
fn codec_source() -> WorkerSource {
    WorkerSource {
        directory: PathBuf::from("not-opened-by-codec"),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: "required-revision".into(),
    }
}

#[test]
fn framing_roundtrip_flush_and_all_truncated_prefixes() {
    #[derive(Default)]
    struct Output {
        bytes: Vec<u8>,
        flushes: usize,
    }
    impl Write for Output {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.bytes.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }
    let original = Frame {
        sequence: 7,
        payload: vec![0, 1, 254, 255],
    };
    let mut out = Output::default();
    write_frame(&mut out, &original, 4).unwrap();
    assert_eq!(out.flushes, 1);
    assert_eq!(&out.bytes[..4], &4u32.to_le_bytes());
    assert_eq!(&out.bytes[4..12], &7u64.to_le_bytes());
    assert_eq!(read_frame(&mut out.bytes.as_slice(), 4).unwrap(), original);
    for end in 0..out.bytes.len() {
        assert!(
            read_frame(&mut &out.bytes[..end], 4).is_err(),
            "prefix {end}"
        );
    }
}

#[test]
fn framing_rejects_zero_oversize_and_zero_sequence_before_payload_read() {
    for length in [0u32, 5, u32::MAX] {
        let mut reader = Cursor::new(length.to_le_bytes());
        assert!(read_frame(&mut reader, 4).is_err());
        assert_eq!(reader.position(), 4);
    }
    let mut zero_sequence = Vec::from(1u32.to_le_bytes());
    zero_sequence.extend(0u64.to_le_bytes());
    let mut reader = Cursor::new(zero_sequence);
    assert!(read_frame(&mut reader, 4).is_err());
    assert_eq!(reader.position(), 12);
    for frame in [
        Frame {
            sequence: 0,
            payload: vec![1],
        },
        Frame {
            sequence: 1,
            payload: vec![],
        },
        Frame {
            sequence: 1,
            payload: vec![1; 5],
        },
    ] {
        let mut output = vec![];
        assert!(write_frame(&mut output, &frame, 4).is_err());
        assert!(output.is_empty());
    }
}

#[test]
fn request_codec_checks_version_revision_and_tick_budget() {
    let request = WorkerRequest::Sample {
        authored_health: -9,
        house_blackout: true,
        tick: 12,
    };
    let bytes = encode_request(&request).unwrap();
    assert!(matches!(
        decode_request(&bytes).unwrap(),
        WorkerRequest::Sample {
            authored_health: -9,
            house_blackout: true,
            tick: 12
        }
    ));
    let (mut value, tail) = request_parts(&bytes);
    value["version"] = 1.into();
    assert!(decode_request(&request_payload(&value, tail)).is_err());
    assert!(
        encode_request(&WorkerRequest::Sample {
            authored_health: 256,
            house_blackout: false,
            tick: MAX_BUILDING_ANIMATION_TICKS + 1
        })
        .is_err()
    );
    assert!(decode_request(&vec![b' '; MAX_REQUEST_BYTES + 1]).is_err());
    let open = WorkerRequest::Open {
        source: Box::new(WorkerSource {
            directory: PathBuf::from("unused"),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        }),
        map: b"[Map]".to_vec(),
        multiplayer: false,
        mode: None,
        extra_art: None,
        id: "GI".into(),
    };
    assert!(encode_request(&open).is_err());
}

#[test]
fn image_codec_roundtrips_binary_arrays_metadata_and_optional_shadow_gain() {
    for shadow in [false, true] {
        for gain in [false, true] {
            let response = sample_response(shadow, gain);
            let payload = encode_response(&response).unwrap();
            let json_len = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
            let json = std::str::from_utf8(&payload[4..4 + json_len]).unwrap();
            assert!(!json.contains("\"rgba\"") && !json.contains("\"indices\""));
            let decoded = decode_response(&payload).unwrap();
            let (WorkerResponse::Sample(a), WorkerResponse::Sample(b)) = (&response, &decoded)
            else {
                panic!("sample expected")
            };
            assert_sample(a, b);
            for end in [0, 3, 4 + json_len - 1, payload.len() - 1] {
                assert!(decode_response(&payload[..end]).is_err());
            }
            let mut trailing = payload;
            trailing.push(0);
            assert!(decode_response(&trailing).is_err());
        }
    }
    for response in [
        WorkerResponse::Closed,
        WorkerResponse::Opened {
            protocol_version: PROTOCOL_VERSION,
            id: "GI".into(),
            revision: "revision".into(),
        },
        WorkerResponse::Error {
            message: "错误".into(),
        },
    ] {
        let decoded = decode_response(&encode_response(&response).unwrap()).unwrap();
        assert_eq!(
            std::mem::discriminant(&response),
            std::mem::discriminant(&decoded)
        );
    }
}

#[test]
fn image_codec_rejects_invalid_dimensions_counts_arrays_and_nonfinite_gains() {
    for case in 0..7 {
        let WorkerResponse::Sample(mut sample) = sample_response(false, true) else {
            unreachable!()
        };
        match case {
            0 => sample.body.info.width = 0,
            1 => sample.body.info.width = u32::MAX,
            2 => sample.body.info.offset[0] = i32::MAX,
            3 => sample.body.indices.pop().map(|_| ()).unwrap(),
            4 => sample.body.info.index = sample.body.info.count,
            5 => sample.body.model_remap_gain.as_mut().unwrap()[0] = f32::NAN,
            6 => sample.body.model_remap_gain.as_mut().unwrap().clear(),
            _ => unreachable!(),
        }
        assert!(
            encode_response(&WorkerResponse::Sample(sample)).is_err(),
            "case {case}"
        );
    }
    let mut encoded = encode_response(&sample_response(false, true)).unwrap();
    let last = encoded.len() - 4;
    encoded[last..].copy_from_slice(&f32::INFINITY.to_le_bytes());
    assert!(decode_response(&encoded).is_err());
}

#[test]
fn response_decoder_rejects_combined_image_budget_before_allocating_arrays() {
    let header = || ImageHeader {
        width: 2048,
        height: 2048,
        ..ImageHeader::new(&image(false))
    };
    // Each image is legal alone (20 MiB), but together they exceed 32 MiB.
    let metadata = ResponseEnvelope {
        version: PROTOCOL_VERSION,
        response: ResponseMetadata::Sample {
            tick: 0,
            body_frame: 0,
            damaged: false,
            slots: vec![],
            body: Box::new(header()),
            shadow: Some(Box::new(header())),
        },
    };
    let json = json_bytes(&metadata, MAX_METADATA_BYTES).unwrap();
    let mut wire = Vec::from((json.len() as u32).to_le_bytes());
    wire.extend(json);
    let error = decode_response(&wire).err().expect("oversize must fail");
    assert!(error.to_string().contains("binary byte count"));
}

#[test]
fn empty_stream_and_no_session_requests_need_no_installation() {
    let mut out = vec![];
    serve(&mut &[][..], &mut out).unwrap();
    assert!(out.is_empty());
    let mut wire = request_wire(
        3,
        &WorkerRequest::Sample {
            authored_health: 256,
            house_blackout: false,
            tick: 0,
        },
    );
    wire.extend(request_wire(4, &WorkerRequest::Close));
    serve(&mut wire.as_slice(), &mut out).unwrap();
    let mut reader = out.as_slice();
    let first = read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap();
    assert_eq!(first.sequence, 3);
    assert!(
        matches!(decode_response(&first.payload).unwrap(), WorkerResponse::Error { message } if message.contains("no open"))
    );
    let second = read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap();
    assert_eq!(second.sequence, 4);
    assert!(matches!(
        decode_response(&second.payload).unwrap(),
        WorkerResponse::Closed
    ));
    assert!(reader.is_empty());
}

#[test]
fn serve_rejects_duplicate_or_reversed_sequences_and_partial_eof() {
    let sample = WorkerRequest::Sample {
        authored_health: 256,
        house_blackout: false,
        tick: 0,
    };
    for next in [4, 3] {
        let mut input = request_wire(4, &sample);
        input.extend(request_wire(next, &sample));
        let mut output = vec![];
        assert!(serve(&mut input.as_slice(), &mut output).is_err());
        let mut reader = output.as_slice();
        assert_eq!(
            read_frame(&mut reader, MAX_RESPONSE_BYTES)
                .unwrap()
                .sequence,
            4
        );
        assert!(
            reader.is_empty(),
            "invalid sequence must not get a response"
        );
    }
    assert!(serve(&mut &[1][..], &mut vec![]).is_err());
}

fn actual_fixture() -> (Fixture, WorkerSource, Arc<Install>) {
    let fixture = Fixture::with_startup_archives();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        "[BuildingTypes]\n0=GI\n[GI]\nStrength=256\n[Animations]\n0=IDLE\n",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), "[GI]\nFoundation=1x1\nIdleAnim=IDLE\nIdleAnimX=4\n[IDLE]\nRate=900\nNormalized=no\nEnd=3\nLoopEnd=3\nLoopCount=1\nShadow=yes\n").unwrap();
    for (name, count) in [("gi.shp", 4), ("idle.shp", 6)] {
        crate::test_support::write_shp(&fixture.0.join(name), count);
        let mut bytes = std::fs::read(fixture.0.join(name)).unwrap();
        for frame in 0..usize::from(count) {
            let head = 8 + frame * 24;
            bytes[head..head + 2].copy_from_slice(&(frame as u16 + 1).to_le_bytes());
        }
        std::fs::write(fixture.0.join(name), bytes).unwrap();
    }
    // Use the production installation loader, not the test-only probe shortcut.
    let install = Arc::new(Install::open_with_resources(&fixture.0, None, &|| false).unwrap());
    let source = WorkerSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: install.revision.id(),
    };
    (fixture, source, install)
}
fn open(source: WorkerSource) -> WorkerRequest {
    WorkerRequest::Open {
        source: Box::new(source),
        map: b"[Map]\nTheater=TEMPERATE\n".to_vec(),
        multiplayer: false,
        mode: None,
        extra_art: None,
        id: "GI".into(),
    }
}

#[test]
fn reused_building_worker_switches_language_per_request() {
    let source = codec_source();
    let mut input = vec![];
    let mut expected = vec![];
    for (sequence, language) in [(1, Language::English), (2, Language::Chinese)] {
        let _host = ra2_map_i18n::enter(language);
        input.extend(request_wire(sequence, &open(source.clone())));
        expected.push(ra2_map_i18n::tr!(
            assets.game_directory_does_not_exist_path,
            path = source.directory.display()
        ));
    }
    let _child = ra2_map_i18n::enter(Language::English);
    let mut output = vec![];
    serve(&mut input.as_slice(), &mut output).unwrap();
    assert_eq!(ra2_map_i18n::selected_language(), Language::English);
    let mut reader = output.as_slice();
    for expected in expected {
        let frame = read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap();
        let WorkerResponse::Error { message } = decode_response(&frame.payload).unwrap() else {
            panic!("expected missing game directory error");
        };
        assert_eq!(message, expected);
    }
    let legacy = serde_json::json!({"version": PROTOCOL_VERSION, "request": {"kind": "close"}});
    let (language, _) = decode_localized_request(&request_payload(&legacy, &[])).unwrap();
    assert_eq!(language, Language::default());
}

#[test]
fn actual_session_wire_samples_match_direct_native_samples_and_release_on_close() {
    let (_fixture, source, install) = actual_fixture();
    let direct = BuildingActivitySession::open(
        install,
        &IniFile::from_str("[Map]\nTheater=TEMPERATE\n"),
        false,
        None,
        None,
        "GI",
        &|| false,
    )
    .unwrap();
    let ticks = [0, 2, 40, 0];
    let mut input = request_wire(1, &open(source.clone()));
    for (i, &tick) in ticks.iter().enumerate() {
        input.extend(request_wire(
            i as u64 + 2,
            &WorkerRequest::Sample {
                authored_health: 256,
                house_blackout: false,
                tick,
            },
        ));
    }
    input.extend(request_wire(6, &WorkerRequest::Close));
    let mut output = vec![];
    serve(&mut input.as_slice(), &mut output).unwrap();
    let mut reader = output.as_slice();
    let ack =
        decode_response(&read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap().payload).unwrap();
    assert!(
        matches!(ack, WorkerResponse::Opened { protocol_version: PROTOCOL_VERSION, id, revision } if id == "GI" && revision == source.revision)
    );
    for tick in ticks {
        let response =
            decode_response(&read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap().payload).unwrap();
        let WorkerResponse::Sample(actual) = response else {
            panic!("native sample expected")
        };
        let expected = owned_sample(direct.sample(256, false, tick, &|| false).unwrap());
        assert_sample(&actual, &expected);
        assert_eq!(
            actual.slots[0].sample.frame,
            match tick {
                0 => Some(0),
                2 => Some(1),
                _ => None,
            }
        );
    }
    assert!(matches!(
        decode_response(&read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap().payload).unwrap(),
        WorkerResponse::Closed
    ));
    assert!(reader.is_empty());
    let mut state = ChildState::default();
    state.handle(open(source)).unwrap();
    state.handle(WorkerRequest::Close).unwrap();
    assert!(state.session.is_none());
}

#[test]
fn failed_open_and_malformed_replacement_cannot_expose_previous_session() {
    let (_fixture, source, _install) = actual_fixture();
    let mut state = ChildState::default();
    state.handle(open(source.clone())).unwrap();
    let mut wrong = source.clone();
    wrong.revision = "wrong revision".into();
    assert!(state.handle(open(wrong)).is_err());
    assert!(state.session.is_none());
    assert!(
        state
            .handle(WorkerRequest::Sample {
                authored_health: 256,
                house_blackout: false,
                tick: 0
            })
            .is_err()
    );
    state.handle(open(source.clone())).unwrap();
    let mut blank = source.clone();
    blank.revision.clear();
    assert!(state.handle(open(blank)).is_err());
    assert!(state.session.is_none());
    let mut input = request_wire(1, &open(source));
    write_frame(
        &mut input,
        &Frame {
            sequence: 2,
            payload: b"not JSON".to_vec(),
        },
        MAX_REQUEST_BYTES,
    )
    .unwrap();
    input.extend(request_wire(
        3,
        &WorkerRequest::Sample {
            authored_health: 256,
            house_blackout: false,
            tick: 0,
        },
    ));
    let mut output = vec![];
    serve(&mut input.as_slice(), &mut output).unwrap();
    let mut reader = output.as_slice();
    for expected_error in [false, true, true] {
        let response =
            decode_response(&read_frame(&mut reader, MAX_RESPONSE_BYTES).unwrap().payload).unwrap();
        assert_eq!(
            matches!(response, WorkerResponse::Error { .. }),
            expected_error
        );
    }
}

#[test]
fn source_theater_and_bundled_ice_mismatch_are_rejected_before_sampling() {
    let (_fixture, mut source, _install) = actual_fixture();
    source.theater = "SNOW".into();
    source.bundled_ice = true;
    let mut state = ChildState::default();
    let error = state.handle(open(source.clone())).err().unwrap();
    assert!(error.to_string().contains("theater mismatch"));
    let request = WorkerRequest::Open {
        source: Box::new(source),
        map: b"[Map]\nTheater=SNOW\nVeraIce=no\n".to_vec(),
        multiplayer: false,
        mode: None,
        extra_art: None,
        id: "GI".into(),
    };
    let error = state.handle(request).err().unwrap();
    assert!(error.to_string().contains("bundled ice mismatch"));
}

#[test]
fn error_responses_are_utf8_bounded() {
    let error = anyhow::anyhow!("{}", "坏".repeat(MAX_ERROR_BYTES));
    let response = error_response(&error);
    let payload = encode_response(&response).unwrap();
    let WorkerResponse::Error { message } = decode_response(&payload).unwrap() else {
        panic!("error expected")
    };
    assert!(message.len() <= MAX_ERROR_BYTES);
    assert!(!message.is_empty());
}

#[test]
fn request_v2_roundtrips_full_32_mib_raw_map_without_json_expansion() {
    assert_eq!(PROTOCOL_VERSION, 2);
    assert_eq!(MAX_MAP_BYTES, ra2_map_document::source::MAX_SOURCE_BYTES);
    assert_eq!(
        MAX_REQUEST_BYTES,
        4 + MAX_REQUEST_METADATA_BYTES + MAX_MAP_BYTES
    );
    let mut request = open(codec_source());
    let WorkerRequest::Open { map, .. } = &mut request else {
        unreachable!()
    };
    *map = (0..MAX_MAP_BYTES).map(|i| i as u8).collect();
    let wire = encode_request(&request).unwrap();
    let (metadata, tail) = request_parts(&wire);
    assert_eq!(metadata["version"], 2);
    assert_eq!(metadata["request"]["map_bytes"], MAX_MAP_BYTES as u64);
    assert!(metadata["request"].get("map").is_none());
    assert_eq!(tail.len(), MAX_MAP_BYTES);
    assert!(
        wire.len() - tail.len() < 1024,
        "raw bytes must not be JSON numbers/base64"
    );
    let WorkerRequest::Open {
        map: actual,
        source,
        mode,
        extra_art,
        ..
    } = decode_request(&wire).unwrap()
    else {
        panic!("Open expected")
    };
    let WorkerRequest::Open { map: expected, .. } = request else {
        unreachable!()
    };
    assert_eq!(actual, expected);
    assert_eq!(source.revision, "required-revision");
    assert!(mode.is_none() && extra_art.is_none());
}

#[test]
fn request_v2_rejects_map_metadata_overlimits_and_declared_length_mismatches() {
    let mut request = open(codec_source());
    if let WorkerRequest::Open { map, .. } = &mut request {
        *map = vec![0; MAX_MAP_BYTES + 1];
    }
    assert!(encode_request(&request).is_err());
    let mut request = open(codec_source());
    if let WorkerRequest::Open { mode, .. } = &mut request {
        *mode = Some("x".repeat(MAX_REQUEST_METADATA_BYTES));
    }
    assert!(encode_request(&request).is_err());

    let wire = encode_request(&open(codec_source())).unwrap();
    let (metadata, tail) = request_parts(&wire);
    for length in [tail.len() - 1, tail.len() + 1, MAX_MAP_BYTES + 1] {
        let mut altered = metadata.clone();
        altered["request"]["map_bytes"] = (length as u64).into();
        assert!(decode_request(&request_payload(&altered, tail)).is_err());
    }
    for length in [0, MAX_REQUEST_METADATA_BYTES + 1, u32::MAX as usize] {
        assert!(decode_request(&(length as u32).to_le_bytes()).is_err());
    }
    assert!(decode_request(&wire[..wire.len() - 1]).is_err());
    let mut trailing = wire.clone();
    trailing.push(0);
    assert!(decode_request(&trailing).is_err());
    let (mut metadata, tail) = request_parts(&wire);
    metadata["request"]["map"] = serde_json::json!([1, 2, 3]);
    assert!(decode_request(&request_payload(&metadata, tail)).is_err());
}

#[test]
fn request_v2_sample_and_close_allow_no_tail_and_keep_small_metadata() {
    for request in [
        WorkerRequest::Close,
        WorkerRequest::Sample {
            authored_health: -7,
            house_blackout: true,
            tick: 17,
        },
    ] {
        let wire = encode_request(&request).unwrap();
        let (metadata, tail) = request_parts(&wire);
        assert!(tail.is_empty());
        assert!(decode_request(&wire).is_ok());
        assert!(decode_request(&request_payload(&metadata, &[0])).is_err());
        for end in 0..wire.len() {
            assert!(
                decode_request(&wire[..end]).is_err(),
                "metadata prefix {end}"
            );
        }
    }
    let mut request = open(codec_source());
    if let WorkerRequest::Open {
        mode, extra_art, ..
    } = &mut request
    {
        *mode = Some("[General]\nName=mode\n".into());
        *extra_art = Some("extra-art.ini".into());
    }
    let WorkerRequest::Open {
        mode, extra_art, ..
    } = decode_request(&encode_request(&request).unwrap()).unwrap()
    else {
        unreachable!()
    };
    assert_eq!(mode.as_deref(), Some("[General]\nName=mode\n"));
    assert_eq!(extra_art.as_deref(), Some("extra-art.ini"));
}

#[test]
fn raw_map_uses_native_byte_widening_and_discards_unterminated_final_line() {
    let (_fixture, source, install) = actual_fixture();
    // FF/80 are deliberately invalid UTF-8. The last Strength assignment has
    // no LF and must not replace 512 under native LoadFromStraw semantics.
    let map = b"[Map]\nTheater=TEMPERATE\n[Basic]\nName=\xff\x80\n[GI]\nStrength=512\nStrength=1"
        .to_vec();
    let native = IniFile::from_bytes(&map).unwrap();
    assert_eq!(
        native
            .section_or_empty("Basic")
            .read_string("Name", "", 256),
        "\u{ff}\u{80}"
    );
    assert_eq!(native.section_or_empty("GI").read_int("Strength", 0), 512);
    let direct =
        BuildingActivitySession::open(install, &native, false, None, None, "GI", &|| false)
            .unwrap();
    let request = WorkerRequest::Open {
        source: Box::new(source),
        map: map.clone(),
        multiplayer: false,
        mode: None,
        extra_art: None,
        id: "GI".into(),
    };
    let decoded = decode_request(&encode_request(&request).unwrap()).unwrap();
    let WorkerRequest::Open {
        map: decoded_map, ..
    } = &decoded
    else {
        unreachable!()
    };
    assert_eq!(*decoded_map, map);
    let mut state = ChildState::default();
    assert!(matches!(
        state.handle(decoded).unwrap(),
        WorkerResponse::Opened { .. }
    ));
    let WorkerResponse::Sample(actual) = state
        .handle(WorkerRequest::Sample {
            authored_health: 128,
            house_blackout: false,
            tick: 2,
        })
        .unwrap()
    else {
        panic!("sample expected")
    };
    let expected = owned_sample(direct.sample(128, false, 2, &|| false).unwrap());
    assert_sample(&actual, &expected);
}

#[test]
fn raw_map_parser_uses_selected_installation_ares_mode_not_ambient_thread() {
    use crate::map_resources::AresMode;
    let (fixture, _, _) = actual_fixture();
    for (setting, reads_ares) in [(AresMode::Off, false), (AresMode::On, true)] {
        let resources = MapResources {
            ares: setting,
            ..Default::default()
        };
        // Deliberately oppose the launch's thread-local default. A queued
        // worker can serve sources with different syntax on the same thread.
        let _ambient = vera20k_core::rules::ares_switch::read_ares_way(!reads_ares);
        let install =
            Install::open_with_resources(&fixture.0, Some(resources.clone()), &|| false).unwrap();
        assert_eq!(install.manager.ships_ares(), reads_ares);
        let source = WorkerSource {
            directory: fixture.0.clone(),
            resources: Some(resources),
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: install.revision.id(),
        };
        let request = WorkerRequest::Open {
            source: Box::new(source),
            // Exercise the parsed map header directly, before ART lookup can
            // fall back to the type's own metadata for a missing image.
            map: b"[Map]\nTheater=TEMPERATE\nTheater=SNOW\n".to_vec(),
            multiplayer: false,
            mode: None,
            extra_art: None,
            id: "GI".into(),
        };
        let result = ChildState::default().handle(request);
        if reads_ares {
            let error = result.err().expect("Ares should select the second theater");
            assert!(format!("{error:#}").contains("Map/source theater mismatch"));
        } else {
            assert!(matches!(result.unwrap(), WorkerResponse::Opened { .. }));
        }
        assert_eq!(
            vera20k_core::rules::ares_switch::ares_way(),
            !reads_ares,
            "worker must restore caller syntax scope"
        );
    }
}
