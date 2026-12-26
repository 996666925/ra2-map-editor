use super::*;
use super::{backend::Backend, worker::PreviewService};
use crate::{
    map_resources::{MapResources, ResourcePath},
    resource_view::ResourceView,
    test_support::Fixture,
};
use std::{
    fs,
    sync::mpsc,
    time::{Duration, Instant},
};

fn source(fixture: &Fixture) -> PreviewSource {
    PreviewSource {
        directory: fixture.0.clone(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    }
}

#[test]
#[ignore = "requires a stock Yuri's Revenge installation and the locked engine ICE pack in RA2_DIR"]
fn bundled_ice_preview_catalog_decodes_pinned_snow_tiles() {
    let directory = std::env::var_os("RA2_DIR").expect("RA2_DIR required");
    let mut source = PreviewSource {
        directory: directory.into(),
        resources: None,
        theater: "SNOW".into(),
        bundled_ice: true,
        revision: String::new(),
    };
    let backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    for name in ["vric101.sno", "vric201.sno", "vric301.sno", "vrish01.sno"] {
        assert!(
            backend
                .catalog
                .search(name, None)
                .any(|entry| entry.name.eq_ignore_ascii_case(name)),
            "bundled ICE catalog omitted {name}"
        );
    }
    drop(backend);
    source.bundled_ice = false;
    let ordinary = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    assert!(
        !ordinary
            .catalog
            .search("vric101.sno", None)
            .any(|entry| entry.name.eq_ignore_ascii_case("vric101.sno"))
    );
    source.bundled_ice = true;
    let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    let mut selection = selection(AssetKind::Tmp, "vric101.sno", usize::MAX);
    selection.palette = PaletteSelection::Iso;
    let loaded = backend.decode(&selection, &|| false).unwrap();
    assert_eq!(loaded.metadata.name, "vric101.sno");
    assert_eq!(loaded.metadata.kind, AssetKind::Tmp);
    assert!(loaded.image.width > 0 && loaded.image.height > 0);
}

fn selection(kind: AssetKind, name: &str, index: usize) -> PreviewSelection {
    PreviewSelection {
        kind,
        name: name.into(),
        index,
        options: Default::default(),
        palette: if kind == AssetKind::Tmp {
            PaletteSelection::Iso
        } else {
            PaletteSelection::Unit
        },
    }
}
fn backend(fixture: &Fixture) -> Backend {
    let mut backend = Backend::open(&source(fixture), PreviewLimits::default(), &|| false).unwrap();
    backend.set_picture_factory(Arc::new(isolated_picture_tests::TestFactory::default()));
    backend
}
fn request(source: PreviewSource, action: PreviewAction) -> PreviewRequest {
    PreviewRequest {
        mix: Default::default(),
        source,
        refresh: false,
        action,
    }
}
fn receive(service: &PreviewService) -> PreviewResponse {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Some(response) = service.try_recv().unwrap() {
            return response;
        }
        assert!(Instant::now() < deadline, "preview worker timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn loaded(response: PreviewResponse) -> Loaded {
    match response.result.unwrap() {
        PreviewOutput::Loaded(loaded) => *loaded,
        _ => panic!("expected decoded resource"),
    }
}
fn sparse_tmp(fixture: &Fixture) {
    let original = fs::read(fixture.0.join("clear01.tem")).unwrap();
    let mut bytes = Vec::new();
    for word in [3u32, 1, 4, 2, 0, 28, 0] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend_from_slice(&original[20..]);
    fs::write(fixture.0.join("sparse.tem"), bytes).unwrap();
}
fn two_frame_shp(fixture: &Fixture, empty_second: bool) {
    let original = fs::read(fixture.0.join("gi.shp")).unwrap();
    let mut bytes = original[..8].to_vec();
    bytes[6..8].copy_from_slice(&2u16.to_le_bytes());
    let mut first = original[8..32].to_vec();
    first[20..24].copy_from_slice(&56u32.to_le_bytes());
    let mut second = first.clone();
    // A zero-dimension frame with no data is valid; a nonempty frame with
    // zero data_offset is corrupt. Neither may disable the healthy first frame.
    second[20..24].fill(0);
    if empty_second {
        second[4..8].fill(0);
    }
    bytes.extend(first);
    bytes.extend(second);
    bytes.extend_from_slice(&original[32..]);
    fs::write(fixture.0.join("two.shp"), bytes).unwrap();
}

#[test]
fn mix_library_opens_anonymous_and_shadowed_members_without_changing_normal_lookup() {
    use vera20k_core::assets::mix_archive::test_support::make_new_format_mix_bytes;
    let fixture = Fixture::with_startup_archives();
    let mut shp = fs::read(fixture.0.join("gi.shp")).unwrap();
    shp[32] = 2;
    let mix = make_new_format_mix_bytes(&[
        ("gi.shp", &shp),
        ("unknown-name.shp", &shp),
        ("named.shp", &shp),
        ("local mix database.dat", b"named.shp\0"),
        ("ignore.ini", b"[General]\n"),
    ]);
    let path = fixture.0.join("extras.mix");
    fs::write(&path, mix).unwrap();
    let mut b = backend(&fixture);
    let entries = &b.catalog.mixes["extras.mix"];
    assert_eq!(entries.len(), 3, "{entries:?}");
    let anon = entries
        .iter()
        .find(|e| e.name.starts_with('#'))
        .unwrap()
        .name
        .clone();
    assert!(b.catalog.search("named.shp", None).next().is_none());
    for name in ["gi.shp", &anon, "named.shp"] {
        b.select_member(Some(&("extras.mix".into(), name.into())))
            .unwrap();
        b.reopen_sources().unwrap();
        let loaded = b
            .decode(&selection(AssetKind::Shp, name, 0), &|| false)
            .unwrap();
        assert_eq!(loaded.indices, [2, 0]);
        assert_eq!(loaded.metadata.source, "extras.mix");
    }
    b.select_member(None).unwrap();
    assert_eq!(
        b.decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
            .unwrap()
            .indices,
        [1, 0]
    );
}

#[test]
fn mix_library_standalone_shp_uses_grayscale_if_palette_is_missing() {
    use vera20k_core::assets::mix_archive::test_support::make_new_format_mix_bytes;
    let fixture = Fixture::with_startup_archives();
    let mut source = source(&fixture);
    source.directory.clear();
    let path = fixture.0.join("images.mix");
    let shp = fs::read(fixture.0.join("gi.shp")).unwrap();
    fs::write(&path, make_new_format_mix_bytes(&[("gi.shp", &shp)])).unwrap();
    let mut backend =
        Backend::open_with_mix(&source, Some(&path), PreviewLimits::default(), &|| false).unwrap();
    backend
        .select_member(Some(&(path.to_string_lossy().into(), "gi.shp".into())))
        .unwrap();
    let mut request = selection(AssetKind::Shp, "gi.shp", 0);
    assert_eq!(backend.decode(&request, &|| false).unwrap().indices, [1, 0]);
    request.palette = PaletteSelection::Named("missing.pal".into());
    assert!(backend.decode(&request, &|| false).is_err());
}

#[test]
#[ignore = "requires a Yuri's Revenge installation in RA2_DIR"]
fn mix_library_installed_archives() {
    let source = PreviewSource {
        directory: std::env::var_os("RA2_DIR").unwrap().into(),
        resources: None,
        theater: "TEMPERATE".into(),
        bundled_ice: false,
        revision: String::new(),
    };
    let start = Instant::now();
    let mut b = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    eprintln!(
        "catalog: {:?}, {} known, {} mixes, truncated={}",
        start.elapsed(),
        b.catalog.entries.len(),
        b.catalog.mixes.len(),
        b.catalog.truncated
    );
    for name in ["ra2.mix", "ra2md.mix"] {
        let entries = &b.catalog.mixes[name];
        eprintln!(
            "{name}: {} assets, {} anonymous",
            entries.len(),
            entries.iter().filter(|e| e.name.starts_with('#')).count()
        );
        assert!(entries.iter().any(
            |entry| matches!(&entry.source, CatalogSource::Mix(leaf) if leaf.contains(" -> "))
        ));
    }
    assert!(!b.catalog.truncated);
    for anonymous in [false, true] {
        let entry = b.catalog.mixes["ra2.mix"]
            .iter()
            .find(|e| e.kind == AssetKind::Shp && e.name.starts_with('#') == anonymous)
            .unwrap();
        let CatalogSource::Mix(source) = entry.source.clone() else {
            panic!("missing archive")
        };
        let name = entry.name.clone();
        b.select_member(Some(&(source.clone(), name.clone())))
            .unwrap();
        let loaded = b
            .decode(&selection(AssetKind::Shp, &name, 0), &|| false)
            .unwrap();
        assert_eq!(loaded.metadata.source, source.as_ref());
        eprintln!("{source} / {name} -> {:?}", loaded.canvas);
    }
    let path = source.directory.join("ra2.mix");
    let mut standalone = source;
    standalone.directory.clear();
    let mut single =
        Backend::open_with_mix(&standalone, Some(&path), PreviewLimits::default(), &|| {
            false
        })
        .unwrap();
    let root = path.to_string_lossy();
    let entries = &single.catalog.mixes[root.as_ref()];
    eprintln!("standalone ra2.mix: {} assets", entries.len());
    let child: Arc<str> = format!("{root} -> conquer.mix").into();
    assert!(single.catalog.mixes.contains_key(&child));
    single
        .select_member(Some(&(child.clone(), "120mm.shp".into())))
        .unwrap();
    let loaded = single
        .decode(&selection(AssetKind::Shp, "120mm.shp", 0), &|| false)
        .unwrap();
    assert_eq!(loaded.metadata.source, child.as_ref());
}

#[test]
fn catalog_is_known_names_sorted_deduplicated_searchable_and_typed() {
    let fixture = Fixture::with_startup_archives();
    let backend = backend(&fixture);
    let catalog = &backend.catalog;
    assert!(
        catalog
            .entries
            .windows(2)
            .all(|pair| pair[0].name < pair[1].name)
    );
    assert_eq!(
        catalog
            .search("CLEAR", Some(AssetKind::Tmp))
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["clear01.tem"]
    );
    assert_eq!(catalog.search("gi", Some(AssetKind::Shp)).count(), 1);
    assert!(
        catalog
            .search("unittem", Some(AssetKind::Palette))
            .next()
            .is_some()
    );
    assert!(catalog.search("gi", Some(AssetKind::Tmp)).next().is_none());
    assert!(
        catalog
            .notes
            .iter()
            .any(|note| note.to_string().contains("不是完整 MIX"))
    );
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    assert!(
        catalog
            .notes
            .iter()
            .any(|note| note.to_string().contains("known names"))
    );
}

#[test]
fn catalog_filters_game_data_in_install_and_mounted_directories() {
    let fixture = Fixture::with_startup_archives();
    let overlay = Fixture::new();
    let nested = overlay.0.join("nested");
    fs::create_dir(&nested).unwrap();
    let shp = fs::read(fixture.0.join("gi.shp")).unwrap();
    for directory in [&fixture.0, &overlay.0, &nested] {
        for extension in [
            "fnt", "hva", "vpl", "csf", "ini", "txt", "mix", "map", "mpr", "yrm", "mmx", "yro",
            "wasm",
        ] {
            // A valid SHP payload must not turn an excluded filename into a preview.
            // Keep the archive valid because mounting still belongs to the VFS.
            let bytes = if extension == "mix" {
                &[0u8; 10][..]
            } else {
                &shp
            };
            fs::write(
                directory.join(format!("data.{}", extension.to_ascii_uppercase())),
                bytes,
            )
            .unwrap();
        }
        fs::write(directory.join("resource.shp"), &shp).unwrap();
        for extension in [
            "png", "glb", "wav", "aud", "opus", "bag", "idx", "bik", "webm",
        ] {
            fs::write(directory.join(format!("resource.{extension}")), &shp).unwrap();
        }
    }
    let mut selected_source = source(&fixture);
    selected_source.resources = Some(MapResources {
        directories: vec![ResourcePath::map(overlay.0.clone())],
        ..Default::default()
    });
    let mut backend = Backend::open(&selected_source, PreviewLimits::default(), &|| false).unwrap();
    let catalog = backend.catalog.clone();
    for prefix in ["", "nested/"] {
        for extension in [
            "fnt", "hva", "vpl", "csf", "ini", "txt", "mix", "map", "mpr", "yrm", "mmx", "yro",
            "wasm",
        ] {
            let name = format!("{prefix}data.{extension}");
            assert!(catalog.search(&name, None).next().is_none(), "{name}");
        }
    }
    // The engine's ordinary resource resolver lists top-level names. Nested
    // files stay available through the explicit install-file mounting API.
    for extension in [
        "shp", "png", "glb", "wav", "aud", "opus", "bag", "idx", "bik", "webm",
    ] {
        let name = format!("resource.{extension}");
        assert!(
            catalog.entries.iter().any(|entry| entry.name == name),
            "{name}"
        );
    }
    let view =
        ResourceView::open(&fixture.0, selected_source.resources.as_ref(), &|| false).unwrap();
    let manager = view.manager().unwrap();
    assert_eq!(
        manager.read_install_file("nested/resource.shp").unwrap(),
        shp
    );
    assert_eq!(manager.read_install_file("nested/data.hva").unwrap(), shp);
    assert!(
        catalog
            .entries
            .iter()
            .all(|entry| entry.name != "temperatmd.ini")
    );
    assert!(!catalog.truncated);
    // The data files remain usable for discovery and actual resources still decode.
    let loaded = backend
        .decode(&selection(AssetKind::Shp, "resource.shp", 0), &|| false)
        .unwrap();
    assert_eq!(loaded.indices, [1, 0]);
    assert_eq!(loaded.metadata.kind, AssetKind::Shp);
}

#[test]
fn valid_shp_does_not_require_tmp_theater_ini_or_iso_palette() {
    let fixture = Fixture::with_startup_archives();
    for name in ["clear01.tem", "temperatmd.ini", "isotem.pal"] {
        fs::remove_file(fixture.0.join(name)).unwrap();
    }
    let mut backend = backend(&fixture);
    let image = backend
        .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
        .unwrap();
    assert_eq!(image.canvas, [4, 4]);
    assert_eq!(image.metadata.actual_size, [2, 1]);
    assert_eq!(image.image.info.offset, [1, 2]);
    assert_eq!(image.indices, [1, 0]);
    assert_eq!(&image.image.rgba[..4], &[60, 80, 100, 255]);
    assert_eq!(image.image.rgba[7], 0);
    assert!(!image.metadata.source.is_empty());
    assert_eq!(image.metadata.palette, "unittem.pal");
    assert!(!image.metadata.palette_source.is_empty());
    assert!(Arc::ptr_eq(&image.catalog, &backend.catalog));
}

#[test]
fn valid_tmp_does_not_require_shp_or_unit_palette_and_keeps_diamond_zero_opaque() {
    let fixture = Fixture::with_startup_archives();
    fs::remove_file(fixture.0.join("gi.shp")).unwrap();
    fs::remove_file(fixture.0.join("unittem.pal")).unwrap();
    let image = backend(&fixture)
        .decode(&selection(AssetKind::Tmp, "clear01.tem", 0), &|| false)
        .unwrap();
    assert_eq!(image.canvas, [4, 2]);
    assert_eq!(image.metadata.available_indices, [0]);
    assert_eq!(image.indices.len(), 8);
    assert_eq!(image.image.rgba[3], 255); // index 0 inside the diamond
    assert_eq!(image.image.rgba[19], 0); // index 0 outside the diamond
}

#[test]
fn sparse_tmp_defaults_to_first_nonempty_and_exposes_available_indices() {
    let fixture = Fixture::with_startup_archives();
    sparse_tmp(&fixture);
    let mut backend = backend(&fixture);
    for initial in [0, usize::MAX, 1] {
        let image = backend
            .decode(&selection(AssetKind::Tmp, "sparse.tem", initial), &|| false)
            .unwrap();
        assert_eq!(image.metadata.count, 3);
        assert_eq!(image.metadata.available_indices, [1]);
        assert_eq!(image.metadata.index, 1);
        assert_eq!(image.image.info.index, 1);
    }
    assert!(
        backend
            .decode(&selection(AssetKind::Tmp, "sparse.tem", 2), &|| false)
            .is_err()
    );
}

#[test]
fn tmp_extra_uses_full_composite_canvas_and_zero_image_origin() {
    let fixture = Fixture::with_startup_archives();
    let mut bytes = fs::read(fixture.0.join("clear01.tem")).unwrap();
    // Header starts at 20. Extra starts 56 bytes into that cell, at (-2,-1).
    for (position, value) in [
        (8, 56u32),
        (20, (-2i32) as u32),
        (24, (-1i32) as u32),
        (28, 2),
        (32, 2),
        (36, 1),
    ] {
        bytes[20 + position..24 + position].copy_from_slice(&value.to_le_bytes());
    }
    bytes.extend([1u8; 4]);
    fs::write(fixture.0.join("extra.tem"), bytes).unwrap();
    let image = backend(&fixture)
        .decode(&selection(AssetKind::Tmp, "extra.tem", 0), &|| false)
        .unwrap();
    assert_eq!(image.canvas, [6, 3]);
    assert_eq!(image.metadata.canvas_size, image.canvas);
    assert_eq!(image.metadata.actual_size, image.canvas);
    assert_eq!(image.metadata.offset, [-2, -1]);
    assert_eq!(image.image.info.offset, [0, 0]);
    assert_eq!(image.image.rgba.len(), 6 * 3 * 4);
}

#[test]
fn shp_empty_frames_are_playable_with_full_file_canvas() {
    let fixture = Fixture::with_startup_archives();
    two_frame_shp(&fixture, true);
    let image = backend(&fixture)
        .decode(&selection(AssetKind::Shp, "two.shp", 1), &|| false)
        .unwrap();
    assert_eq!(image.canvas, [4, 4]);
    assert_eq!(image.metadata.actual_size, [0, 0]);
    assert_eq!(image.metadata.available_indices, [0, 1]);
    assert_eq!(image.metadata.count, 2);
    assert!(image.metadata.empty);
    assert_eq!((image.image.width, image.image.height), (1, 1));
    assert_eq!(image.image.rgba, [0; 4]);
    assert_eq!(image.indices, [0]);
    assert_eq!(image.image.info.offset, [1, 2]);
}

#[test]
fn shp_only_selected_frame_is_decoded_and_error_is_recoverable() {
    let fixture = Fixture::with_startup_archives();
    two_frame_shp(&fixture, false);
    let mut backend = backend(&fixture);
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "two.shp", 0), &|| false)
            .is_ok()
    );
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "two.shp", 1), &|| false)
            .is_err()
    );
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "two.shp", 0), &|| false)
            .is_ok()
    );
}

