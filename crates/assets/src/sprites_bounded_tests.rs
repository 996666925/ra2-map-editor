//! Focused bounded Picture tests; no external installation or new dependencies.
use super::*;
use crate::test_support::Fixture;
use std::{cell::Cell, fs};
use vera20k_core::assets::picture_file::encode_frames;

pub(super) fn scene(art: &str, files: &[(&str, &[u8])]) -> (Fixture, Install, Arc<Catalog>) {
    let fixture = Fixture::new();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        "[VehicleTypes]\n0=PICT\n1=OTHER\n[PICT]\nImage=PICT\n[OTHER]\nImage=OTHER\n",
    )
    .unwrap();
    fs::write(fixture.0.join("artmd.ini"), art).unwrap();
    for (name, bytes) in files {
        fs::write(fixture.0.join(name), bytes).unwrap();
    }
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    (fixture, install, catalog)
}

pub(super) fn solid(width: u32, height: u32, count: usize) -> Vec<u8> {
    let frames = (0..count)
        .map(|frame| [40 + frame as u8, 80, 120, 255].repeat((width * height) as usize))
        .collect::<Vec<_>>();
    encode_frames(width, height, &frames).unwrap()
}

pub(super) fn error<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected failure"),
        Err(error) => format!("{error:#}"),
    }
}

pub(super) fn remaining(budget: &PictureBudget) -> (usize, usize) {
    (budget.source_remaining(), budget.decoded_remaining())
}

fn estimate<'a>(picture: &'a [u8], mask: Option<&'a [u8]>) -> PicturePairPreflight<'a> {
    PicturePairPreflight::read(
        picture,
        mask,
        None,
        &PictureBudget::new(usize::MAX, usize::MAX),
        &|| false,
    )
    .unwrap()
}

/// Keep headers valid but make the IDAT's zlib stream undecodable. This lets
/// rejection diagnostics prove whole-pair preflight precedes pixel decoding.
fn broken_pixels(mut png: Vec<u8>) -> Vec<u8> {
    let mut at = 8;
    while at + 12 <= png.len() {
        let len = u32::from_be_bytes(png[at..at + 4].try_into().unwrap()) as usize;
        let end = at + 8 + len;
        if &png[at + 4..at + 8] == b"IDAT" {
            png[at + 8..end].fill(0);
            let mut crc = !0u32;
            for byte in &png[at + 4..end] {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(crc & 1));
                }
            }
            png[end..end + 4].copy_from_slice(&(!crc).to_be_bytes());
            assert!(PictureHeader::read(&png).is_ok());
            assert!(PictureFrames::decode(&png).is_err());
            return png;
        }
        at = end + 4;
    }
    panic!("test PNG has no IDAT");
}

#[test]
fn bounded_png_preserves_picture_size_crop_and_read_only_getters() {
    let png = encode_frames(
        4,
        2,
        &[vec![
            90, 60, 30, 255, 90, 60, 30, 255, 0, 0, 0, 0, 0, 0, 0, 0, 90, 60, 30, 255, 90, 60, 30,
            255, 0, 0, 0, 0, 0, 0, 0, 0,
        ]],
    )
    .unwrap();
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\nPictureSize=2,1\n",
        &[("picture.png", &png)],
    );
    let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
    let bounded =
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        })
        .unwrap();
    let old = PictureDecoder::read(&install, &catalog, "Vehicle", "PICT").unwrap();
    assert_eq!(bounded.frame_count(), 1);
    assert_eq!(bounded.canvas_size(), [2, 1]);
    let got = bounded.frame(0).unwrap();
    let expected = old.frame(0).unwrap();
    assert_eq!(got.rgba, expected.rgba);
    assert_eq!(got.indices, expected.indices);
    assert_eq!(got.info.offset, [-1, 0]);
    assert_eq!([got.info.width, got.info.height], [1, 1]);
    assert_eq!(got.info.name, expected.info.name);
    assert_eq!(got.info.source, expected.info.source);
    assert!(bounded.frame(bounded.frame_count()).is_err());
}

#[test]
fn bounded_apng_mask_preserves_transparency_house_and_unlit_indices() {
    let rgba = vec![
        255, 100, 0, 255, 0, 0, 0, 0, 60, 80, 100, 255, 7, 9, 11, 255,
    ];
    let mask_rgba = vec![255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 0, 255];
    let png = encode_frames(4, 1, &[rgba.clone(), rgba]).unwrap();
    let mask = encode_frames(4, 1, &[mask_rgba.clone(), mask_rgba]).unwrap();
    let cost = estimate(&png, Some(&mask));
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n",
        &[("picture.png", &png), ("picture.mask.png", &mask)],
    );
    let mut budget = PictureBudget::new(cost.source_bytes, cost.decoded_bytes);
    let bounded =
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        })
        .unwrap();
    let old = PictureDecoder::read(&install, &catalog, "Vehicle", "PICT").unwrap();
    assert_eq!(bounded.frame_count(), 2);
    assert_eq!(bounded.canvas_size(), [4, 1]);
    for frame in 0..2 {
        let got = bounded.frame(frame).unwrap();
        let expected = old.frame(frame).unwrap();
        assert_eq!(got.rgba, expected.rgba);
        assert_eq!(got.indices, [16, 0, 240, 1]);
        assert_eq!(got.indices, expected.indices);
        assert_eq!(got.info.offset, expected.info.offset);
        assert_eq!(got.info.count, 2);
    }
    assert_eq!(remaining(&budget), (0, 0));
}

