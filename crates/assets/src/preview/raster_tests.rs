use super::*;
use vera20k_core::assets::{
    pcx_file::encode_direct_rgb,
    picture_file::{encode_frames, encode_timed_frames, test_webp},
};

fn write_picture(fixture: &Fixture, name: &str, frames: &[Vec<u8>]) {
    fs::write(fixture.0.join(name), encode_frames(2, 1, frames).unwrap()).unwrap();
}
fn picture_selection(name: &str, index: usize) -> PreviewSelection {
    selection(AssetKind::Picture, name, index)
}

#[test]
fn truecolor_formats_never_require_external_palette() {
    let fixture = Fixture::with_startup_archives();
    let colors = vec![255, 0, 255, 255, 7, 22, 99, 120];
    write_picture(&fixture, "color.png", std::slice::from_ref(&colors));
    fs::write(
        fixture.0.join("color.pcx"),
        encode_direct_rgb(2, 1, &[255, 0, 255, 7, 22, 99]).unwrap(),
    )
    .unwrap();
    for name in ["unittem.pal", "isotem.pal", "temperat.pal"] {
        fs::remove_file(fixture.0.join(name)).unwrap();
    }
    let mut backend = backend(&fixture);
    let mut png = picture_selection("color.png", 0);
    png.palette = PaletteSelection::Named("nonexistent.pal".into());
    let result = backend.decode(&png, &|| false).unwrap();
    assert_eq!(result.image.rgba, colors);
    assert!(result.indices.is_empty());
    assert_eq!(result.metadata.resolved_name, "color.png");
    let mut pcx = selection(AssetKind::Pcx, "color.pcx", 0);
    assert_eq!(
        backend.decode(&pcx, &|| false).unwrap().image.rgba,
        [255, 0, 255, 0, 7, 22, 99, 255]
    );
    pcx.options.pcx_color_key = false;
    assert_eq!(
        backend.decode(&pcx, &|| false).unwrap().image.rgba,
        [255, 0, 255, 255, 7, 22, 99, 255]
    );
}

#[test]
fn png_twin_lookup_matches_engine_precedence_and_reports_actual_source() {
    let fixture = Fixture::with_startup_archives();
    let twin = test_webp([2, 1], &[([0, 0, 2, 1], 0, [9, 20, 30, 255].repeat(2))]);
    fs::write(fixture.0.join("twin.webp"), twin).unwrap();
    fs::write(fixture.0.join("artmd.ini"), b"[CUSTOM]\nPicture=twin.png\n").unwrap();
    let mut backend = backend(&fixture);
    assert!(
        backend
            .catalog
            .entries
            .iter()
            .any(|e| e.name == "twin.png" && e.kind == AssetKind::Picture)
    );
    let loaded = backend
        .decode(&picture_selection("twin.png", 0), &|| false)
        .unwrap();
    assert_eq!(loaded.metadata.name, "twin.png");
    assert_eq!(loaded.metadata.resolved_name, "twin.webp");
    assert_eq!(loaded.image.rgba, [9, 20, 30, 255].repeat(2));
    drop(backend);
    // An existing but broken PNG must NOT silently choose the WebP sibling.
    fs::write(fixture.0.join("twin.png"), b"broken png").unwrap();
    let mut backend = super::backend(&fixture);
    assert!(
        backend
            .decode(&picture_selection("twin.png", 0), &|| false)
            .is_err()
    );
    fs::remove_file(fixture.0.join("twin.png")).unwrap();
}

#[test]
fn pictures_preserve_frame_timing_and_recover_after_backwards_seek() {
    let fixture = Fixture::with_startup_archives();
    let frames = vec![
        [255, 0, 0, 255].repeat(2),
        [0, 255, 0, 127].repeat(2),
        [0, 0, 255, 255].repeat(2),
    ];
    fs::write(
        fixture.0.join("animation.apng"),
        encode_timed_frames(2, 1, &frames, &[80, 160, 0]).unwrap(),
    )
    .unwrap();
    let mut backend = backend(&fixture);
    for index in [0, 1, 2, 0, 2, 1] {
        let result = backend
            .decode(&picture_selection("animation.apng", index), &|| false)
            .unwrap();
        assert_eq!(result.image.rgba, frames[index]);
        assert_eq!(result.metadata.frame_duration_ms, Some([80, 160, 0][index]));
        assert_eq!(result.metadata.count, 3);
    }
}

