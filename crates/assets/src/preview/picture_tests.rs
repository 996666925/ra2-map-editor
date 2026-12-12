use super::*;
use std::cell::Cell;
use vera20k_core::assets::{
    pcx_file::encode_direct_rgb,
    picture_file::{encode_frames, encode_timed_frames, test_webp},
};

fn limits() -> PreviewLimits {
    PreviewLimits::default()
}

fn rgba(color: [u8; 4], pixels: usize) -> Vec<u8> {
    color.repeat(pixels)
}

fn indexed_pcx(width: u16, height: u16, stride: u16, scan: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0; 128];
    bytes[0] = 10;
    bytes[1] = 5;
    bytes[2] = 1;
    bytes[3] = 8;
    bytes[8..10].copy_from_slice(&(width - 1).to_le_bytes());
    bytes[10..12].copy_from_slice(&(height - 1).to_le_bytes());
    bytes[65] = 1;
    bytes[66..68].copy_from_slice(&stride.to_le_bytes());
    for &byte in scan {
        if byte >= 0xc0 {
            bytes.push(0xc1);
        }
        bytes.push(byte);
    }
    bytes.push(12);
    let mut palette = [0; 768];
    palette[..9].copy_from_slice(&[255, 0, 255, 17, 99, 250, 1, 2, 3]);
    bytes.extend(palette);
    bytes
}

#[test]
fn pcx_embedded_palette_padding_and_optional_magenta_key() {
    let bytes = indexed_pcx(2, 2, 4, &[0, 1, 222, 222, 2, 0, 222, 222]);
    let frame = decode_pcx(&bytes, 0, false, limits(), &|| false).unwrap();
    assert_eq!(frame.size, [2, 2]);
    assert_eq!(frame.indices, [0, 1, 2, 0]);
    assert_eq!(
        frame.rgba,
        [
            255, 0, 255, 255, 17, 99, 250, 255, 1, 2, 3, 255, 255, 0, 255, 255
        ]
    );
    assert!(frame.embedded_palette);
    assert_eq!((frame.count, frame.index, frame.delay_ms), (1, 0, None));
    let keyed = decode_pcx(&bytes, 0, true, limits(), &|| false).unwrap();
    assert_eq!(keyed.indices, frame.indices);
    assert_eq!(keyed.rgba[3], 0);
    assert_eq!(keyed.rgba[7], 255);
    assert_eq!(keyed.rgba[15], 0);
}

#[test]
fn pcx_truecolor_uses_engine_rgb_and_no_external_palette() {
    let bytes = encode_direct_rgb(2, 1, &[255, 0, 255, 7, 31, 219]).unwrap();
    let frame = decode_pcx(&bytes, 0, false, limits(), &|| false).unwrap();
    assert!(!frame.embedded_palette);
    assert!(frame.indices.is_empty());
    assert_eq!(frame.rgba, [255, 0, 255, 255, 7, 31, 219, 255]);
    let keyed = decode_pcx(&bytes, 0, true, limits(), &|| false).unwrap();
    assert_eq!(keyed.rgba, [255, 0, 255, 0, 7, 31, 219, 255]);
}

#[test]
fn pcx_rejects_bad_headers_indices_limits_and_truncated_runs() {
    let bytes = indexed_pcx(2, 1, 2, &[0, 1]);
    assert!(decode_pcx(&bytes, 1, false, limits(), &|| false).is_err());
    assert!(decode_pcx(&bytes[..127], 0, false, limits(), &|| false).is_err());
    for constrained in [
        PreviewLimits {
            max_dimension: 1,
            ..limits()
        },
        PreviewLimits {
            max_pixels: 1,
            ..limits()
        },
        PreviewLimits {
            max_frames: 0,
            ..limits()
        },
        PreviewLimits {
            max_file_bytes: bytes.len() - 1,
            ..limits()
        },
        PreviewLimits {
            max_cached_bytes: 1,
            ..limits()
        },
    ] {
        assert!(decode_pcx(&bytes, 0, false, constrained, &|| false).is_err());
    }
    let mut broken = bytes.clone();
    broken[128] = 0xc0;
    broken.remove(129);
    assert!(decode_pcx(&broken, 0, false, limits(), &|| false).is_err());
    let mut reversed = bytes.clone();
    reversed[4..6].copy_from_slice(&5u16.to_le_bytes());
    assert!(decode_pcx(&reversed, 0, false, limits(), &|| false).is_err());
    let no_palette = &bytes[..bytes.len() - 769];
    assert!(decode_pcx(no_palette, 0, false, limits(), &|| false).is_err());
}

