//! Regression coverage for Picture isolation, declaration identity and optional bibs.
use super::bounded_tests::{error, remaining, scene, solid};
use super::*;
use ra2_map_i18n::{Language, enter};
use std::borrow::Cow;

use crate::picture_input::test_support::{
    chunk, compressed_zeroes, custom_png, metadata_bomb, with_metadata, zlib_stored,
};

#[test]
fn cached_sprite_failures_switch_language_after_the_install_is_dropped() {
    let _chinese = enter(Language::Chinese);
    let (picture, model, shp, voxel) = {
        let (_fixture, install, catalog) = scene(
            "[PICT]\nPicture=missing-{name}.png\n[OTHER]\nVoxel=yes\nModel=missing.glb\nModelSize=120\n[VXL]\nVoxel=yes\n",
            &[],
        );
        let sprites = SpritePalette::load(&install, &catalog);
        (
            sprites.get("Units", "PICT").unwrap().detail.clone(),
            sprites.get("Units", "OTHER").unwrap().detail.clone(),
            preview(&install, &catalog, "Units", "NOIMAGE").detail,
            preview(&install, &catalog, "Units", "VXL").detail,
        )
    };
    for language in [Language::Chinese, Language::English, Language::Chinese] {
        let _language = enter(language);
        assert_eq!(
            picture.to_string(),
            tr!(
                assets.picture_art_unavailable_error,
                error = tr!(
                    assets.file_not_found_id_picture_file,
                    id = "PICT",
                    file = "missing-{name}.png"
                )
            )
        );
        assert_eq!(
            model.to_string(),
            tr!(
                assets.model_art_unavailable_error,
                error = tr!(assets.model_not_found_name, name = "missing.glb")
            )
        );
        assert!(
            shp.to_string()
                .starts_with(&tr!(assets.image_not_found_names, names = ""))
        );
        assert_eq!(
            voxel.to_string(),
            tr!(assets.voxel_not_found_name, name = "VXL.vxl")
        );
    }
}

#[test]
fn cached_picture_failure_preserves_the_original_decoder_diagnostic() {
    let _english = enter(Language::English);
    let bytes = b"invalid png";
    let (_fixture, install, catalog) = scene("[PICT]\nPicture=bad.png\n", &[("bad.png", bytes)]);
    let detail = preview(&install, &catalog, "Units", "PICT").detail;
    let diagnostic = error(PictureFrames::decode(bytes).map_err(Into::into));
    for language in [Language::English, Language::Chinese] {
        let _language = enter(language);
        let context = tr!(assets.failed_parse_picture_file_name, name = "bad.png");
        assert_eq!(
            detail.to_string(),
            tr!(
                assets.picture_art_unavailable_error,
                error = format!("{context}: {diagnostic}")
            )
        );
    }
}

#[test]
fn bounded_metadata_bomb_never_reaches_either_engine_decoder_and_charges_raw_sources() {
    let clean = solid(2, 1, 2);
    let dirty = with_metadata(&clean, &metadata_bomb());
    let sanitized = picture_png::sanitize(&dirty, clean.len(), &|| false).unwrap();
    assert_eq!(sanitized.as_ref(), clean);
    assert_eq!(picture_png::owned_bytes(&sanitized), clean.len());
    let cost = PicturePairPreflight::read(
        &dirty,
        Some(&dirty),
        None,
        &PictureBudget::new(32 << 20, 32 << 20),
        &|| false,
    )
    .unwrap();
    assert_eq!(cost.source_bytes, dirty.len() * 2);
    assert_eq!(cost.picture_bytes.as_ref(), clean);
    assert_eq!(cost.mask_bytes.as_deref(), Some(clean.as_slice()));
    assert_eq!(
        cost.decoded_bytes,
        dirty.len() * 2
            + clean.len() * 2
            + picture_decode_cost(cost.picture, dirty.len()).unwrap() * 2
    );
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\n",
        &[("picture.png", &dirty), ("picture.mask.png", &dirty)],
    );
    let mut budget = PictureBudget::new(cost.source_bytes, cost.decoded_bytes);
    let decoder =
        PictureDecoder::read_bounded(&install, &catalog, "Vehicle", "PICT", &mut budget, &|| {
            false
        })
        .unwrap();
    assert_eq!(remaining(&budget), (0, 0));
    assert_eq!(decoder.picture, PictureFrames::decode(&clean).unwrap());
    assert_eq!(
        decoder.mask.as_ref(),
        Some(&PictureFrames::decode(&clean).unwrap())
    );
}