#[test]
fn explicit_theater_palette_and_named_palette_have_correct_pixels_and_sources() {
    let fixture = Fixture::with_startup_archives();
    let mut alternate = vec![0u8; 768];
    alternate[3..6].copy_from_slice(&[2, 3, 4]);
    for name in ["unitsno.pal", "uniturb.pal"] {
        fs::write(fixture.0.join(name), &alternate).unwrap();
    }
    let mut source = source(&fixture);
    for (theater, expected) in [
        ("TEMPERATE", "unittem.pal"),
        ("SNOW", "unitsno.pal"),
        ("URBAN", "uniturb.pal"),
    ] {
        source.theater = theater.into();
        let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
        let image = backend
            .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
            .unwrap();
        assert_eq!(image.metadata.palette, expected);
        let rgba = if theater == "TEMPERATE" {
            [60, 80, 100, 255]
        } else {
            [8, 12, 16, 255]
        };
        assert_eq!(&image.image.rgba[..4], &rgba);
    }
    let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    let mut named = selection(AssetKind::Shp, "gi.shp", 0);
    named.palette = PaletteSelection::Named("unittem.pal".into());
    let image = backend.decode(&named, &|| false).unwrap();
    assert_eq!(image.image.info.palette, "unittem.pal");
    assert_eq!(&image.image.rgba[..4], &[60, 80, 100, 255]);
}