#[test]
fn mask_channels_are_opaque_data_and_must_match_picture_geometry_and_frames() {
    let fixture = Fixture::with_startup_archives();
    write_picture(&fixture, "a.png", &[[200, 100, 50, 128].repeat(2)]);
    write_picture(&fixture, "a.mask.png", &[[220, 160, 70, 100].repeat(2)]);
    let mut backend = backend(&fixture);
    for (view, value) in [
        (PictureView::MaskRed, 220),
        (PictureView::MaskGreen, 160),
        (PictureView::MaskBlue, 70),
        (PictureView::MaskAlpha, 100),
    ] {
        let mut selection = picture_selection("a.png", 0);
        selection.options.picture_view = view;
        let result = backend.decode(&selection, &|| false).unwrap();
        assert_eq!(result.image.rgba, [value, value, value, 255].repeat(2));
        assert!(result.metadata.view_note.contains("a.mask.png"));
    }
    drop(backend);
    write_picture(
        &fixture,
        "a.mask.png",
        &[[220, 160, 70, 255].repeat(2), [1, 2, 3, 255].repeat(2)],
    );
    let mut backend = super::backend(&fixture);
    let mut selected = picture_selection("a.png", 0);
    selected.options.picture_view = PictureView::MaskRed;
    assert!(
        backend
            .decode(&selected, &|| false)
            .err()
            .unwrap()
            .to_string()
            .contains("帧数")
    );
    selected.options.picture_view = PictureView::Color;
    assert!(
        backend.decode(&selected, &|| false).is_ok(),
        "bad companion mask must not disable raw picture inspection"
    );
}

#[test]
fn picture_stream_cache_is_scoped_to_the_current_selection() {
    let fixture = Fixture::with_startup_archives();
    for name in ["a.png", "b.png"] {
        write_picture(&fixture, name, &[[1, 2, 3, 255].repeat(2)]);
    }
    let mut backend = backend(&fixture);
    for name in ["a.png", "b.png", "a.png"] {
        backend
            .decode(&picture_selection(name, 0), &|| false)
            .unwrap();
        assert_eq!(backend.cached_picture_names(), [name]);
    }
    backend
        .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
        .unwrap();
    assert!(backend.cached_picture_names().is_empty());
}

#[test]
fn apng_is_materialized_from_an_additional_resource_directory() {
    let fixture = Fixture::with_startup_archives();
    let extra = fixture.0.join("extras");
    fs::create_dir(&extra).unwrap();
    let bytes = encode_frames(2, 1, &[[1, 2, 3, 255].repeat(2)]).unwrap();
    fs::write(extra.join("test.apng"), &bytes).unwrap();
    let source = PreviewSource {
        resources: Some(MapResources {
            directories: vec![ResourcePath::map(&extra)],
            ..Default::default()
        }),
        ..source(&fixture)
    };
    let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    let result = backend
        .decode(&picture_selection("test.apng", 0), &|| false)
        .unwrap();
    assert_eq!(result.image.rgba, [1, 2, 3, 255].repeat(2));
}

#[test]
fn picture_pair_budget_counts_both_cached_and_returned_canvases_before_allocation() {
    let fixture = Fixture::with_startup_archives();
    let bytes = encode_frames(2, 1, &[[1, 2, 3, 255].repeat(2)]).unwrap();
    fs::write(fixture.0.join("pair.png"), &bytes).unwrap();
    fs::write(fixture.0.join("pair.mask.png"), &bytes).unwrap();
    // Two VFS snapshots, admitted streams, returned frames and backup peaks.
    let plan = super::super::backend::picture::PicturePlan::read(
        &bytes,
        PreviewLimits::default(),
        &|| false,
    )
    .unwrap();
    let pair_peak =
        2 * (bytes.len() + plan.retained_bytes + plan.canvas_bytes + plan.temporary_bytes);
    let mut selected = picture_selection("pair.png", 0);
    selected.options.picture_view = PictureView::MaskRed;
    let mut insufficient = Backend::open(
        &source(&fixture),
        PreviewLimits {
            max_cached_bytes: pair_peak - 1,
            ..PreviewLimits::default()
        },
        &|| false,
    )
    .unwrap();
    assert!(insufficient.decode(&selected, &|| false).is_err());
    assert!(
        insufficient.cached_picture_names().is_empty(),
        "pair budget must fail before constructing even the main compositor"
    );
    selected.options.picture_view = PictureView::Color;
    assert!(insufficient.decode(&selected, &|| false).is_ok());
    let mut exact = Backend::open(
        &source(&fixture),
        PreviewLimits {
            max_cached_bytes: pair_peak,
            ..PreviewLimits::default()
        },
        &|| false,
    )
    .unwrap();
    selected.options.picture_view = PictureView::MaskRed;
    for _ in 0..3 {
        assert_eq!(
            exact.decode(&selected, &|| false).unwrap().image.rgba,
            [1, 1, 1, 255].repeat(2)
        );
    }
}