#[test]
fn pcx_budget_includes_padded_scan_not_only_visible_pixels() {
    let bytes = indexed_pcx(1, 1, 1000, &vec![1; 1000]);
    let required = bytes.len() + 1000 + 63 + 1 + 4;
    let tight = PreviewLimits {
        max_cached_bytes: required - 1,
        ..limits()
    };
    assert!(decode_pcx(&bytes, 0, false, tight, &|| false).is_err());
    let exact = PreviewLimits {
        max_cached_bytes: required,
        ..limits()
    };
    assert_eq!(
        decode_pcx(&bytes, 0, false, exact, &|| false)
            .unwrap()
            .indices,
        [1]
    );
}

#[test]
fn pcx_cancellation_is_checked_before_decode_and_during_conversion() {
    let bytes = indexed_pcx(1, 3, 1, &[0, 1, 2]);
    assert!(decode_pcx(&bytes, 0, false, limits(), &|| true).is_err());
    let checks = Cell::new(0);
    let cancelled = || {
        checks.set(checks.get() + 1);
        checks.get() >= 5
    };
    assert!(decode_pcx(&bytes, 0, false, limits(), &cancelled).is_err());
    assert_eq!(checks.get(), 5);
    assert!(decode_pcx(&bytes, 0, false, limits(), &|| false).is_ok());
}

#[test]
fn png_preserves_rgba_and_returns_independent_repeat_frames() {
    let pixels = vec![10, 20, 30, 0, 50, 60, 70, 128];
    let bytes = encode_frames(2, 1, std::slice::from_ref(&pixels)).unwrap();
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    let mut frame = decoder.frame(0, &|| false).unwrap();
    assert_eq!(frame.rgba, pixels);
    assert_eq!(frame.size, [2, 1]);
    assert_eq!((frame.count, frame.index, frame.delay_ms), (1, 0, None));
    assert!(frame.indices.is_empty());
    assert!(!frame.embedded_palette);
    frame.rgba.fill(255);
    assert_eq!(decoder.frame(0, &|| false).unwrap().rgba, pixels);
    assert_eq!(decoder.next, 1);
    assert!(decoder.frame(1, &|| false).is_err());
    assert_eq!(decoder.frame(0, &|| false).unwrap().rgba, pixels);
}

#[test]
fn apng_sequential_skip_backward_and_raw_zero_delay() {
    let frames = vec![
        rgba([250, 1, 2, 255], 2),
        rgba([3, 240, 4, 255], 2),
        rgba([5, 6, 230, 127], 2),
    ];
    let bytes = encode_timed_frames(2, 1, &frames, &[0, 37, 250]).unwrap();
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    let owner = decoder.stream.borrow_owner().as_ptr();
    let first = decoder.frame(0, &|| false).unwrap();
    assert_eq!(first.rgba, frames[0]);
    assert_eq!(first.delay_ms, Some(0));
    assert_eq!(decoder.frame(1, &|| false).unwrap().delay_ms, Some(37));
    assert_eq!(decoder.next, 2);
    assert_eq!(decoder.frame(1, &|| false).unwrap().rgba, frames[1]);
    assert_eq!(decoder.next, 2);
    assert_eq!(decoder.frame(2, &|| false).unwrap().rgba, frames[2]);
    assert_eq!(decoder.next, 3);
    assert_eq!(decoder.frame(0, &|| false).unwrap(), first);
    assert_eq!(decoder.next, 1);
    assert_eq!(decoder.frame(2, &|| false).unwrap().rgba, frames[2]);
    assert_eq!(decoder.stream.borrow_owner().as_ptr(), owner);
}