#[test]
fn palette_preview_is_opaque_16_by_16_with_all_indices() {
    let fixture = Fixture::with_startup_archives();
    let image = backend(&fixture)
        .decode(&selection(AssetKind::Palette, "unittem.pal", 0), &|| false)
        .unwrap();
    assert_eq!(image.canvas, [16, 16]);
    assert_eq!(image.indices, (0..=255).collect::<Vec<u8>>());
    assert!(
        image
            .image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pixel| pixel[3] == 255)
    );
}

#[test]
fn decode_failure_preserves_catalog_and_later_request_succeeds() {
    let fixture = Fixture::with_startup_archives();
    let service = PreviewService::new(egui::Context::default()).unwrap();
    let first = service
        .request(request(
            source(&fixture),
            PreviewAction::Decode(selection(AssetKind::Shp, "missing.shp", 0)),
        ))
        .unwrap();
    let response = receive(&service);
    assert_eq!(response.id, first);
    assert!(response.result.is_err());
    let catalog = response.catalog.unwrap();
    service
        .request(request(
            source(&fixture),
            PreviewAction::Decode(selection(AssetKind::Shp, "gi.shp", 0)),
        ))
        .unwrap();
    let image = loaded(receive(&service));
    assert!(Arc::ptr_eq(&catalog, &image.catalog)); // installation/catalog reused
}

