use super::super::backend::picture::STREAM_CONSTRUCTIONS;
use super::*;
use crate::picture_input::allocation_tests::measure;
use serde_json::{Value, json};
use vera20k_core::assets::picture_file::{encode_frames, encode_timed_frames, test_webp};

fn limits() -> Limits {
    PreviewLimits::default().into()
}
fn png(size: [u32; 2], color: [u8; 4]) -> Vec<u8> {
    let pixels = color.repeat((size[0] * size[1]) as usize);
    encode_frames(size[0], size[1], &[pixels]).unwrap()
}
fn streams() -> usize {
    STREAM_CONSTRUCTIONS.with(|count| count.get())
}
fn request(header: Value, bytes: &[u8]) -> Vec<u8> {
    pack(&header, bytes, MAX_REQUEST_BYTES).unwrap()
}
fn sample_header(token: u64) -> Value {
    json!({"kind":"Sample", "version":VERSION, "token":token, "index":0, "channel":0})
}
fn response(worker: &mut Worker, packet: Vec<u8>) -> Response {
    decode_response(&worker.handle(packet).unwrap(), limits()).unwrap()
}
fn error(worker: &mut Worker, packet: Vec<u8>, token: u64, text: &str) {
    match response(worker, packet) {
        Response::Error {
            token: actual,
            message,
        } => {
            assert_eq!(actual, token);
            assert!(
                message.contains(text),
                "{message:?} does not contain {text:?}"
            );
        }
        other => panic!("expected error, got {other:?}"),
    }
    assert!(worker.pair.is_none(), "all errors must clear the session");
}
fn open(worker: &mut Worker, token: u64, main: &[u8], mask: Option<&[u8]>) -> Header {
    match response(worker, encode_open(token, limits(), main, mask).unwrap()) {
        Response::Opened {
            token: actual,
            header,
        } => {
            assert_eq!(actual, token);
            header
        }
        other => panic!("expected opened, got {other:?}"),
    }
}
fn image(
    worker: &mut Worker,
    token: u64,
    index: usize,
    view: PictureView,
) -> (Header, Vec<u8>, Option<u32>) {
    match response(worker, encode_sample(token, index, view).unwrap()) {
        Response::Image {
            token: actual,
            header,
            index: actual_index,
            delay_ms,
            embedded_palette,
            rgba,
        } => {
            assert_eq!(actual, token);
            assert_eq!(actual_index, index);
            assert!(!embedded_palette);
            assert_eq!(rgba.len(), header.validate(limits()).unwrap());
            (header, rgba, delay_ms)
        }
        other => panic!("expected image, got {other:?}"),
    }
}

#[test]
fn reused_picture_worker_switches_language_per_request() {
    let mut worker = Worker::default();
    let main = png([2, 1], [11, 22, 33, 255]);
    let tiny = Limits {
        max_dimension: 1,
        ..limits()
    };
    let _child = ra2_map_i18n::enter(Language::Chinese);
    for language in [Language::English, Language::Chinese] {
        let (packet, sample, expected) = {
            let _host = ra2_map_i18n::enter(language);
            (
                encode_open(1, tiny, &main, None).unwrap(),
                encode_sample(1, 0, PictureView::Color).unwrap(),
                ra2_map_i18n::tr!(
                    preview.image_size_width_height_exceeds_maximum,
                    width = 2,
                    height = 1,
                    limit = 1
                ),
            )
        };
        error(&mut worker, packet, 1, &expected);
        assert_eq!(ra2_map_i18n::selected_language(), Language::Chinese);
        let (header, _) = metadata::<RequestHeader>(&sample, MAX_REQUEST_BYTES).unwrap();
        assert_eq!(header.language(), language);
    }
    let legacy = request(sample_header(1), &[]);
    let (header, _) = metadata::<RequestHeader>(&legacy, MAX_REQUEST_BYTES).unwrap();
    assert_eq!(header.language(), Language::default());
}