#[test]
fn raster_formats_decode_from_mix_and_loose_files_keep_precedence() {
    let fixture = Fixture::with_startup_archives();
    let entries: std::collections::BTreeMap<i32, Vec<u8>> = [
        (
            "packed.png",
            encode_frames(2, 1, &[[9, 8, 7, 128].repeat(2)]).unwrap(),
        ),
        (
            "packed.mask.png",
            encode_frames(2, 1, &[[130, 30, 20, 255].repeat(2)]).unwrap(),
        ),
        (
            "packed.webp",
            test_webp([2, 1], &[([0, 0, 2, 1], 50, [12, 23, 34, 255].repeat(2))]),
        ),
        (
            "fallback.webp",
            test_webp([2, 1], &[([0, 0, 2, 1], 50, [9, 20, 30, 255].repeat(2))]),
        ),
        (
            "packed.pcx",
            encode_direct_rgb(2, 1, &[11, 22, 33, 44, 55, 66]).unwrap(),
        ),
    ]
    .into_iter()
    .map(|(name, bytes)| (vera20k_core::assets::mix_hash::mix_hash(name), bytes))
    .collect();
    let mut archive = (entries.len() as u16).to_le_bytes().to_vec();
    archive.extend((entries.values().map(Vec::len).sum::<usize>() as u32).to_le_bytes());
    let mut offset = 0u32;
    for (id, bytes) in &entries {
        archive.extend(id.to_le_bytes());
        archive.extend(offset.to_le_bytes());
        archive.extend((bytes.len() as u32).to_le_bytes());
        offset += bytes.len() as u32;
    }
    for bytes in entries.values() {
        archive.extend(bytes);
    }
    // Both archives contain the names. Only the higher-priority copy should
    // appear, including when a PNG hint resolves to an archived WebP.
    fs::write(fixture.0.join("cache.mix"), &archive).unwrap();
    fs::write(fixture.0.join("cachemd.mix"), archive).unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[Packed]\nImage=packed.png\nIcon=packed.pcx\nOther=packed.webp\nPicture=fallback.png\n",
    )
    .unwrap();
    let mut backend = backend(&fixture);
    for (name, kind, expected) in [
        ("packed.png", AssetKind::Picture, [9, 8, 7, 128].repeat(2)),
        (
            "packed.webp",
            AssetKind::Picture,
            [12, 23, 34, 255].repeat(2),
        ),
        (
            "fallback.png",
            AssetKind::Picture,
            [9, 20, 30, 255].repeat(2),
        ),
        (
            "packed.pcx",
            AssetKind::Pcx,
            vec![11, 22, 33, 255, 44, 55, 66, 255],
        ),
    ] {
        let result = backend
            .decode(&selection(kind, name, 0), &|| false)
            .unwrap();
        assert_eq!(result.image.rgba, expected);
        let entry = backend
            .catalog
            .entries
            .iter()
            .find(|e| e.name == name)
            .unwrap();
        assert_eq!(
            entry.source,
            CatalogSource::Mix(result.metadata.source.as_str().into())
        );
        assert!(
            result
                .metadata
                .source
                .to_lowercase()
                .contains("cachemd.mix")
        );
    }
    let mut mask = picture_selection("packed.png", 0);
    mask.options.picture_view = PictureView::MaskRed;
    assert_eq!(
        backend.decode(&mask, &|| false).unwrap().image.rgba,
        [130, 130, 130, 255].repeat(2)
    );
    drop(backend);
    write_picture(&fixture, "packed.png", &[[88, 77, 66, 255].repeat(2)]);
    let mut backend = super::backend(&fixture);
    assert_eq!(
        backend
            .catalog
            .search("packed.png", None)
            .next()
            .unwrap()
            .source,
        CatalogSource::Loose
    );
    assert_eq!(
        backend
            .decode(&picture_selection("packed.png", 0), &|| false)
            .unwrap()
            .image
            .rgba,
        [88, 77, 66, 255].repeat(2)
    );
}