#[test]
fn applied_config_clone_wins_without_reading_sidecar_and_revision_must_match() {
    let fixture = Fixture::with_startup_archives();
    let overlay = Fixture::new();
    let mut palette = vec![0u8; 768];
    palette[3..6].copy_from_slice(&[5, 6, 7]);
    fs::write(overlay.0.join("unittem.pal"), palette).unwrap();
    let mut source = source(&fixture);
    source.resources = Some(MapResources {
        directories: vec![ResourcePath::map(overlay.0.clone())],
        ..Default::default()
    });
    let view = ResourceView::open(&source.directory, source.resources.as_ref(), &|| false).unwrap();
    source.revision = view.revision.id();
    let mut backend = Backend::open(&source, PreviewLimits::default(), &|| false).unwrap();
    let image = backend
        .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
        .unwrap();
    assert_eq!(&image.image.rgba[..4], &[20, 24, 28, 255]);
    source.revision = "stale-applied-revision".into();
    let error = Backend::open(&source, PreviewLimits::default(), &|| false)
        .err()
        .unwrap();
    assert!(error.to_string().contains("刷新地图资源"));
}

#[test]
fn changed_disk_bytes_are_rejected_against_applied_revision() {
    let fixture = Fixture::with_startup_archives();
    let mut source = source(&fixture);
    source.revision = ResourceView::open(&source.directory, None, &|| false)
        .unwrap()
        .revision
        .id();
    fs::write(fixture.0.join("unittem.pal"), vec![1; 768]).unwrap();
    assert!(Backend::open(&source, PreviewLimits::default(), &|| false).is_err());
    source.revision.clear();
    assert!(Backend::open(&source, PreviewLimits::default(), &|| false).is_ok());
}