#[test]
fn constants_limits_and_headers_are_bounded() {
    assert_eq!(CLI_FLAG, "--__picture-worker");
    assert_eq!(MAX_REQUEST_BYTES, (64 << 20) + (64 << 10));
    assert_eq!(MAX_RESPONSE_BYTES, MAX_REQUEST_BYTES);
    assert!(limits().validate().is_ok());
    for invalid in [
        Limits {
            max_file_bytes: 0,
            ..limits()
        },
        Limits {
            max_file_bytes: MAX_FILE_BYTES + 1,
            ..limits()
        },
        Limits {
            max_cached_bytes: 0,
            ..limits()
        },
        Limits {
            max_cached_bytes: (512 << 20) + 1,
            ..limits()
        },
        Limits {
            max_pixels: 0,
            ..limits()
        },
        Limits {
            max_pixels: MAX_RGBA_BYTES / 4 + 1,
            ..limits()
        },
        Limits {
            max_dimension: 0,
            ..limits()
        },
        Limits {
            max_dimension: 65536,
            ..limits()
        },
        Limits {
            max_frames: 0,
            ..limits()
        },
        Limits {
            max_frames: 65026,
            ..limits()
        },
    ] {
        assert!(invalid.validate().is_err(), "{invalid:?}");
    }
    for header in [
        Header {
            size: [0, 1],
            frames: 1,
        },
        Header {
            size: [1, 0],
            frames: 1,
        },
        Header {
            size: [u32::MAX, 1],
            frames: 1,
        },
        Header {
            size: [1, 1],
            frames: 0,
        },
        Header {
            size: [1, 1],
            frames: 65026,
        },
        Header {
            size: [8192, 8192],
            frames: 1,
        },
    ] {
        assert!(header.validate(limits()).is_err(), "{header:?}");
    }
    let header = Header {
        size: [2, 1],
        frames: 2,
    };
    assert_eq!(header.validate(limits()).unwrap(), 8);
    assert!(
        header
            .validate(Limits {
                max_cached_bytes: 7,
                ..limits()
            })
            .is_err()
    );
    assert!(
        header
            .validate(Limits {
                max_pixels: 1,
                ..limits()
            })
            .is_err()
    );
    assert!(
        header
            .validate(Limits {
                max_frames: 1,
                ..limits()
            })
            .is_err()
    );
    assert!(
        header
            .validate(Limits {
                max_dimension: 1,
                ..limits()
            })
            .is_err()
    );
}

#[test]
fn open_encodes_the_whole_pair_with_exactly_one_allocation() {
    let main = vec![17; 4096];
    let mask = vec![23; 2048];
    let (packet, stats) = measure(|| encode_open(99, limits(), &main, Some(&mask)).unwrap());
    assert_eq!(stats.allocations, 1, "{stats:?}");
    assert_eq!(stats.peak_bytes, packet.capacity());
    assert_eq!(stats.live_bytes, packet.capacity() as isize);
    assert!(!stats.overflowed && !stats.unbalanced_deallocation);
    let (header, body) = metadata::<RequestHeader>(&packet, MAX_REQUEST_BYTES).unwrap();
    assert!(matches!(
        header,
        RequestHeader::Open {
            token: 99,
            main_len: 4096,
            mask_len: 2048,
            ..
        }
    ));
    assert_eq!(&packet[body..body + main.len()], &main);
    assert_eq!(&packet[body + main.len()..], &mask);
    assert!(encode_open(0, limits(), &main, None).is_err());
    assert!(encode_open(1, limits(), &[], None).is_err());
    assert!(
        encode_open(
            1,
            Limits {
                max_file_bytes: main.len() - 1,
                ..limits()
            },
            &main,
            None
        )
        .is_err()
    );
    assert!(
        encode_open(
            1,
            Limits {
                max_file_bytes: 1,
                ..limits()
            },
            &[1],
            Some(&[1, 2])
        )
        .is_err()
    );
    assert!(encode_sample(0, 0, PictureView::Color).is_err());
}