#[test]
fn theater_candidate_and_mask_twin_use_the_existing_lookup_rules() {
    let png = solid(2, 1, 1);
    let mask = solid(2, 1, 1);
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\nTheater=yes\n",
        &[("picture.tem.webp", &png), ("picture.tem.mask.webp", &mask)],
    );
    let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
    let decoder =
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        })
        .unwrap();
    // The engine sniffs bytes, so PNG bytes with a WebP filename exercise
    // twin selection without introducing a second encoder dependency.
    assert_eq!(decoder.name, "picture.tem.webp");
    assert!(decoder.mask.is_some()); // mask follows the resolved theater filename
    assert_eq!(
        budget.source_remaining(),
        usize::MAX - png.len() - mask.len()
    );
}

#[test]
fn independent_declarations_share_and_exhaust_both_budgets() {
    let png = solid(2, 2, 2);
    let cost = estimate(&png, None);
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n[OTHER]\nPicture=other.png\n",
        &[("picture.png", &png), ("other.png", &png)],
    );
    let mut budget = PictureBudget::new(cost.source_bytes * 2, cost.decoded_bytes * 2);
    for id in ["PICT", "OTHER"] {
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", id, &mut budget, &|| false)
            .unwrap();
        if id == "PICT" {
            assert_eq!(remaining(&budget), (cost.source_bytes, cost.decoded_bytes));
        }
    }
    assert_eq!(remaining(&budget), (0, 0));
    assert!(
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        },)
        .is_err()
    );
    assert_eq!(remaining(&budget), (0, 0));
}

#[test]
fn decoded_budget_cannot_be_reused_even_with_source_bytes_remaining() {
    let png = solid(1, 1, 1);
    let cost = estimate(&png, None);
    let (_fixture, install, catalog) =
        scene("[PICT]\nPicture=picture.png\n", &[("picture.png", &png)]);
    let mut budget = PictureBudget::new(cost.source_bytes * 2, cost.decoded_bytes);
    PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
        false
    })
    .unwrap();
    let before = remaining(&budget);
    assert_eq!(before, (cost.source_bytes, 0));
    assert!(
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        },)
        .is_err()
    );
    assert_eq!(remaining(&budget), before);
}

#[test]
fn whole_pair_mismatch_is_rejected_before_decoding_broken_main_pixels() {
    let png = broken_pixels(solid(2, 1, 2));
    for mask in [solid(1, 1, 2), solid(2, 1, 1)] {
        let (_fixture, install, catalog) = scene(
            "[PICT]\nPicture=picture.png\n",
            &[("picture.png", &png), ("picture.mask.png", &mask)],
        );
        let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
        let before = remaining(&budget);
        let message = error(PictureDecoder::read_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            &mut budget,
            &|| false,
        ));
        assert!(message.contains("dimensions or frame count"), "{message}");
        assert_eq!(remaining(&budget), before);
    }
}

#[test]
fn whole_pair_decoded_peak_is_checked_before_any_pixel_decode() {
    let png = broken_pixels(solid(2, 2, 2));
    let mask = solid(2, 2, 2);
    let single = estimate(&png, None);
    let pair = estimate(&png, Some(&mask));
    assert!(pair.decoded_bytes > single.decoded_bytes);
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n",
        &[("picture.png", &png), ("picture.mask.png", &mask)],
    );
    for decoded_limit in [single.decoded_bytes, pair.decoded_bytes - 1] {
        let mut budget = PictureBudget::new(pair.source_bytes, decoded_limit);
        let message = error(PictureDecoder::read_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            &mut budget,
            &|| false,
        ));
        assert!(message.contains("decoded budget exceeded"), "{message}");
        assert_eq!(remaining(&budget), (pair.source_bytes, decoded_limit));
    }
}

#[test]
fn source_limit_is_shared_by_main_and_mask_and_failure_does_not_charge() {
    let png = solid(2, 2, 1);
    let mask = solid(2, 2, 1);
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n",
        &[("picture.png", &png), ("picture.mask.png", &mask)],
    );
    let limit = png.len() + mask.len() - 1;
    let mut budget = PictureBudget::new(limit, usize::MAX);
    assert!(
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        },)
        .is_err()
    );
    assert_eq!(remaining(&budget), (limit, usize::MAX));
}