#[test]
fn manual_name_fallback_works_when_catalog_is_truncated() {
    let fixture = Fixture::with_startup_archives();
    let limits = PreviewLimits {
        max_catalog_entries: 1,
        max_scan_entries: 1,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(backend.catalog.truncated);
    assert!(backend.catalog.entries.len() <= 1);
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
            .is_ok()
    );
}

#[test]
fn dimensions_are_rejected_before_pixel_allocations() {
    let fixture = Fixture::with_startup_archives();
    let mut shp = fs::read(fixture.0.join("gi.shp")).unwrap();
    shp[12..14].copy_from_slice(&u16::MAX.to_le_bytes());
    shp[14..16].copy_from_slice(&u16::MAX.to_le_bytes());
    fs::write(fixture.0.join("huge.shp"), shp).unwrap();
    let mut tmp = fs::read(fixture.0.join("clear01.tem")).unwrap();
    tmp[56..60].copy_from_slice(&1u32.to_le_bytes()); // has extra
    tmp[48..52].copy_from_slice(&u32::MAX.to_le_bytes());
    tmp[52..56].copy_from_slice(&u32::MAX.to_le_bytes());
    fs::write(fixture.0.join("huge.tem"), tmp).unwrap();
    let mut backend = backend(&fixture);
    for selected in [
        selection(AssetKind::Shp, "huge.shp", 0),
        selection(AssetKind::Tmp, "huge.tem", 0),
    ] {
        let error = backend.decode(&selected, &|| false).err().unwrap();
        assert!(format!("{error:#}").contains("限制") || format!("{error:#}").contains("溢出"));
    }
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
            .is_ok()
    );
}