#[test]
fn envelopes_reject_truncation_oversized_metadata_unknown_fields_and_lengths() {
    let packet = encode_sample(1, 0, PictureView::Color).unwrap();
    for end in 0..packet.len() {
        assert!(
            metadata::<RequestHeader>(&packet[..end], MAX_REQUEST_BYTES).is_err(),
            "prefix {end}"
        );
    }
    assert!(metadata::<RequestHeader>(&packet, packet.len() - 1).is_err());
    for length in [0, MAX_METADATA_BYTES as u32 + 1, u32::MAX] {
        assert!(metadata::<RequestHeader>(&length.to_le_bytes(), MAX_REQUEST_BYTES).is_err());
    }
    let json = serde_json::to_vec(&sample_header(1)).unwrap();
    let mut at_cap = (MAX_METADATA_BYTES as u32).to_le_bytes().to_vec();
    at_cap.extend_from_slice(&json);
    at_cap.resize(4 + MAX_METADATA_BYTES, b' ');
    assert!(metadata::<RequestHeader>(&at_cap, MAX_REQUEST_BYTES).is_ok());
    let exact = pack(&sample_header(1), &[1, 2], usize::MAX).unwrap();
    assert!(pack(&sample_header(1), &[1, 2], exact.len()).is_ok());
    assert!(pack(&sample_header(1), &[1, 2], exact.len() - 1).is_err());
    assert!(pack(&"x".repeat(MAX_METADATA_BYTES), &[], MAX_REQUEST_BYTES).is_err());
    for bad in [
        json!({"kind":"Unknown", "version":VERSION, "token":1}),
        json!({"kind":"Sample", "version":VERSION, "token":1, "index":0, "channel":0, "extra":true}),
        json!({"kind":"Sample", "version":VERSION, "token":-1, "index":0, "channel":0}),
        json!({"kind":"Sample", "version":VERSION, "token":1, "index":-1, "channel":0}),
        json!({"kind":"Sample", "version":VERSION, "token":1, "index":0, "channel":256}),
    ] {
        assert!(metadata::<RequestHeader>(&request(bad, &[]), MAX_REQUEST_BYTES).is_err());
    }
}

#[test]
fn request_identity_errors_echo_request_token_and_clear_previous_session() {
    let main = png([1, 1], [1, 2, 3, 255]);
    let mut worker = Worker::default();
    error(
        &mut worker,
        encode_sample(5, 0, PictureView::Color).unwrap(),
        5,
        "not open",
    );
    for (bad, expected_token, text) in [
        (sample_header(0), 0, "token is zero"),
        (
            {
                let mut h = sample_header(5);
                h["version"] = json!(VERSION + 1);
                h
            },
            5,
            "version",
        ),
        (sample_header(6), 6, "token mismatch"),
    ] {
        open(&mut worker, 5, &main, None);
        error(&mut worker, request(bad, &[]), expected_token, text);
        error(
            &mut worker,
            encode_sample(5, 0, PictureView::Color).unwrap(),
            5,
            "not open",
        );
    }
    open(&mut worker, 5, &main, None);
    error(&mut worker, vec![0, 0, 0, 0], 0, "metadata length");
    open(&mut worker, u64::MAX, &main, None);
    assert_eq!(
        image(&mut worker, u64::MAX, 0, PictureView::Color).1,
        [1, 2, 3, 255]
    );
}

#[test]
fn open_lengths_limits_and_sample_body_are_validated_before_compositors() {
    let main = png([1, 1], [1, 2, 3, 255]);
    let base = json!({"kind":"Open", "version":VERSION, "token":8, "limits":limits(), "main_len":main.len(), "mask_len":0});
    let mut cases = Vec::new();
    for (field, value) in [
        ("main_len", 0),
        ("main_len", main.len() - 1),
        ("main_len", main.len() + 1),
        ("mask_len", 1),
        ("mask_len", usize::MAX),
    ] {
        let mut h = base.clone();
        h[field] = json!(value);
        cases.push(h);
    }
    let mut h = base.clone();
    h["limits"]["max_file_bytes"] = json!(main.len() - 1);
    cases.push(h);
    let mut h = base.clone();
    h["limits"]["max_pixels"] = json!(0);
    cases.push(h);
    let mut h = base;
    h["limits"]["unknown"] = json!(1);
    cases.push(h);
    for h in cases {
        let mut worker = Worker::default();
        open(&mut worker, 9, &main, None);
        let before = streams();
        assert!(matches!(
            response(&mut worker, request(h, &main)),
            Response::Error { .. }
        ));
        assert!(worker.pair.is_none());
        assert_eq!(streams(), before);
    }
    let mut worker = Worker::default();
    open(&mut worker, 8, &main, None);
    error(&mut worker, request(sample_header(8), &[0]), 8, "Trailing");
}