#[test]
fn tmp_depth_inspection_needs_no_external_palette_in_single_or_whole_mode() {
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let fixture = Fixture::with_startup_archives();
    fs::remove_file(fixture.0.join("isotem.pal")).unwrap();
    let mut backend = backend(&fixture);
    let mut selected = selection(AssetKind::Tmp, "clear01.tem", 0);
    selected.palette = PaletteSelection::Named("not-even-a-valid-name/../palette".into());
    selected.options.tmp_depth = true;
    for whole in [false, true] {
        selected.options.tmp_template = whole;
        let loaded = backend.decode(&selected, &|| false).unwrap();
        assert_eq!(loaded.metadata.palette, "Z bytes (no palette)");
        let english_note = loaded.metadata.view_note.to_string();
        {
            let _chinese = ra2_map_i18n::enter(ra2_map_i18n::Language::Chinese);
            assert_eq!(loaded.metadata.palette, "Z 深度值（无调色板）");
            assert!(loaded.metadata.view_note.contains("TMP 深度图"));
            assert_eq!(loaded.metadata.name, "clear01.tem");
        }
        assert_eq!(loaded.metadata.view_note.as_str(), english_note);
        assert!(
            loaded
                .image
                .rgba
                .as_chunks::<4>()
                .0
                .contains(&[0, 0, 0, 255])
        );
    }
}

#[test]
fn png_sanitized_pair_admission_counts_raw_sources_and_never_constructs_partial_pair() {
    use super::super::backend::picture::{PicturePlan, STREAM_CONSTRUCTIONS};
    use crate::picture_input::test_support::{metadata_bomb, with_metadata};
    let fixture = Fixture::with_startup_archives();
    let clean = encode_frames(2, 1, &[[10, 20, 30, 255].repeat(2)]).unwrap();
    let dirty = with_metadata(&clean, &metadata_bomb());
    fs::write(fixture.0.join("budget.png"), &dirty).unwrap();
    fs::write(fixture.0.join("budget.mask.png"), &dirty).unwrap();
    let plan = PicturePlan::read(&dirty, PreviewLimits::default(), &|| false).unwrap();
    let pair_peak =
        2 * (dirty.len() + plan.retained_bytes + plan.canvas_bytes + plan.temporary_bytes);
    let selected = {
        let mut value = picture_selection("budget.png", 0);
        value.options.picture_view = PictureView::MaskRed;
        value
    };
    let mut tight = Backend::open(
        &source(&fixture),
        PreviewLimits {
            max_cached_bytes: pair_peak - 1,
            ..PreviewLimits::default()
        },
        &|| false,
    )
    .unwrap();
    let before = STREAM_CONSTRUCTIONS.with(std::cell::Cell::get);
    for _ in 0..3 {
        let error = tight.decode(&selected, &|| false).err().unwrap();
        assert!(error.to_string().contains("预算"), "{error:#}");
        assert!(tight.cached_picture_names().is_empty());
        assert_eq!(STREAM_CONSTRUCTIONS.with(std::cell::Cell::get), before);
    }
    let mut exact = Backend::open(
        &source(&fixture),
        PreviewLimits {
            max_cached_bytes: pair_peak,
            ..PreviewLimits::default()
        },
        &|| false,
    )
    .unwrap();
    for _ in 0..3 {
        let loaded = exact.decode(&selected, &|| false).unwrap();
        assert_eq!(loaded.image.rgba, [10, 10, 10, 255].repeat(2));
        assert_eq!(loaded.metadata.name, "budget.png");
        assert_eq!(loaded.metadata.resolved_name, "budget.png");
    }
    assert_eq!(STREAM_CONSTRUCTIONS.with(std::cell::Cell::get), before + 2);
}