#[test]
fn bounded_file_reads_and_frame_counts_do_not_poison_valid_resources() {
    let fixture = Fixture::with_startup_archives();
    two_frame_shp(&fixture, true);
    fs::write(fixture.0.join("large.shp"), vec![0u8; 4096]).unwrap();
    let limits = PreviewLimits {
        max_file_bytes: 1024,
        max_frames: 1,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "large.shp", 0), &|| false)
            .is_err()
    );
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "two.shp", 0), &|| false)
            .is_err()
    );
    assert!(
        backend
            .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
            .is_ok()
    );
}

#[test]
fn cancelled_context_open_does_no_work_and_invalid_source_is_recoverable() {
    let fixture = Fixture::with_startup_archives();
    assert!(Backend::open(&source(&fixture), PreviewLimits::default(), &|| true).is_err());
    let service = PreviewService::new(egui::Context::default()).unwrap();
    let mut bad = source(&fixture);
    bad.theater = "UNKNOWN".into();
    service
        .request(request(bad, PreviewAction::Catalog))
        .unwrap();
    let response = receive(&service);
    assert!(response.catalog.is_err());
    assert!(response.result.is_err());
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    assert!(receive(&service).result.is_ok());
}

#[test]
fn latest_only_worker_coalesces_requests_discards_inflight_and_keeps_refresh_intent() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (observed_tx, observed_rx) = mpsc::channel();
    let mut calls = 0;
    let service = PreviewService::for_test(move |request, epoch, cancelled| {
        calls += 1;
        if calls == 1 {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(cancelled());
        }
        observed_tx
            .send((request.source.revision.clone(), epoch))
            .unwrap();
        let catalog = Arc::new(PreviewCatalog::default());
        (Ok(catalog.clone()), Ok(PreviewOutput::Catalog(catalog)))
    });
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let mut refresh = request(source(&fixture), PreviewAction::Catalog);
    refresh.refresh = true;
    let refresh_id = service.request(refresh).unwrap();
    let mut latest = request(source(&fixture), PreviewAction::Catalog);
    latest.source.revision = "latest".into();
    let latest_id = service.request(latest).unwrap();
    release_tx.send(()).unwrap();
    let response = receive(&service);
    assert_eq!(response.id, latest_id);
    assert_eq!(response.source.revision, "latest");
    let seen: Vec<_> = observed_rx.try_iter().collect();
    assert_eq!(seen, [(String::new(), 0), ("latest".into(), refresh_id)]);
    assert!(service.try_recv().unwrap().is_none());
}