#[test]
fn open_and_pair_mismatch_never_create_compositors() {
    let main = png([2, 1], [1, 2, 3, 255]);
    let mut worker = Worker::default();
    let before = streams();
    assert_eq!(
        open(&mut worker, 1, &main, None),
        Header {
            size: [2, 1],
            frames: 1
        }
    );
    assert_eq!(streams(), before);
    assert!(
        worker
            .pair
            .as_ref()
            .unwrap()
            .decoders
            .iter()
            .all(Option::is_none)
    );
    let masks = [
        png([1, 1], [0, 0, 0, 255]),
        encode_frames(2, 1, &[vec![0; 8], vec![0; 8]]).unwrap(),
    ];
    for mask in masks {
        error(
            &mut worker,
            encode_open(2, limits(), &main, Some(&mask)).unwrap(),
            2,
            "dimensions or frames differ",
        );
        assert_eq!(streams(), before);
    }
}

#[test]
fn png_color_and_all_mask_channels_keep_raw_pixels() {
    let main = png([2, 1], [11, 22, 33, 44]);
    let mask = png([2, 1], [17, 39, 81, 123]);
    let mut worker = Worker::default();
    let expected = Header {
        size: [2, 1],
        frames: 1,
    };
    open(&mut worker, 1, &main, Some(&mask));
    let before = streams();
    assert_eq!(
        image(&mut worker, 1, 0, PictureView::Color),
        (expected, [11, 22, 33, 44].repeat(2), None)
    );
    assert_eq!(
        streams(),
        before + 1,
        "color must not eagerly create the mask compositor"
    );
    for (view, value) in [
        (PictureView::MaskRed, 17),
        (PictureView::MaskGreen, 39),
        (PictureView::MaskBlue, 81),
        (PictureView::MaskAlpha, 123),
    ] {
        assert_eq!(
            image(&mut worker, 1, 0, view),
            (expected, [value, value, value, 255].repeat(2), None)
        );
    }
    assert_eq!(streams(), before + 2);
    assert_eq!(
        image(&mut worker, 1, 0, PictureView::Color).1,
        [11, 22, 33, 44].repeat(2)
    );
}

#[test]
fn apng_pair_seeks_backwards_and_keeps_main_raw_delays() {
    let colors = vec![
        [11, 22, 33, 255].repeat(2),
        [44, 55, 66, 255].repeat(2),
        [77, 88, 99, 127].repeat(2),
    ];
    let masks = vec![
        [1, 2, 3, 4].repeat(2),
        [5, 6, 7, 8].repeat(2),
        [9, 10, 11, 12].repeat(2),
    ];
    let main = encode_timed_frames(2, 1, &colors, &[0, 37, 250]).unwrap();
    let mask = encode_timed_frames(2, 1, &masks, &[99, 98, 97]).unwrap();
    let mut worker = Worker::default();
    let before = streams();
    open(&mut worker, 7, &main, Some(&mask));
    assert_eq!(streams(), before);
    for index in [0, 2, 1, 0, 2, 2] {
        let (header, rgba, delay) = image(&mut worker, 7, index, PictureView::Color);
        assert_eq!(header.frames, 3);
        assert_eq!(rgba, colors[index]);
        assert_eq!(delay, Some([0, 37, 250][index]));
        let (_, rgba, mask_delay) = image(&mut worker, 7, index, PictureView::MaskAlpha);
        let value = masks[index][3];
        assert_eq!(rgba, [value, value, value, 255].repeat(2));
        assert_eq!(mask_delay, delay, "mask must not replace the main timeline");
    }
}

fn webp_chunks(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut chunks = Vec::new();
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        chunks.push((at, len));
        at += 8 + len + (len & 1);
    }
    chunks
}