#[test]
fn oversized_selected_main_or_mask_never_falls_back_to_a_smaller_twin() {
    let huge = vec![0; PICTURE_SOURCE_FILE_MAX + 1];
    let small = solid(1, 1, 1);
    for oversized_main in [true, false] {
        let (main, mask) = if oversized_main {
            (&huge, &small)
        } else {
            (&small, &huge)
        };
        let (_fixture, install, catalog) = scene(
            "[PICT]\nPicture=picture.png\n",
            &[
                ("picture.png", main),
                ("picture.webp", &small),
                ("picture.mask.png", mask),
                ("picture.mask.webp", &small),
            ],
        );
        let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
        let message = error(PictureDecoder::read_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            &mut budget,
            &|| false,
        ));
        let selected = if oversized_main {
            "picture.png"
        } else {
            "picture.mask.png"
        };
        assert!(message.contains(selected), "{message}");
        assert_eq!(remaining(&budget), (usize::MAX, usize::MAX));
    }
}

#[test]
fn invalid_mask_header_is_reported_before_broken_main_pixels_are_decoded() {
    let png = broken_pixels(solid(2, 1, 1));
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n",
        &[
            ("picture.png", &png),
            ("picture.mask.png", b"not a PNG header"),
        ],
    );
    let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
    let message = error(PictureDecoder::read_bounded(
        &install,
        &catalog,
        "Vehicle",
        "PICT",
        &mut budget,
        &|| false,
    ));
    assert!(
        message.contains("mask header preflight failed"),
        "{message}"
    );
    assert_eq!(remaining(&budget), (usize::MAX, usize::MAX));
}

#[test]
fn decode_failures_in_either_member_leave_both_balances_unchanged() {
    let valid = solid(2, 1, 1);
    let broken = broken_pixels(valid.clone());
    for (png, mask) in [(&broken, &valid), (&valid, &broken)] {
        let (_fixture, install, catalog) = scene(
            "[PICT]\nPicture=picture.png\n",
            &[("picture.png", png), ("picture.mask.png", mask)],
        );
        let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
        assert!(
            PictureDecoder::read_bounded(
                &install,
                &catalog,
                "Vehicle",
                "PICT",
                &mut budget,
                &|| false,
            )
            .is_err()
        );
        assert_eq!(remaining(&budget), (usize::MAX, usize::MAX));
    }
}

#[test]
fn cancellation_at_every_checkpoint_including_between_decodes_is_transactional() {
    let png = solid(2, 2, 2);
    let mask = solid(2, 2, 2);
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n",
        &[("picture.png", &png), ("picture.mask.png", &mask)],
    );
    let count = Cell::new(0usize);
    PictureDecoder::read_bounded(
        &install,
        &catalog,
        "Vehicle",
        "PICT",
        &mut PictureBudget::new(usize::MAX, usize::MAX),
        &|| {
            count.set(count.get() + 1);
            false
        },
    )
    .unwrap();
    for cancel_at in 1..=count.get() {
        let calls = Cell::new(0usize);
        let mut budget = PictureBudget::new(usize::MAX, usize::MAX);
        let message = error(PictureDecoder::read_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            &mut budget,
            &|| {
                calls.set(calls.get() + 1);
                calls.get() >= cancel_at
            },
        ));
        assert!(
            message.contains("operation cancelled"),
            "checkpoint {cancel_at}: {message}"
        );
        assert_eq!(remaining(&budget), (usize::MAX, usize::MAX));
    }
}

#[test]
fn checked_cost_rejects_overflow_empty_and_engine_oversized_headers() {
    assert!(picture_budget_add(usize::MAX, 1).is_err());
    assert!(picture_budget_mul(usize::MAX, 2).is_err());
    for header in [
        PictureHeader {
            width: 0,
            height: 1,
            frames: 1,
        },
        PictureHeader {
            width: 1,
            height: 1,
            frames: 0,
        },
        PictureHeader {
            width: u32::MAX,
            height: u32::MAX,
            frames: u32::MAX,
        },
        PictureHeader {
            width: 1,
            height: 1,
            frames: u32::MAX,
        },
    ] {
        assert!(picture_decode_cost(header, 1).is_err());
    }
    let header = PictureHeader {
        width: 2,
        height: 3,
        frames: 4,
    };
    let expected = 2 * 3 * 4 * (4 + 4) + 4 * 64 + 7 * 8 + (1 << 20);
    assert_eq!(picture_decode_cost(header, 7).unwrap(), expected);
}

#[test]
fn invalid_picture_size_is_preflighted_before_broken_pixels() {
    let png = broken_pixels(solid(3, 2, 1));
    for size in [Some([0, 1]), Some([-1, 1]), Some([2, 1]), Some([1, 1])] {
        assert!(
            PicturePairPreflight::read(
                &png,
                None,
                size,
                &PictureBudget::new(usize::MAX, usize::MAX),
                &|| false,
            )
            .is_err()
        );
    }
    // Uniform integer scale, capped at eight, remains the existing rule.
    let too_large = solid(9, 9, 1);
    assert!(
        PicturePairPreflight::read(
            &too_large,
            None,
            Some([1, 1]),
            &PictureBudget::new(usize::MAX, usize::MAX),
            &|| false,
        )
        .is_err()
    );
}