#[test]
fn picture_retention_reserves_codec_capacity_and_one_current_canvas() {
    let frames: Vec<_> = (0..50).map(|i| rgba([i, 2, 3, 255], 4)).collect();
    let bytes = encode_frames(2, 2, &frames).unwrap();
    let plan = PicturePlan::read(&bytes, limits(), &|| false).unwrap();
    assert!(plan.codec_bytes >= 1 << 20);
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    assert_eq!(decoder.retained_bytes(), plan.retained_bytes - 16);
    for (index, frame) in frames.iter().enumerate() {
        assert_eq!(&decoder.frame(index, &|| false).unwrap().rgba, frame);
        assert_eq!(decoder.retained_bytes(), plan.retained_bytes);
    }
    assert_eq!(decoder.frame(0, &|| false).unwrap().rgba, frames[0]);
    assert_eq!(decoder.retained_bytes(), plan.retained_bytes);
}

#[test]
fn picture_rejects_size_frames_file_and_working_cache_before_stream_creation() {
    let bytes = encode_frames(2, 2, &[rgba([1, 2, 3, 255], 4); 1]).unwrap();
    for constrained in [
        PreviewLimits {
            max_dimension: 1,
            ..limits()
        },
        PreviewLimits {
            max_pixels: 3,
            ..limits()
        },
        PreviewLimits {
            max_frames: 0,
            ..limits()
        },
        PreviewLimits {
            max_file_bytes: bytes.len() - 1,
            ..limits()
        },
        PreviewLimits {
            max_cached_bytes: PicturePlan::read(&bytes, limits(), &|| false)
                .unwrap()
                .retained_bytes
                - 1,
            ..limits()
        },
    ] {
        // clone has capacity == length, keeping the cache boundary exact.
        assert!(PictureDecoder::new(bytes.clone(), constrained).is_err());
    }
    let frames = vec![rgba([1, 2, 3, 255], 1); 2];
    let bytes = encode_frames(1, 1, &frames).unwrap();
    assert!(
        PictureDecoder::new(
            bytes,
            PreviewLimits {
                max_frames: 1,
                ..limits()
            }
        )
        .is_err()
    );
    assert!(PictureDecoder::new(Vec::new(), limits()).is_err());
    let too_large = vec![0; INPUT_BYTES_MAX + 1];
    let relaxed = PreviewLimits {
        max_file_bytes: usize::MAX,
        ..limits()
    };
    let error = PictureDecoder::new(too_large.clone(), relaxed)
        .err()
        .unwrap();
    assert!(error.to_string().contains("超过限制"));
    assert!(
        decode_pcx(&too_large, 0, false, relaxed, &|| false)
            .unwrap_err()
            .to_string()
            .contains("超过限制")
    );
}

#[test]
fn cancellation_between_skipped_frames_resumes_without_resetting_position() {
    let frames: Vec<_> = (0..4).map(|i| rgba([i, 0, 0, 255], 1)).collect();
    let bytes = encode_frames(1, 1, &frames).unwrap();
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    let checks = Cell::new(0);
    let cancelled = || {
        checks.set(checks.get() + 1);
        checks.get() == 4
    };
    assert!(decoder.frame(3, &cancelled).is_err());
    assert_eq!(decoder.next, 1);
    assert!(decoder.current.is_none());
    assert!(!decoder.failed);
    assert_eq!(decoder.frame(3, &|| false).unwrap().rgba, frames[3]);
    assert_eq!(decoder.next, 4);
    assert!(decoder.frame(3, &|| true).is_err());
    assert_eq!(decoder.frame(0, &|| false).unwrap().rgba, frames[0]);
}

#[test]
fn cancellation_after_requested_frame_keeps_a_reusable_cache() {
    let bytes = encode_frames(1, 1, &[rgba([7, 8, 9, 255], 1)]).unwrap();
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    let checks = Cell::new(0);
    assert!(
        decoder
            .frame(0, &|| {
                checks.set(checks.get() + 1);
                checks.get() == 3
            })
            .is_err()
    );
    assert_eq!(decoder.next, 1);
    assert_eq!(decoder.frame(0, &|| false).unwrap().rgba, [7, 8, 9, 255]);
}

fn webp_chunks(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut result = Vec::new();
    let mut offset = 12;
    while offset + 8 <= bytes.len() {
        let len = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap()) as usize;
        result.push((offset, len));
        offset += 8 + len + (len & 1);
    }
    result
}