#[test]
fn webp_still_and_animated_pair_preserve_frames_and_zero_delay() {
    let still = test_webp([1, 1], &[([0, 0, 1, 1], 0, vec![9, 19, 29, 128])]);
    let mask = png([1, 1], [17, 27, 37, 47]);
    let mut worker = Worker::default();
    let before = streams();
    open(&mut worker, 3, &still, Some(&mask));
    assert_eq!(streams(), before);
    assert_eq!(
        image(&mut worker, 3, 0, PictureView::Color).1,
        [9, 19, 29, 128]
    );
    assert_eq!(
        image(&mut worker, 3, 0, PictureView::MaskBlue).1,
        [37, 37, 37, 255]
    );
    let colors = [[11, 12, 13, 255], [21, 22, 23, 255], [31, 32, 33, 255]];
    let frames: Vec<_> = colors
        .iter()
        .map(|color| ([0, 0, 1, 1], 2, color.to_vec()))
        .collect();
    let mut animation = test_webp([1, 1], &frames);
    let chunks: Vec<_> = webp_chunks(&animation)
        .into_iter()
        .filter(|(at, _)| &animation[*at..*at + 4] == b"ANMF")
        .collect();
    for ((at, _), delay) in chunks.iter().zip([0u32, 37, 250]) {
        animation[at + 20..at + 23].copy_from_slice(&delay.to_le_bytes()[..3]);
    }
    open(&mut worker, 4, &animation, Some(&animation));
    for index in [0, 2, 1, 0, 2] {
        assert_eq!(
            image(&mut worker, 4, index, PictureView::Color).1,
            colors[index]
        );
        let (_, rgba, delay) = image(&mut worker, 4, index, PictureView::MaskRed);
        assert_eq!(
            rgba,
            [colors[index][0], colors[index][0], colors[index][0], 255]
        );
        assert_eq!(delay, Some([0, 37, 250][index]));
    }
}

#[test]
fn decode_failure_invalid_index_channel_and_missing_mask_clear_session() {
    let main = png([1, 1], [1, 2, 3, 255]);
    let mut worker = Worker::default();
    for (index, channel, text) in [
        (1, 0, "frame or channel"),
        (0, 5, "frame or channel"),
        (0, 1, "mask is missing"),
    ] {
        open(&mut worker, 1, &main, None);
        let mut h = sample_header(1);
        h["index"] = json!(index);
        h["channel"] = json!(channel);
        error(&mut worker, request(h, &[]), 1, text);
    }
    let mut broken = test_webp(
        [1, 1],
        &[
            ([0, 0, 1, 1], 2, vec![1, 2, 3, 255]),
            ([0, 0, 1, 1], 2, vec![4, 5, 6, 255]),
        ],
    );
    let second = webp_chunks(&broken)
        .into_iter()
        .filter(|(at, _)| &broken[*at..*at + 4] == b"ANMF")
        .nth(1)
        .unwrap()
        .0;
    broken[second + 8 + 16 + 8] = 0;
    open(&mut worker, 2, &broken, None);
    image(&mut worker, 2, 0, PictureView::Color);
    assert!(matches!(
        response(
            &mut worker,
            encode_sample(2, 1, PictureView::Color).unwrap()
        ),
        Response::Error { token: 2, .. }
    ));
    assert!(worker.pair.is_none());
    error(
        &mut worker,
        encode_sample(2, 0, PictureView::Color).unwrap(),
        2,
        "not open",
    );
}

#[test]
fn exact_pair_budget_includes_both_streams_clones_packet_and_response_overhead() {
    let png = png([2, 1], [11, 22, 33, 255]);
    let webp = test_webp([2, 1], &[([0, 0, 2, 1], 0, [1, 2, 3, 255].repeat(2))]);
    for main in [&png, &webp] {
        for mask in [None, Some(main.as_slice())] {
            let packet = encode_open(1, limits(), main, mask).unwrap();
            let (_, body) = metadata::<RequestHeader>(&packet, MAX_REQUEST_BYTES).unwrap();
            let a = PicturePlan::read(main, limits().preview(), &|| false).unwrap();
            let b = mask.map(|m| PicturePlan::read(m, limits().preview(), &|| false).unwrap());
            let required = packet.capacity()
                + [Some(a), b]
                    .into_iter()
                    .flatten()
                    .map(|p| p.retained_bytes + p.canvas_bytes + p.temporary_bytes)
                    .sum::<usize>()
                + a.canvas_bytes
                + 4
                + 2 * MAX_METADATA_BYTES;
            let before = streams();
            assert!(
                Pair::open(
                    1,
                    Limits {
                        max_cached_bytes: required - 1,
                        ..limits()
                    },
                    packet.clone(),
                    body,
                    main.len(),
                    mask.map_or(0, <[u8]>::len)
                )
                .is_err()
            );
            assert_eq!(streams(), before);
            let ptr = packet.as_ptr();
            let mut pair = Pair::open(
                1,
                Limits {
                    max_cached_bytes: required,
                    ..limits()
                },
                packet,
                body,
                main.len(),
                mask.map_or(0, <[u8]>::len),
            )
            .unwrap();
            assert_eq!(
                pair.packet.as_ptr(),
                ptr,
                "admission must not shrink/reallocate the source packet"
            );
            assert_eq!(streams(), before);
            assert!(matches!(
                pair.sample(0, if mask.is_some() { 4 } else { 0 }).unwrap(),
                Response::Image { .. }
            ));
        }
    }
}