#[test]
fn sanitizer_copy_budget_cancellation_and_malformed_chunks_fail_without_decoding() {
    let clean = solid(2, 1, 1);
    let dirty = with_metadata(&clean, &[chunk(b"iCCP", b"profile\0\0invalid zlib")]);
    assert!(picture_png::sanitize(&dirty, clean.len() - 1, &|| false).is_err());
    assert!(picture_png::sanitize(&dirty, usize::MAX, &|| true).is_err());
    let mut truncated = dirty.clone();
    truncated.truncate(40);
    assert!(picture_png::sanitize(&truncated, usize::MAX, &|| false).is_err());
    let mut bad_crc = dirty.clone();
    bad_crc[41] ^= 1;
    assert!(picture_png::sanitize(&bad_crc, usize::MAX, &|| false).is_err());
    let critical = with_metadata(&clean, &[chunk(b"ABCD", b"opaque")]);
    assert!(picture_png::sanitize(&critical, usize::MAX, &|| false).is_err());
    let (_fixture, install, catalog) =
        scene("[PICT]\nPicture=picture.png\n", &[("picture.png", &dirty)]);
    for limit in [dirty.len(), dirty.len() + clean.len() - 1] {
        let mut budget = PictureBudget::new(dirty.len(), limit);
        let before = remaining(&budget);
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
        assert_eq!(remaining(&budget), before);
    }
    assert!(matches!(
        picture_png::sanitize(&clean, 0, &|| false).unwrap(),
        Cow::Borrowed(_)
    ));
    // Format sniffing is by bytes, not a .png filename. Do not sanitize WebP.
    let webp = b"RIFF\x04\0\0\0WEBP";
    assert!(matches!(
        picture_png::sanitize(webp, 0, &|| false).unwrap(),
        Cow::Borrowed(_)
    ));
}

#[test]
fn sanitizer_preserves_palette_transparency_sixteen_bit_and_adam7_pixels() {
    let palette = custom_png(
        3,
        8,
        3,
        0,
        &[
            chunk(b"PLTE", &[255, 0, 0, 0, 255, 0, 0, 0, 255]),
            chunk(b"tRNS", &[0, 128, 255]),
        ],
        &[0, 0, 1, 2],
    );
    let gray16 = custom_png(
        2,
        16,
        0,
        0,
        &[chunk(b"tRNS", &[0x12, 0x34])],
        &[0, 0x12, 0x34, 0xab, 0xcd],
    );
    let adam7 = custom_png(1, 8, 6, 1, &[], &[0, 10, 30, 90, 200]);
    for clean in [palette, gray16, adam7] {
        let dirty = with_metadata(
            &clean,
            &[
                chunk(b"tEXt", b"note\0ignored"),
                chunk(b"gAMA", &45455u32.to_be_bytes()),
            ],
        );
        let sanitized = picture_png::sanitize(&dirty, clean.len(), &|| false).unwrap();
        assert_eq!(sanitized.as_ref(), clean);
        assert_eq!(
            PictureHeader::read(&sanitized).unwrap(),
            PictureHeader::read(&clean).unwrap()
        );
        assert_eq!(
            PictureFrames::decode(&sanitized).unwrap(),
            PictureFrames::decode(&clean).unwrap()
        );
    }
}

#[test]
fn animations_picture_uses_own_section_not_shp_image_redirect() {
    let (fixture, _, _) = scene("[PICT]\nPicture=body.png\n", &[]);
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        "[Animations]\n0=OWN\n1=REDIRECT\n[VehicleTypes]\n0=PICT\n",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"),
        "[OWN]\nImage=OTHER\nPicture=own.png\n[REDIRECT]\nImage=OTHER\n[OTHER]\nPicture=wrong.png\n").unwrap();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let (section, decl) = picture_declaration(&catalog, "Animations", "OWN").unwrap();
    assert_eq!(section, "OWN");
    assert_eq!(decl.file, "own.png");
    assert!(picture_declaration(&catalog, "Animations", "REDIRECT").is_none());
}