#[test]
fn webp_still_and_animation_disposal_use_engine_compositing() {
    let still = test_webp([1, 1], &[([0, 0, 1, 1], 0, rgba([3, 17, 201, 128], 1))]);
    let mut decoder = PictureDecoder::new(still, limits()).unwrap();
    let frame = decoder.frame(0, &|| false).unwrap();
    assert_eq!(frame.rgba, [3, 17, 201, 128]);
    assert_eq!((frame.count, frame.delay_ms), (1, None));
    let bytes = test_webp(
        [4, 1],
        &[
            ([0, 0, 4, 1], 2, rgba([255, 0, 0, 255], 4)),
            ([0, 0, 2, 1], 3, rgba([0, 0, 255, 255], 2)),
            ([2, 0, 2, 1], 2, rgba([0, 255, 0, 255], 2)),
        ],
    );
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    assert_eq!(
        decoder.frame(0, &|| false).unwrap().rgba,
        rgba([255, 0, 0, 255], 4)
    );
    let second = decoder.frame(1, &|| false).unwrap();
    assert_eq!(&second.rgba[..8], &rgba([0, 0, 255, 255], 2));
    let third = decoder.frame(2, &|| false).unwrap();
    assert_eq!(&third.rgba[..8], &[0; 8]);
    assert_eq!(&third.rgba[8..], &rgba([0, 255, 0, 255], 2));
    assert_eq!((third.count, third.delay_ms), (3, Some(100)));
    assert_eq!(decoder.frame(1, &|| false).unwrap(), second);
}

#[test]
fn webp_raw_zero_duration_and_decode_error_allow_backward_recovery() {
    let mut bytes = test_webp(
        [1, 1],
        &[
            ([0, 0, 1, 1], 2, rgba([9, 8, 7, 255], 1)),
            ([0, 0, 1, 1], 2, rgba([6, 5, 4, 255], 1)),
            ([0, 0, 1, 1], 2, rgba([3, 2, 1, 255], 1)),
        ],
    );
    let frames: Vec<_> = webp_chunks(&bytes)
        .into_iter()
        .filter(|(at, _)| &bytes[*at..*at + 4] == b"ANMF")
        .collect();
    bytes[frames[0].0 + 8 + 12..frames[0].0 + 8 + 15].fill(0);
    // Keep the subchunk header intact, corrupt only VP8L's signature. Header
    // inspection succeeds, but decoding the second frame fails.
    bytes[frames[1].0 + 8 + 16 + 8] = 0;
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    let first = decoder.frame(0, &|| false).unwrap();
    assert_eq!(first.delay_ms, Some(0));
    assert!(decoder.frame(1, &|| false).is_err());
    assert!(decoder.failed);
    assert!(decoder.frame(2, &|| false).is_err());
    assert_eq!(decoder.next, 1);
    assert_eq!(decoder.frame(0, &|| false).unwrap(), first);
    assert!(!decoder.failed);
    assert!(decoder.frame(1, &|| false).is_err());
}

// Build small region/disposal APNG fixtures out of the engine's encoded PNG
// chunks. This tests the adapter without depending on a second pixel codec.
fn png_chunks(bytes: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut chunks = Vec::new();
    let mut offset = 8;
    while offset + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        chunks.push((
            bytes[offset + 4..offset + 8].try_into().unwrap(),
            &bytes[offset + 8..offset + 8 + len],
        ));
        offset += len + 12;
    }
    chunks
}

fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc = !0u32;
    for byte in tag.iter().chain(data) {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
        }
    }
    out.extend_from_slice(&(!crc).to_be_bytes());
}

type RegionFrame = ([u32; 4], u8, u8, Vec<u8>);
fn region_apng(default_image: bool, frames: &[RegionFrame]) -> Vec<u8> {
    let png = encode_frames(2, 1, &[rgba([90, 90, 90, 255], 2)]).unwrap();
    let chunks = png_chunks(&png);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    chunk(
        &mut out,
        b"IHDR",
        chunks.iter().find(|(tag, _)| tag == b"IHDR").unwrap().1,
    );
    let mut animation = (frames.len() as u32).to_be_bytes().to_vec();
    animation.extend_from_slice(&0u32.to_be_bytes());
    chunk(&mut out, b"acTL", &animation);
    if default_image {
        for (_, data) in chunks.iter().filter(|(tag, _)| tag == b"IDAT") {
            chunk(&mut out, b"IDAT", data);
        }
    }
    let mut sequence = 0u32;
    for (index, ([x, y, w, h], dispose, blend, pixels)) in frames.iter().enumerate() {
        let mut control = sequence.to_be_bytes().to_vec();
        sequence += 1;
        for value in [w, h, x, y] {
            control.extend_from_slice(&value.to_be_bytes());
        }
        control.extend_from_slice(&[0, 1, 0, 10, *dispose, *blend]);
        chunk(&mut out, b"fcTL", &control);
        let encoded = encode_frames(*w, *h, std::slice::from_ref(pixels)).unwrap();
        for (_, data) in png_chunks(&encoded)
            .into_iter()
            .filter(|(tag, _)| tag == b"IDAT")
        {
            if index == 0 && !default_image {
                chunk(&mut out, b"IDAT", data);
            } else {
                let mut frame = sequence.to_be_bytes().to_vec();
                sequence += 1;
                frame.extend_from_slice(data);
                chunk(&mut out, b"fdAT", &frame);
            }
        }
    }
    chunk(&mut out, b"IEND", &[]);
    out
}