#[test]
fn serialized_open_accepts_exact_pair_budget_and_rejects_one_byte_short() {
    let main = png([2, 1], [11, 22, 33, 255]);
    let mask = png([2, 1], [44, 55, 66, 255]);
    let a = PicturePlan::read(&main, limits().preview(), &|| false).unwrap();
    let b = PicturePlan::read(&mask, limits().preview(), &|| false).unwrap();
    let working = a.retained_bytes
        + b.retained_bytes
        + 2 * a.canvas_bytes
        + b.canvas_bytes
        + a.temporary_bytes
        + b.temporary_bytes
        + 4
        + 2 * MAX_METADATA_BYTES;
    let mut exact = limits();
    // Stabilize the serialized length; changing the limit can change its digit count.
    for _ in 0..8 {
        let packet = encode_open(1, exact, &main, Some(&mask)).unwrap();
        let required = working + packet.capacity();
        if exact.max_cached_bytes == required {
            break;
        }
        exact.max_cached_bytes = required;
    }
    let packet = encode_open(1, exact, &main, Some(&mask)).unwrap();
    assert_eq!(exact.max_cached_bytes, working + packet.capacity());
    let mut worker = Worker::default();
    assert!(matches!(
        response(&mut worker, packet),
        Response::Opened { .. }
    ));
    let short = Limits {
        max_cached_bytes: exact.max_cached_bytes - 1,
        ..exact
    };
    let packet = encode_open(2, short, &main, Some(&mask)).unwrap();
    assert!(working + packet.capacity() > short.max_cached_bytes);
    let before = streams();
    error(&mut worker, packet, 2, "logical budget");
    assert_eq!(streams(), before);
}

#[test]
fn png_pair_measured_worker_allocations_fit_the_admitted_logical_budget() {
    let colors = vec![[1, 2, 3, 255].repeat(64), [4, 5, 6, 127].repeat(64)];
    let main = encode_timed_frames(8, 8, &colors, &[0, 37]).unwrap();
    let mask = encode_timed_frames(8, 8, &colors, &[37, 0]).unwrap();
    let plan = PicturePlan::read(&main, limits().preview(), &|| false).unwrap();
    let mask_plan = PicturePlan::read(&mask, limits().preview(), &|| false).unwrap();
    let packet = encode_open(1, limits(), &main, Some(&mask)).unwrap();
    let required = packet.capacity()
        + plan.retained_bytes
        + mask_plan.retained_bytes
        + 2 * plan.canvas_bytes
        + mask_plan.canvas_bytes
        + plan.temporary_bytes
        + mask_plan.temporary_bytes
        + RESPONSE_OVERHEAD_BYTES;
    drop(packet);
    let ((), stats) = measure(|| {
        let mut worker = Worker::default();
        drop(
            worker
                .handle(encode_open(1, limits(), &main, Some(&mask)).unwrap())
                .unwrap(),
        );
        for index in [0, 1, 0, 1] {
            for view in [PictureView::Color, PictureView::MaskAlpha] {
                drop(
                    worker
                        .handle(encode_sample(1, index, view).unwrap())
                        .unwrap(),
                );
                assert!(worker.pair.is_some());
            }
        }
    });
    assert!(
        !stats.overflowed && !stats.unbalanced_deallocation,
        "{stats:?}"
    );
    assert_eq!(stats.live_bytes, 0, "{stats:?}");
    assert!(
        stats.peak_bytes <= required,
        "{stats:?}, admitted={required}"
    );
}