#[test]
fn cancel_invalidates_pending_and_published_results_without_killing_worker() {
    let fixture = Fixture::new();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (finished_tx, finished_rx) = mpsc::channel();
    let mut calls = 0;
    let service = PreviewService::for_test(move |_, _, cancelled| {
        calls += 1;
        if calls == 1 {
            entered_tx.send(()).unwrap();
            release_rx.recv_timeout(Duration::from_secs(10)).unwrap();
            assert!(cancelled());
        }
        finished_tx.send(()).unwrap();
        let catalog = Arc::new(PreviewCatalog::default());
        (Ok(catalog.clone()), Ok(PreviewOutput::Catalog(catalog)))
    });
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    entered_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    service.cancel();
    release_tx.send(()).unwrap();
    finished_rx.recv_timeout(Duration::from_secs(10)).unwrap();
    let id = service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    assert_eq!(receive(&service).id, id);
    service.cancel();
    assert!(service.try_recv().unwrap().is_none());
}

#[test]
fn explicit_refresh_rebuilds_catalog_while_ordinary_frame_requests_reuse_it() {
    let fixture = Fixture::with_startup_archives();
    let service = PreviewService::new(egui::Context::default()).unwrap();
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    let first = receive(&service).catalog.unwrap();
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    let reused = receive(&service).catalog.unwrap();
    assert!(Arc::ptr_eq(&first, &reused));
    let mut refresh = request(source(&fixture), PreviewAction::Catalog);
    refresh.refresh = true;
    service.request(refresh).unwrap();
    let rebuilt = receive(&service).catalog.unwrap();
    assert!(!Arc::ptr_eq(&first, &rebuilt));
    let mut revision_change = request(source(&fixture), PreviewAction::Catalog);
    revision_change.source.revision = "old-map-revision".into();
    service.request(revision_change).unwrap();
    assert!(receive(&service).result.is_err());
}