#[test]
fn apng_regions_previous_disposal_and_unanimated_default_are_not_cached_frames() {
    for hidden_default in [false, true] {
        let bytes = region_apng(
            hidden_default,
            &[
                ([0, 0, 2, 1], 0, 0, rgba([255, 0, 0, 255], 2)),
                ([0, 0, 1, 1], 2, 0, rgba([0, 0, 255, 255], 1)),
                ([1, 0, 1, 1], 0, 0, rgba([0, 255, 0, 255], 1)),
            ],
        );
        let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
        assert_eq!(decoder.count, 3);
        assert_eq!(
            decoder.frame(0, &|| false).unwrap().rgba,
            rgba([255, 0, 0, 255], 2)
        );
        assert_eq!(
            decoder.frame(1, &|| false).unwrap().rgba,
            [0, 0, 255, 255, 255, 0, 0, 255]
        );
        let expected = [255, 0, 0, 255, 0, 255, 0, 255];
        assert_eq!(decoder.frame(2, &|| false).unwrap().rgba, expected);
        assert_eq!(
            decoder.frame(0, &|| false).unwrap().rgba,
            rgba([255, 0, 0, 255], 2)
        );
        assert_eq!(decoder.frame(2, &|| false).unwrap().rgba, expected);
    }
}

#[test]
fn apng_over_blending_is_preserved() {
    let bytes = region_apng(
        false,
        &[
            ([0, 0, 2, 1], 0, 0, rgba([255, 0, 0, 255], 2)),
            ([1, 0, 1, 1], 0, 1, rgba([0, 0, 255, 128], 1)),
        ],
    );
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    assert_eq!(
        decoder.frame(1, &|| false).unwrap().rgba,
        [255, 0, 0, 255, 127, 0, 128, 255]
    );
}

#[test]
fn picture_estimate_bounds_all_formats_current_frames_and_spare_input_capacity() {
    let pixels = rgba([23, 24, 25, 255], 4);
    let fixtures = [
        encode_frames(2, 2, std::slice::from_ref(&pixels)).unwrap(),
        encode_timed_frames(2, 2, &[pixels.clone(), pixels.clone()], &[0, 13]).unwrap(),
        test_webp([2, 2], &[([0, 0, 2, 2], 0, pixels.clone())]),
        test_webp(
            [2, 2],
            &[([0, 0, 2, 2], 2, pixels.clone()), ([0, 0, 2, 2], 2, pixels)],
        ),
    ];
    for mut bytes in fixtures {
        bytes.reserve(4096);
        let estimated = PictureDecoder::estimate_retained_bytes(&bytes, limits()).unwrap();
        let plan = PicturePlan::read(&bytes, limits(), &|| false).unwrap();
        assert_eq!(estimated, plan.retained_bytes);
        if bytes.starts_with(b"\x89PNG") {
            assert!(plan.codec_bytes >= 1 << 20);
        }
        let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
        assert!(estimated >= decoder.retained_bytes());
        assert_eq!(decoder.retained_bytes() + 16, estimated);
        for index in 0..decoder.count {
            decoder.frame(index, &|| false).unwrap();
            assert_eq!(estimated, decoder.retained_bytes());
        }
        decoder.frame(0, &|| false).unwrap();
        assert_eq!(estimated, decoder.retained_bytes());
    }
}