#[test]
fn spare_input_capacity_is_part_of_the_pair_budget() {
    let main = png([1, 1], [1, 2, 3, 255]);
    let mut packet = encode_open(1, limits(), &main, None).unwrap();
    let (_, body) = metadata::<RequestHeader>(&packet, MAX_REQUEST_BYTES).unwrap();
    packet.reserve(65536);
    let plan = PicturePlan::read(&main, limits().preview(), &|| false).unwrap();
    let len_only = packet.len()
        + plan.retained_bytes
        + 2 * plan.canvas_bytes
        + plan.temporary_bytes
        + RESPONSE_OVERHEAD_BYTES;
    assert!(
        Pair::open(
            1,
            Limits {
                max_cached_bytes: len_only,
                ..limits()
            },
            packet,
            body,
            main.len(),
            0
        )
        .is_err()
    );
}

#[test]
fn response_headers_identity_rgba_and_metadata_are_validated() {
    let header = Header {
        size: [1, 1],
        frames: 1,
    };
    let valid = json!({"kind":"Image","version":VERSION,"token":1,"header":header,"index":0,"delay_ms":0,"embedded_palette":false,"rgba_len":4});
    assert!(matches!(
        decode_response(&request(valid.clone(), &[1, 2, 3, 4]), limits()).unwrap(),
        Response::Image {
            delay_ms: Some(0),
            ..
        }
    ));
    for (field, value) in [
        ("version", json!(VERSION + 1)),
        ("token", json!(0)),
        ("index", json!(1)),
        ("rgba_len", json!(3)),
        ("rgba_len", json!(usize::MAX)),
        ("delay_ms", json!(-1)),
        ("extra", json!(true)),
    ] {
        let mut h = valid.clone();
        h[field] = value;
        assert!(
            decode_response(&request(h, &[1, 2, 3, 4]), limits()).is_err(),
            "{field}"
        );
    }
    for invalid in [
        Header {
            size: [0, 1],
            frames: 1,
        },
        Header {
            size: [1, 1],
            frames: 0,
        },
        Header {
            size: [u32::MAX, u32::MAX],
            frames: 1,
        },
    ] {
        let mut h = valid.clone();
        h["header"] = json!(invalid);
        assert!(decode_response(&request(h, &[1, 2, 3, 4]), limits()).is_err());
    }
    for body in [&[][..], &[1, 2, 3][..], &[1, 2, 3, 4, 5][..]] {
        assert!(decode_response(&request(valid.clone(), body), limits()).is_err());
    }
    let opened = json!({"kind":"Opened","version":VERSION,"token":1,"header":header});
    assert!(matches!(
        decode_response(&request(opened.clone(), &[]), limits()).unwrap(),
        Response::Opened { .. }
    ));
    assert!(decode_response(&request(opened.clone(), &[0]), limits()).is_err());
    for (field, value) in [("token", json!(0)), ("version", json!(VERSION + 1))] {
        let mut h = opened.clone();
        h[field] = value;
        assert!(decode_response(&request(h, &[]), limits()).is_err());
    }
    let packet = request(valid, &[1, 2, 3, 4]);
    for end in 0..packet.len() {
        assert!(decode_response(&packet[..end], limits()).is_err());
    }
    let invalid_limits = Limits {
        max_pixels: 0,
        ..limits()
    };
    assert!(
        decode_response(
            &request(
                json!({"kind":"Error","version":VERSION,"token":0,"message":"bad"}),
                &[]
            ),
            invalid_limits
        )
        .is_err()
    );
}

#[test]
fn bounded_error_messages_are_utf8_and_json_escape_safe() {
    for message in [
        "\u{754c}".repeat(4096),
        "\0".repeat(4096),
        "\\\"\n".repeat(4096),
        String::new(),
    ] {
        let packet = encode_response(Response::Error {
            token: u64::MAX,
            message: message.clone(),
        })
        .unwrap();
        assert!(packet.len() <= 4 + MAX_METADATA_BYTES);
        match decode_response(&packet, limits()).unwrap() {
            Response::Error {
                token,
                message: short,
            } => {
                assert_eq!(token, u64::MAX);
                assert!(short.len() <= MAX_ERROR_BYTES);
                assert!(message.starts_with(&short));
            }
            other => panic!("{other:?}"),
        }
    }
    for bad in [
        json!({"kind":"Error","version":VERSION+1,"token":1,"message":"bad"}),
        json!({"kind":"Error","version":VERSION,"token":1,"message":"x".repeat(MAX_ERROR_BYTES+1)}),
    ] {
        assert!(decode_response(&request(bad, &[]), limits()).is_err());
    }
    let valid = json!({"kind":"Error","version":VERSION,"token":0,"message":"malformed request"});
    assert!(matches!(
        decode_response(&request(valid.clone(), &[]), limits()).unwrap(),
        Response::Error { token: 0, .. }
    ));
    assert!(decode_response(&request(valid, &[0]), limits()).is_err());
}