#[test]
fn worker_exit_reports_disconnect_instead_of_loading_forever() {
    let fixture = Fixture::new();
    let service = PreviewService::for_test(|_, _, _| {
        panic!("simulated worker failure outside parser boundary")
    });
    service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if service.try_recv().is_err() {
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        service
            .request(request(source(&fixture), PreviewAction::Catalog))
            .is_err()
    );
}

#[test]
fn pixel_count_limit_is_checked_independently_of_side_length() {
    let fixture = Fixture::with_startup_archives();
    let limits = PreviewLimits {
        max_pixels: 8,
        max_dimension: 8192,
        ..Default::default()
    };
    let mut backend = Backend::open(&source(&fixture), limits, &|| false).unwrap();
    let error = backend
        .decode(&selection(AssetKind::Shp, "gi.shp", 0), &|| false)
        .err()
        .unwrap();
    assert!(format!("{error:#}").contains("像素数量")); // 4x4 file canvas
    assert!(
        backend
            .decode(&selection(AssetKind::Tmp, "clear01.tem", 0), &|| false)
            .is_ok()
    );
}

#[test]
fn panic_is_reported_and_next_request_recovers_on_same_worker() {
    let fixture = Fixture::new();
    let mut calls = 0;
    let service = PreviewService::for_test_recovering(move |_, _, _| {
        calls += 1;
        assert!(
            calls != 1,
            "simulated parser panic inside production recovery guard"
        );
        let catalog = Arc::new(PreviewCatalog::default());
        (Ok(catalog.clone()), Ok(PreviewOutput::Catalog(catalog)))
    });
    let failed_id = service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    let response = receive(&service);
    assert_eq!(response.id, failed_id);
    assert!(response.result.err().unwrap().to_string().contains("panic"));
    let next_id = service
        .request(request(source(&fixture), PreviewAction::Catalog))
        .unwrap();
    let response = receive(&service);
    assert_eq!(response.id, next_id);
    assert!(response.catalog.is_ok());
    assert!(response.result.is_ok());
}

#[test]
fn sha_is_discovered_and_decoded_as_shp_with_an_independent_mouse_palette() {
    let fixture = Fixture::with_startup_archives();
    fs::copy(fixture.0.join("gi.shp"), fixture.0.join("mouse.sha")).unwrap();
    let mut palette = vec![0u8; 768];
    palette[3..6].copy_from_slice(&[7, 8, 9]);
    fs::write(fixture.0.join("mousepal.pal"), palette).unwrap();
    fs::remove_file(fixture.0.join("unittem.pal")).unwrap();
    let mut backend = backend(&fixture);
    let entry = backend
        .catalog
        .entries
        .iter()
        .find(|entry| entry.name == "mouse.sha")
        .unwrap();
    assert_eq!(entry.kind, AssetKind::Shp);
    assert_eq!(AssetKind::from_name(&entry.name), Some(entry.kind));
    let mut selected = selection(entry.kind, &entry.name, 0);
    selected.palette = PaletteSelection::Named("mousepal.pal".into());
    let result = backend.decode(&selected, &|| false).unwrap();
    assert_eq!(result.metadata.palette, "mousepal.pal");
    assert_eq!(result.canvas, [4, 4]);
    assert_eq!(result.metadata.offset, [1, 2]);
    assert_eq!(&result.image.rgba[..4], &[28, 32, 36, 255]);
    assert_eq!(&result.image.rgba[4..], &[0, 0, 0, 0]);
}

#[path = "raster_tests.rs"]
mod raster_tests;

#[path = "scene3d_tests.rs"]
mod scene3d_tests;

#[path = "isolated_picture_tests.rs"]
mod isolated_picture_tests;