#[test]
fn picture_estimate_preflights_pair_budget_without_constructing_streams() {
    let main = encode_frames(2, 2, &[rgba([1, 2, 3, 255], 4)]).unwrap();
    let mask = encode_frames(2, 2, &[rgba([255; 4], 4)]).unwrap();
    let main_bytes = PictureDecoder::estimate_retained_bytes(&main, limits()).unwrap();
    let mask_bytes = PictureDecoder::estimate_retained_bytes(&mask, limits()).unwrap();
    let pair = main_bytes.checked_add(mask_bytes).unwrap();
    let tight = PreviewLimits {
        max_cached_bytes: pair - 1,
        ..limits()
    };
    // Both individual estimates fit; only the caller's pre-construction sum
    // rejects keeping the pair. No decoder has been constructed in this test.
    let a = PictureDecoder::estimate_retained_bytes(&main, tight).unwrap();
    let b = PictureDecoder::estimate_retained_bytes(&mask, tight).unwrap();
    assert!(a.checked_add(b).unwrap() > tight.max_cached_bytes);
    assert!(
        PictureDecoder::estimate_retained_bytes(
            &main,
            PreviewLimits {
                max_cached_bytes: main_bytes - 1,
                ..limits()
            }
        )
        .is_err()
    );
    assert!(
        PictureDecoder::estimate_retained_bytes(
            &main,
            PreviewLimits {
                max_file_bytes: main.len() - 1,
                ..limits()
            }
        )
        .is_err()
    );
}

#[test]
fn picture_estimate_stays_valid_through_zero_delay_cancellation_and_recovery() {
    let frames = [rgba([1, 2, 3, 255], 1), rgba([4, 5, 6, 255], 1)];
    let bytes = encode_timed_frames(1, 1, &frames, &[0, 0]).unwrap();
    let estimated = PictureDecoder::estimate_retained_bytes(&bytes, limits()).unwrap();
    let mut decoder = PictureDecoder::new(bytes, limits()).unwrap();
    assert!(decoder.frame(1, &|| true).is_err());
    assert!(decoder.retained_bytes() <= estimated);
    assert_eq!(decoder.next, 0);
    assert_eq!(decoder.frame(0, &|| false).unwrap().delay_ms, Some(0));
    let checks = Cell::new(0);
    assert!(
        decoder
            .frame(1, &|| {
                checks.set(checks.get() + 1);
                checks.get() == 3
            })
            .is_err()
    );
    assert!(decoder.retained_bytes() <= estimated);
    let recovered = decoder.frame(1, &|| false).unwrap();
    assert_eq!(recovered.rgba, frames[1]);
    assert_eq!(recovered.delay_ms, Some(0));
    assert_eq!(decoder.retained_bytes(), estimated);
    assert_eq!(decoder.frame(0, &|| false).unwrap().delay_ms, Some(0));
    assert_eq!(decoder.retained_bytes(), estimated);
}

#[test]
fn png_metadata_plan_never_invokes_engine_and_stream_owner_stays_sanitized_on_restart() {
    use crate::picture_input::test_support::{metadata_bomb, with_metadata};
    let frames = [rgba([31, 92, 153, 201], 2), rgba([224, 17, 99, 123], 2)];
    let clean = encode_timed_frames(2, 1, &frames, &[17, 243]).unwrap();
    let dirty = with_metadata(&clean, &metadata_bomb());
    let constructions = STREAM_CONSTRUCTIONS.with(Cell::get);
    let plan = PicturePlan::read(&dirty, limits(), &|| false).unwrap();
    assert_eq!(STREAM_CONSTRUCTIONS.with(Cell::get), constructions);
    assert_eq!(plan.input.source_len, dirty.len());
    assert_eq!(plan.input.sanitized_len, clean.len());
    assert_eq!(plan.canvas_bytes, 8);
    let mut decoder = PictureDecoder::from_plan(&dirty, plan, limits(), &|| false).unwrap();
    assert_eq!(decoder.stream.borrow_owner().as_ref(), clean);
    let owner = decoder.stream.borrow_owner().as_ptr();
    for index in [1, 0, 1, 0, 0, 1] {
        let frame = decoder.frame(index, &|| false).unwrap();
        assert_eq!(frame.rgba, frames[index]);
        assert_eq!(frame.delay_ms, Some([17, 243][index]));
        assert_eq!(decoder.stream.borrow_owner().as_ptr(), owner);
        assert_eq!(decoder.stream.borrow_owner().as_ref(), clean);
    }
}