#[test]
fn metadata_apng_mask_channels_and_backward_seeks_match_clean_engine_frames() {
    use super::super::backend::picture::tests::complex_apng;
    use crate::picture_input::test_support::{metadata_bomb, with_metadata};
    use vera20k_core::assets::picture_file::FrameStream;
    let fixture = Fixture::with_startup_archives();
    let clean = complex_apng(true);
    let dirty = with_metadata(&clean, &metadata_bomb());
    fs::write(fixture.0.join("motion.apng"), &dirty).unwrap();
    fs::write(fixture.0.join("motion.mask.png"), &dirty).unwrap();
    let mut engine = FrameStream::new(&clean).unwrap();
    let frames: Vec<_> = (0..4)
        .map(|_| {
            let pixels = engine.next_frame().unwrap().unwrap().to_vec();
            (pixels, engine.delay_ms())
        })
        .collect();
    let mut backend = backend(&fixture);
    for (view, channel) in [
        (PictureView::MaskRed, 0),
        (PictureView::MaskGreen, 1),
        (PictureView::MaskBlue, 2),
        (PictureView::MaskAlpha, 3),
    ] {
        for index in [0, 3, 2, 0, 1, 3, 1] {
            let mut selected = picture_selection("motion.apng", index);
            selected.options.picture_view = view;
            let actual = backend.decode(&selected, &|| false).unwrap();
            let expected: Vec<_> = frames[index]
                .0
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[channel], p[channel], p[channel], 255])
                .collect();
            assert_eq!(actual.image.rgba, expected);
            assert_eq!(actual.metadata.frame_duration_ms, frames[index].1);
            assert_eq!(actual.metadata.count, 4);
        }
    }
    let mut selected = picture_selection("motion.apng", 1);
    selected.options.picture_view = PictureView::MaskRed;
    assert!(backend.decode(&selected, &|| true).is_err());
    assert_eq!(
        backend.decode(&selected, &|| false).unwrap().metadata.index,
        1
    );
    selected.options.picture_view = PictureView::Color;
    assert_eq!(
        backend.decode(&selected, &|| false).unwrap().image.rgba,
        frames[1].0
    );
}

#[test]
fn png_warm_frames_reuse_admission_plan_instead_of_rescanning_source() {
    use crate::picture_input::{
        SCANS,
        test_support::{metadata_bomb, with_metadata},
    };
    let fixture = Fixture::with_startup_archives();
    let frames = [
        [1, 2, 3, 255].repeat(2),
        [4, 5, 6, 127].repeat(2),
        [7, 8, 9, 255].repeat(2),
    ];
    let clean = encode_timed_frames(2, 1, &frames, &[0, 17, 33]).unwrap();
    fs::write(
        fixture.0.join("warm.apng"),
        with_metadata(&clean, &metadata_bomb()),
    )
    .unwrap();
    let mut backend = backend(&fixture);
    backend
        .decode(&picture_selection("warm.apng", 0), &|| false)
        .unwrap();
    let scans = SCANS.with(std::cell::Cell::get);
    for index in [1, 2, 0, 2, 1, 1, 0, 1, 2, 0] {
        let frame = backend
            .decode(&picture_selection("warm.apng", index), &|| false)
            .unwrap();
        assert_eq!(frame.image.rgba, frames[index]);
        assert_eq!(
            SCANS.with(std::cell::Cell::get),
            scans,
            "warm playback and backward seek must not scan the source again"
        );
    }
}

#[test]
fn manager_reopen_invalidates_same_shape_same_length_picture_plan_and_pixels() {
    use super::super::backend::picture::PicturePlan;
    use crate::picture_input::{SCANS, test_support::custom_png};
    let fixture = Fixture::with_startup_archives();
    let a = custom_png(2, 8, 6, 0, &[], &[0, 1, 2, 3, 255, 1, 2, 3, 255]);
    let b = custom_png(2, 8, 6, 0, &[], &[0, 9, 8, 7, 255, 9, 8, 7, 255]);
    assert_ne!(a, b);
    assert_eq!(a.len(), b.len());
    assert_eq!(
        PicturePlan::read(&a, PreviewLimits::default(), &|| false).unwrap(),
        PicturePlan::read(&b, PreviewLimits::default(), &|| false).unwrap(),
        "a plan is deliberately not a content fingerprint"
    );
    let name = "snapshot.png";
    fs::write(fixture.0.join(name), &a).unwrap();
    let mut backend = backend(&fixture);
    let selected = picture_selection(name, 0);
    let first = backend.decode(&selected, &|| false).unwrap().image.rgba;
    assert_eq!(first, [1, 2, 3, 255].repeat(2));
    fs::write(fixture.0.join(name), &b).unwrap();
    let scans = SCANS.with(std::cell::Cell::get);
    assert_eq!(
        backend.decode(&selected, &|| false).unwrap().image.rgba,
        first,
        "one manager owns one immutable first-read snapshot"
    );
    assert_eq!(SCANS.with(std::cell::Cell::get), scans);
    backend.reopen_sources().unwrap();
    assert!(backend.cached_picture_names().is_empty());
    assert_eq!(
        backend.decode(&selected, &|| false).unwrap().image.rgba,
        [9, 8, 7, 255].repeat(2)
    );
    assert!(SCANS.with(std::cell::Cell::get) > scans);
}