#[test]
fn both_readers_use_resolved_theater_mask_and_ignore_wrong_generic_mask() {
    let png = solid(2, 1, 1);
    let mask = vera20k_core::assets::picture_file::encode_frames(
        2,
        1,
        &[vec![255, 0, 0, 255, 0, 255, 0, 255]],
    )
    .unwrap();
    let (_fixture, install, catalog) = scene(
        "[PICT]\nPicture=picture.png\nTheater=yes\n",
        &[
            ("picture.tem.webp", &png),
            ("picture.tem.mask.webp", &mask),
            ("picture.mask.png", b"must not be read"),
        ],
    );
    let bounded = PictureDecoder::read_bounded(
        &install,
        &catalog,
        "Vehicle",
        "PICT",
        &mut PictureBudget::new(32 << 20, 32 << 20),
        &|| false,
    )
    .unwrap();
    let normal = PictureDecoder::read(&install, &catalog, "Vehicle", "PICT").unwrap();
    for decoder in [bounded, normal] {
        assert_eq!(decoder.mask, Some(PictureFrames::decode(&mask).unwrap()));
        let frame = decoder.frame(0).unwrap();
        assert!((16..32).contains(&frame.indices[0]));
        assert_eq!(frame.indices[1], 240);
    }
}

#[test]
fn optional_named_readers_only_absent_main_is_none() {
    let png = solid(2, 1, 1);
    for (files, missing) in [
        (vec![], true),
        (vec![("bib.tem.mask.webp", b"orphan mask".as_slice())], true),
        (vec![("bib.tem.webp", png.as_slice())], false),
    ] {
        let (_fixture, install, catalog) = scene(
            "[PICT]\nPicture=body.png\nPictureSize=2,1\nTheater=yes\n",
            &files,
        );
        let mut budget = PictureBudget::new(32 << 20, 32 << 20);
        let before = remaining(&budget);
        let normal =
            PictureDecoder::read_named(&install, &catalog, "Vehicle", "PICT", "bib").unwrap();
        let bounded = PictureDecoder::read_named_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            "bib",
            &mut budget,
            &|| false,
        )
        .unwrap();
        assert_eq!(normal.is_none(), missing);
        assert_eq!(bounded.is_none(), missing);
        if missing {
            assert_eq!(remaining(&budget), before);
            assert!(
                PictureDecoder::read_named_bounded(
                    &install,
                    &catalog,
                    "Vehicle",
                    "PICT",
                    "bib",
                    &mut PictureBudget::new(0, 0),
                    &|| false
                )
                .unwrap()
                .is_none()
            );
        } else {
            assert_eq!(normal.unwrap().picture, bounded.unwrap().picture);
        }
    }
    for files in [
        vec![
            ("bib.png", b"corrupt".as_slice()),
            ("bib.webp", png.as_slice()),
        ],
        vec![
            ("bib.png", png.as_slice()),
            ("bib.mask.png", b"corrupt".as_slice()),
        ],
    ] {
        let (_fixture, install, catalog) = scene("[PICT]\nPicture=body.png\n", &files);
        assert!(PictureDecoder::read_named(&install, &catalog, "Vehicle", "PICT", "bib").is_err());
        let mut budget = PictureBudget::new(32 << 20, 32 << 20);
        let before = remaining(&budget);
        assert!(
            PictureDecoder::read_named_bounded(
                &install,
                &catalog,
                "Vehicle",
                "PICT",
                "bib",
                &mut budget,
                &|| false
            )
            .is_err()
        );
        assert_eq!(remaining(&budget), before);
    }
    let (_fixture, install, catalog) = scene("[PICT]\nPicture=body.png\n", &[("bib.png", &png)]);
    let mut budget = PictureBudget::new(0, 0);
    assert!(
        PictureDecoder::read_named_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            "bib",
            &mut budget,
            &|| false
        )
        .is_err()
    );
    let mut budget = PictureBudget::new(32 << 20, 32 << 20);
    let before = remaining(&budget);
    assert!(
        error(PictureDecoder::read_named_bounded(
            &install,
            &catalog,
            "Vehicle",
            "PICT",
            "missing",
            &mut budget,
            &|| true
        ))
        .contains("operation cancelled")
    );
    assert_eq!(remaining(&budget), before);
    assert!(PictureDecoder::read_named(&install, &catalog, "Vehicle", "OTHER", "missing").is_err());
    assert!(
        PictureDecoder::read_named_bounded(
            &install,
            &catalog,
            "Vehicle",
            "OTHER",
            "missing",
            &mut budget,
            &|| false
        )
        .is_err()
    );
}

#[test]
fn metadata_bomb_generator_is_a_valid_small_zlib_stream() {
    let mut png = custom_png(258, 8, 0, 0, &[], &vec![0; 259])[..33].to_vec();
    png.extend_from_slice(&chunk(b"IDAT", &compressed_zeroes(259)));
    png.extend_from_slice(&chunk(b"IEND", &[]));
    let decoded = PictureFrames::decode(&png).unwrap();
    assert_eq!(decoded.width, 258);
    assert_eq!(decoded.frames[0], [0, 0, 0, 255].repeat(258));
}