#[test]
fn png_fixed_header_rejects_huge_dimensions_and_frame_counts_before_any_stream() {
    use crate::picture_input::test_support::{metadata_bomb, with_metadata};
    let clean = encode_timed_frames(1, 1, &[rgba([1; 4], 1), rgba([1; 4], 1)], &[17, 29]).unwrap();
    for (tag, offset, value, expected) in [
        (*b"IHDR", 0usize, u32::MAX, "尺寸"),
        (*b"IHDR", 4usize, u32::MAX, "尺寸"),
        (*b"acTL", 0usize, u32::MAX, "帧数"),
        (*b"acTL", 0usize, 0u32, "帧数"),
    ] {
        let mut altered = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, payload) in png_chunks(&clean) {
            let mut payload = payload.to_vec();
            if kind == tag {
                payload[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
            }
            chunk(&mut altered, &kind, &payload);
        }
        let dirty = with_metadata(&altered, &metadata_bomb());
        let count = STREAM_CONSTRUCTIONS.with(Cell::get);
        let error = PicturePlan::read(&dirty, limits(), &|| false).unwrap_err();
        assert!(error.to_string().contains(expected), "{error:#}");
        assert_eq!(STREAM_CONSTRUCTIONS.with(Cell::get), count);
    }
}

/// Used by the backend tests too: legal APNG frames with distinct delays,
/// subrectangles, OVER blending, Previous/Background disposal and optional
/// unanimated default image. No metadata is included in this oracle input.
pub(crate) fn complex_apng(default_image: bool) -> Vec<u8> {
    let source = region_apng(
        default_image,
        &[
            ([0, 0, 2, 1], 0, 0, rgba([255, 0, 0, 255], 2)),
            ([0, 0, 1, 1], 2, 1, rgba([0, 0, 255, 128], 1)),
            ([1, 0, 1, 1], 1, 0, rgba([0, 255, 0, 127], 1)),
            ([0, 0, 1, 1], 0, 0, rgba([19, 27, 35, 201], 1)),
        ],
    );
    let mut result = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut frame = 0;
    for (kind, payload) in png_chunks(&source) {
        let mut payload = payload.to_vec();
        if kind == *b"fcTL" {
            payload[20..22].copy_from_slice(&[0u16, 17, 123, 999][frame].to_be_bytes());
            payload[22..24].copy_from_slice(&1000u16.to_be_bytes());
            frame += 1;
        }
        chunk(&mut result, &kind, &payload);
    }
    result
}

#[test]
fn sanitized_apng_preserves_disposal_blending_default_exclusion_and_delays_on_seek() {
    use crate::picture_input::test_support::{metadata_bomb, with_metadata};
    for default_image in [false, true] {
        let clean = complex_apng(default_image);
        let dirty = with_metadata(&clean, &metadata_bomb());
        let mut reference = FrameStream::new(&clean).unwrap();
        let expected: Vec<_> = (0..4)
            .map(|_| {
                let pixels = reference.next_frame().unwrap().unwrap().to_vec();
                (pixels, reference.delay_ms())
            })
            .collect();
        let plan = PicturePlan::read(&dirty, limits(), &|| false).unwrap();
        let mut actual = PictureDecoder::from_plan(&dirty, plan, limits(), &|| false).unwrap();
        for index in [0, 3, 2, 0, 1, 2, 3, 3, 1, 0] {
            let frame = actual.frame(index, &|| false).unwrap();
            assert_eq!((frame.rgba, frame.delay_ms), expected[index]);
            assert_eq!(frame.count, 4);
            assert_eq!(actual.stream.borrow_owner().as_ref(), clean);
        }
        assert!(actual.frame(3, &|| true).is_err());
        assert_eq!(actual.frame(3, &|| false).unwrap().rgba, expected[3].0);
    }
}