#[test]
fn framed_loop_only_accepts_eof_between_complete_frames() {
    let mut framed = Vec::new();
    write_frame(
        &mut framed,
        &Frame {
            sequence: 9,
            payload: encode_sample(1, 0, PictureView::Color).unwrap(),
        },
        MAX_REQUEST_BYTES,
    )
    .unwrap();
    assert!(run(&mut io::Cursor::new(Vec::<u8>::new()), &mut Vec::new()).is_ok());
    for end in 1..framed.len() {
        assert!(
            run(&mut io::Cursor::new(&framed[..end]), &mut Vec::new()).is_err(),
            "prefix {end}"
        );
    }
    let mut replies = Vec::new();
    run(&mut io::Cursor::new(framed), &mut replies).unwrap();
    let reply = read_frame(&mut io::Cursor::new(replies), MAX_RESPONSE_BYTES).unwrap();
    assert_eq!(reply.sequence, 9);
    assert!(matches!(
        decode_response(&reply.payload, limits()).unwrap(),
        Response::Error { token: 1, .. }
    ));
    for length in [0, MAX_REQUEST_BYTES as u32 + 1, u32::MAX] {
        assert!(run(&mut io::Cursor::new(length.to_le_bytes()), &mut Vec::new()).is_err());
    }
    let mut zero_sequence = 4u32.to_le_bytes().to_vec();
    zero_sequence.extend_from_slice(&0u64.to_le_bytes());
    zero_sequence.extend_from_slice(&[0; 4]);
    assert!(run(&mut io::Cursor::new(zero_sequence), &mut Vec::new()).is_err());
}

#[test]
fn framed_loop_recovers_with_a_new_open_and_echoes_outer_sequences() {
    let main = png([1, 1], [1, 2, 3, 255]);
    let packets = [
        vec![0],
        encode_open(7, limits(), &main, None).unwrap(),
        encode_sample(7, 0, PictureView::Color).unwrap(),
    ];
    let mut input = Vec::new();
    for (index, payload) in packets.into_iter().enumerate() {
        write_frame(
            &mut input,
            &Frame {
                sequence: 10 + index as u64,
                payload,
            },
            MAX_REQUEST_BYTES,
        )
        .unwrap();
    }
    let mut replies = Vec::new();
    run(&mut io::Cursor::new(input), &mut replies).unwrap();
    let mut replies = io::Cursor::new(replies);
    for (index, kind) in ["Error", "Opened", "Image"].into_iter().enumerate() {
        let frame = read_frame(&mut replies, MAX_RESPONSE_BYTES).unwrap();
        assert_eq!(frame.sequence, 10 + index as u64);
        let (header, _) = metadata::<Value>(&frame.payload, MAX_RESPONSE_BYTES).unwrap();
        assert_eq!(header["kind"], kind);
    }
    assert_eq!(replies.position() as usize, replies.get_ref().len());
}

#[test]
fn test_worker_adapter_round_trips_the_existing_public_protocol() {
    let main = png([1, 1], [1, 2, 3, 255]);
    let mut worker = TestWorker::default();
    let opened = worker
        .exchange(encode_open(1, limits(), &main, None).unwrap())
        .unwrap();
    assert!(matches!(
        decode_response(&opened, limits()).unwrap(),
        Response::Opened { token: 1, .. }
    ));
    let image = worker
        .exchange(encode_sample(1, 0, PictureView::Color).unwrap())
        .unwrap();
    assert!(matches!(
        decode_response(&image, limits()).unwrap(),
        Response::Image { token: 1, .. }
    ));
}