fn frame_control(sequence: u32, width: u32, x: u32, dispose: u8, blend: u8) -> Vec<u8> {
    let mut control = sequence.to_be_bytes().to_vec();
    for value in [width, 1, x, 0] {
        control.extend_from_slice(&value.to_be_bytes());
    }
    control.extend_from_slice(&1u16.to_be_bytes());
    control.extend_from_slice(&10u16.to_be_bytes());
    control.extend_from_slice(&[dispose, blend]);
    chunk(b"fcTL", &control)
}

#[test]
fn sanitizer_keeps_apng_subrect_over_previous_and_background_disposal() {
    let first = [0, 255, 0, 0, 255, 0, 255, 0, 255];
    let mut clean = custom_png(2, 8, 6, 0, &[], &first)[..33].to_vec();
    let mut animation = 4u32.to_be_bytes().to_vec();
    animation.extend_from_slice(&0u32.to_be_bytes());
    clean.extend_from_slice(&chunk(b"acTL", &animation));
    clean.extend_from_slice(&frame_control(0, 2, 0, 0, 0));
    clean.extend_from_slice(&chunk(b"IDAT", &zlib_stored(&first)));
    for (sequence, x, dispose, blend, rgba) in [
        (1u32, 0, 2, 1, [0, 0, 255, 128]),
        (3u32, 1, 1, 0, [255, 255, 0, 255]),
        (5u32, 0, 0, 0, [0, 0, 255, 255]),
    ] {
        clean.extend_from_slice(&frame_control(sequence, 1, x, dispose, blend));
        let mut data = (sequence + 1).to_be_bytes().to_vec();
        let mut row = vec![0];
        row.extend_from_slice(&rgba);
        data.extend_from_slice(&zlib_stored(&row));
        clean.extend_from_slice(&chunk(b"fdAT", &data));
    }
    clean.extend_from_slice(&chunk(b"IEND", &[]));
    let dirty = with_metadata(&clean, &[chunk(b"iCCP", b"profile\0\0unread metadata")]);
    let sanitized = picture_png::sanitize(&dirty, clean.len(), &|| false).unwrap();
    assert_eq!(sanitized.as_ref(), clean);
    let expected = PictureFrames::decode(&clean).unwrap();
    assert_eq!(expected.frames.len(), 4);
    assert_eq!(expected.frames[2], vec![255, 0, 0, 255, 255, 255, 0, 255]);
    assert_eq!(expected.frames[3], vec![0, 0, 255, 255, 0, 0, 0, 0]);
    assert_eq!(PictureFrames::decode(&sanitized).unwrap(), expected);
}

#[test]
fn fixed_png_dimensions_and_animation_count_are_admitted_before_codec_headers() {
    // Invalid bit depth would make a codec reject these headers. The fixed
    // resource guard must instead reject their allocation demand FIRST.
    let giant = custom_png(u32::MAX, 3, 6, 0, &[], &[0]);
    let message = error(PicturePairPreflight::read(
        &giant,
        None,
        None,
        &PictureBudget::new(32 << 20, 32 << 20),
        &|| false,
    ));
    assert!(message.contains("storage limit"), "{message}");
    let mut control = u32::MAX.to_be_bytes().to_vec();
    control.extend_from_slice(&0u32.to_be_bytes());
    let excessive_frames = custom_png(1, 3, 6, 0, &[chunk(b"acTL", &control)], &[0]);
    let message = error(PicturePairPreflight::read(
        &excessive_frames,
        None,
        None,
        &PictureBudget::new(32 << 20, 32 << 20),
        &|| false,
    ));
    assert!(message.contains("storage limit"), "{message}");
    // Finite dimensions below core's 512 MiB limit still exceed this reader's
    // own 32 MiB budget; a mask is preflighted by the same fixed-field route.
    let wide = custom_png(2 << 20, 3, 6, 0, &[], &[0]);
    let clean = solid(1, 1, 1);
    for (main, mask) in [
        (wide.as_slice(), None),
        (clean.as_slice(), Some(wide.as_slice())),
    ] {
        let message = error(PicturePairPreflight::read(
            main,
            mask,
            None,
            &PictureBudget::new(32 << 20, 32 << 20),
            &|| false,
        ));
        assert!(message.contains("before PNG header decode"), "{message}");
    }
}