#[test]
fn png_admission_is_allocation_free_and_measured_stream_peaks_fit_reserved_working_set() {
    use crate::picture_input::allocation_tests::measure;
    use crate::picture_input::test_support::{custom_png, metadata_bomb, with_metadata};
    let bomb = metadata_bomb();
    let mut cases = vec![
        encode_frames(1, 1, &[rgba([1, 2, 3, 255], 1)]).unwrap(),
        encode_frames(1, 8191, &[rgba([1, 2, 3, 255], 8191)]).unwrap(),
        encode_frames(5, 8191, &[rgba([1, 2, 3, 255], 5 * 8191)]).unwrap(),
        encode_frames(8191, 1, &[rgba([1, 2, 3, 255], 8191)]).unwrap(),
        custom_png(8191, 16, 6, 0, &[], &vec![0; 1 + 8191 * 8]),
        custom_png(1, 8, 6, 1, &[], &[0, 1, 2, 3, 255]),
        // Height one uses Adam7 horizontal passes 1, 2, 4, 6 (four filter bytes).
        custom_png(8191, 16, 6, 1, &[], &vec![0; 8191 * 8 + 4]),
        complex_apng(true),
    ];
    let large = encode_timed_frames(
        257,
        259,
        &[
            rgba([31, 92, 153, 255], 257 * 259),
            rgba([92, 153, 31, 127], 257 * 259),
            rgba([153, 31, 92, 255], 257 * 259),
        ],
        &[0, 17, 999],
    )
    .unwrap();
    let mut previous = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, payload) in png_chunks(&large) {
        let mut payload = payload.to_vec();
        if kind == *b"fcTL" {
            payload[24] = 2;
        }
        chunk(&mut previous, &kind, &payload);
    }
    cases.push(previous);
    for clean in cases {
        let dirty = with_metadata(&clean, &bomb);
        let (plan, admission) = measure(|| PicturePlan::read(&dirty, limits(), &|| false).unwrap());
        assert_eq!(
            admission.allocations, 0,
            "PNG preflight must not allocate: {admission:?}"
        );
        let peak_bound = plan.retained_bytes + plan.temporary_bytes + plan.canvas_bytes;
        let (_, actual) = measure(|| {
            let mut decoder = PictureDecoder::from_plan(&dirty, plan, limits(), &|| false).unwrap();
            for index in [
                plan.header.frames as usize - 1,
                0,
                plan.header.frames as usize - 1,
                0,
            ] {
                let output = decoder.frame(index, &|| false).unwrap();
                assert_eq!(output.rgba.len(), plan.canvas_bytes);
            }
            drop(decoder);
        });
        assert!(
            actual.peak_bytes <= peak_bound,
            "{:?}: measured {actual:?}, bound {peak_bound}",
            plan.header
        );
        assert_eq!(
            actual.live_bytes, 0,
            "owner/codec storage leaked: {actual:?}"
        );
        assert!(
            !actual.overflowed && !actual.unbalanced_deallocation,
            "{actual:?}"
        );
        eprintln!(
            "PNG allocation sample {:?}: peak={} bound={peak_bound}",
            plan.header, actual.peak_bytes
        );
    }
}

#[test]
fn sanitized_png_pixel_failure_and_cancelled_copy_release_owned_storage() {
    use crate::picture_input::{
        allocation_tests::measure,
        test_support::{metadata_bomb, with_metadata},
    };
    let clean = encode_frames(17, 19, &[rgba([11, 22, 33, 255], 17 * 19)]).unwrap();
    let mut truncated = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, payload) in png_chunks(&clean) {
        let payload = if kind == *b"IDAT" {
            &payload[..payload.len() / 2]
        } else {
            payload
        };
        chunk(&mut truncated, &kind, payload);
    }
    let dirty = with_metadata(&truncated, &metadata_bomb());
    let plan = PicturePlan::read(&dirty, limits(), &|| false).unwrap();
    let ((), stats) = measure(|| {
        let mut decoder = PictureDecoder::from_plan(&dirty, plan, limits(), &|| false).unwrap();
        assert!(decoder.frame(0, &|| false).is_err());
        assert!(decoder.frame(0, &|| false).is_err());
    });
    assert!(
        !stats.overflowed && !stats.unbalanced_deallocation,
        "{stats:?}"
    );
    assert_eq!(stats.live_bytes, 0);
    assert!(stats.peak_bytes <= plan.retained_bytes + plan.temporary_bytes + plan.canvas_bytes);
    let before = STREAM_CONSTRUCTIONS.with(Cell::get);
    let ((), stats) = measure(|| {
        assert!(PictureDecoder::from_plan(&dirty, plan, limits(), &|| true).is_err());
    });
    assert_eq!(STREAM_CONSTRUCTIONS.with(Cell::get), before);
    assert_eq!(stats.live_bytes, 0);
}
