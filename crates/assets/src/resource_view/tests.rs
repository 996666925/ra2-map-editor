use super::*;
use crate::map_resources::{PathBase, ResourcePath};

fn mix(path: &Path, items: &[(&str, &[u8])]) {
    let mut data = Vec::new();
    if items.is_empty() {
        data.extend([0; 4]);
    }
    data.extend((items.len() as u16).to_le_bytes());
    data.extend((items.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() as u32).to_le_bytes());
    let mut offset = 0u32;
    for (name, bytes) in items {
        data.extend(vera20k_core::assets::mix_hash::mix_hash(name).to_le_bytes());
        data.extend(offset.to_le_bytes());
        data.extend((bytes.len() as u32).to_le_bytes());
        offset += bytes.len() as u32;
    }
    for (_, bytes) in items {
        data.extend_from_slice(bytes);
    }
    fs::write(path, data).unwrap();
}
fn game() -> crate::test_support::Fixture {
    crate::test_support::Fixture::with_startup_archives()
}

#[test]
fn tree_scan_preserves_mount_priority_relative_paths_and_mix_policy() {
    let high = tempfile::tempdir().unwrap();
    let low = tempfile::tempdir().unwrap();
    for root in [high.path(), low.path()] {
        for name in [
            "Ares.MIX",
            "Art/Unit.SHP",
            "Art/ares.mix",
            "Other/Unit.SHP",
            "Test.yrm",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, []).unwrap();
        }
    }
    let mut files = BTreeMap::new();
    collect_tree(high.path(), &mut files, false, &|| false).unwrap();
    assert_eq!(
        files.keys().map(String::as_str).collect::<Vec<_>>(),
        ["ares.mix", "art/unit.shp", "other/unit.shp"]
    );
    collect_mounted_tree(low.path(), &mut files, true, &|| false).unwrap();
    assert_eq!(files["art/unit.shp"], high.path().join("Art/Unit.SHP"));
    assert_eq!(files["art/ares.mix"], low.path().join("Art/ares.mix"));
    assert_eq!(files["test.yrm"], low.path().join("Test.yrm"));
}

#[test]
fn tree_scan_can_cancel_between_files_in_one_directory() {
    let root = tempfile::tempdir().unwrap();
    for name in ["b.shp", "a.shp"] {
        fs::write(root.path().join(name), []).unwrap();
    }
    let checks = std::cell::Cell::new(0);
    let mut files = BTreeMap::new();
    let error = collect_tree(root.path(), &mut files, true, &|| {
        checks.set(checks.get() + 1);
        checks.get() == 3
    })
    .unwrap_err();
    assert_eq!(error.to_string(), tr!(workspace.loading_canceled));
    assert_eq!(files.len(), 1);
    assert!(files.contains_key("a.shp"));
}

#[cfg(any(windows, unix))]
#[test]
fn tree_scan_follows_sibling_aliases_but_rejects_ancestor_loops() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink as symlink_dir;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir;
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("art");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("gi.shp"), []).unwrap();
    if let Err(err) = symlink_dir(&target, root.path().join("alias")) {
        if cfg!(windows) && err.raw_os_error() == Some(1314) {
            return;
        }
        panic!("{err}");
    }
    let mut files = BTreeMap::new();
    collect_tree(root.path(), &mut files, true, &|| false).unwrap();
    assert_eq!(files["alias/gi.shp"], root.path().join("alias/gi.shp"));
    assert_eq!(files["art/gi.shp"], target.join("gi.shp"));
    symlink_dir(root.path(), target.join("loop")).unwrap();
    let _english = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let error = collect_tree(root.path(), &mut files, true, &|| false).unwrap_err();
    assert!(error.to_string().contains("Circular link"), "{error}");
}

#[test]
fn mix_overlay_preserves_existing_tmp_asset_and_discards_cancelled_output() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let target = root.join("langmd.mix");
    let asset = root.join("langmd.mix.tmp");
    let extra = root.join("extra.mix");
    mix(&target, &[("gi.shp", b"base")]);
    mix(&extra, &[("gi.shp", b"override")]);
    fs::write(&asset, b"terrain").unwrap();
    let original = fs::read(&target).unwrap();
    let archives = [MixArchive::load(&extra).unwrap()];

    assert!(overlay_mix(root, root, "langmd.mix", &archives, &|| true).is_err());
    assert_eq!(fs::read(&target).unwrap(), original);
    assert_eq!(fs::read(&asset).unwrap(), b"terrain");
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);

    overlay_mix(root, root, "langmd.mix", &archives, &|| false).unwrap();
    let merged = MixArchive::load(&target).unwrap();
    assert_eq!(merged.get_by_name("gi.shp").unwrap(), b"override");
    assert_eq!(fs::read(&asset).unwrap(), b"terrain");
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[test]
fn stock_city_buildings_share_corrected_palette_in_preview_and_map() {
    let fixture = game();
    let shp = fs::read(fixture.0.join("gi.shp")).unwrap();
    let theater_mix = fixture.0.join("isotemp.mix");
    mix(
        &theater_mix,
        &[
            ("CITY01.SHP", &shp),
            ("CITY06.SHP", &shp),
            ("CITY05.SHP", &shp),
        ],
    );
    let theater_bytes = fs::read(&theater_mix).unwrap();
    fs::remove_file(theater_mix).unwrap();
    mix(
        &fixture.0.join("ra2.mix"),
        &[("isotemp.mix", &theater_bytes)],
    );
    fs::write(fixture.0.join("CITY02.SHP"), &shp).unwrap(); // Mod replacement.
    let mut city = [0; 768];
    city[3..6].copy_from_slice(&[25, 15, 5]);
    fs::write(fixture.0.join("citytem.pal"), city).unwrap();
    let mut custom = [0; 768];
    custom[3..6].copy_from_slice(&[12, 17, 21]);
    fs::write(fixture.0.join("customtem.pal"), custom).unwrap();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=CITY01\n1=CITY02\n2=CITY05\n3=CITY06\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[CITY01]\nFoundation=3x3\n[CITY02]\nFoundation=3x3\n\
          [CITY05]\nPalette=custom\n[CITY06]\nTerrainPalette=yes\n",
    )
    .unwrap();
    let install = crate::assets::Install::open(&fixture.0).unwrap();
    let sprites = install.sprite_palette(&install.catalog);
    for (id, color) in [
        ("CITY01", [100, 60, 20, 255]),
        ("CITY02", [60, 80, 100, 255]),
        ("CITY05", [48, 68, 84, 255]),
        ("CITY06", [60, 80, 100, 255]),
    ] {
        let preview = sprites
            .get("Structures", id)
            .unwrap()
            .image
            .as_ref()
            .unwrap();
        let sprite = sprites.objects[&("Structures".into(), id.into())].image(0);
        assert_eq!(&preview.rgba[..4], &color, "preview of {id}");
        assert_eq!(&sprite.rgba[..4], &color, "map sprite of {id}");
    }
}

fn dir(parent: &Path, name: &str) -> PathBuf {
    let p = parent.join(name);
    fs::create_dir(&p).unwrap();
    p
}
#[test]
fn resource_file_whitelist_is_case_insensitive_and_preserves_existing_policy() {
    for extension in [
        "mix", "ini", "pal", "png", "apng", "webp", "glb", "shp", "sha", "tmp", "tem", "sno",
        "urb", "ubn", "des", "lun", "vxl", "hva", "vpl", "csf", "wav", "aud", "bik", "webm", "vqa",
        "bag", "idx", "pcx", "fnt", "pkt", "wma", "ogg", "opus", "txt",
    ] {
        for extension in [extension.to_owned(), extension.to_ascii_uppercase()] {
            let name = format!("nested/asset.{extension}");
            assert!(resource_file(Path::new(&name)), "{name}");
        }
    }
    for name in [
        "Mouse.ShA",
        "Movies/Intro.WeBm",
        "BUILDNGZ.SHA",
        "Mod/HD_ART/Pack/Ground/Plans_snow.TSV",
    ] {
        assert!(resource_file(Path::new(name)), "{name}");
    }
    for name in [
        "spawn.ini",
        "SpawnMap.INI",
        "RA2.ini",
        "ra2MD.INI",
        "DDRAW.INI",
        "Vera.Ini",
        "nested/SPAWN.INI",
        "font.ttf",
        "FONT.TTF",
        "rules.wasm",
        "UI.WASM",
        "notes.md",
        "plans_snow.tsv",
        "hd_art/pack/ground/notes.tsv",
        "launcher.exe",
        "plugin.dll",
        "asset",
        "movie.webm.bak",
        "mouse.sha.exe",
    ] {
        assert!(!resource_file(Path::new(name)), "{name}");
    }
}

#[test]
fn sha_and_webm_files_mount_directly_and_survive_flat_materialization() {
    let f = game();
    let extra = dir(&f.0, "cursor-movies");
    let shp = fs::read(f.0.join("gi.shp")).unwrap();
    // This regression checks transport, not movie decoding.
    let files = [
        ("Mouse.ShA", shp.as_slice()),
        ("BUILDNGZ.SHA", shp.as_slice()),
        ("Intro.WeBm", b"webm payload".as_slice()),
    ];
    for (name, bytes) in files {
        fs::write(extra.join(name), bytes).unwrap();
    }
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_eq!(
        view.direct_mod_directory().unwrap(),
        Some(extra.canonicalize().unwrap())
    );
    let manager = view.manager().unwrap();
    let root = view.materialize("TEMPERATE", &|| false).unwrap();
    assert_ne!(root, extra.canonicalize().unwrap());
    assert_ne!(root, f.0.canonicalize().unwrap());
    assert!(root.join(".complete").is_file());
    for (name, bytes) in files {
        assert_eq!(manager.get_ref(&name.to_ascii_uppercase()), Some(bytes));
        assert_eq!(
            fs::read(root.join(name.to_ascii_lowercase())).unwrap(),
            bytes
        );
        assert_eq!(fs::read(extra.join(name)).unwrap(), bytes);
    }
}

#[test]
fn mixed_resource_directories_preserve_sha_webm_and_existing_files_recursively() {
    for priority in ["high", "extra", "low"] {
        let f = game();
        let extra = dir(&f.0, "mixed-resources");
        let nested = dir(&extra, "Media");
        dir(&nested, "Cursors");
        let files = [
            ("Mouse.ShA", b"cursor override".as_slice()),
            ("BUILDNGZ.SHA", b"building z-shape".as_slice()),
            ("Intro.WeBm", b"movie override".as_slice()),
            ("Media/Cursors/Mouse.SHA", b"nested cursor".as_slice()),
            ("Media/Outro.WEBM", b"nested movie".as_slice()),
            ("custom.shp", b"old sprite".as_slice()),
            ("old.bik", b"old movie".as_slice()),
            ("unit.webp", b"webp bytes".as_slice()),
            ("unit.png", b"png bytes".as_slice()),
            ("unit.glb", b"glb bytes".as_slice()),
            ("custom.opus", b"opus bytes".as_slice()),
            ("Media/old.wav", b"nested sound".as_slice()),
        ];
        let excluded = [
            "notes.md",
            "font.ttf",
            "rules.wasm",
            "SPAWN.INI",
            "Media/ui.wasm",
        ];
        for (name, bytes) in files {
            fs::write(extra.join(name), bytes).unwrap();
        }
        for name in excluded {
            fs::write(extra.join(name), b"not mounted").unwrap();
        }
        let path = ResourcePath::map(&extra);
        let config = match priority {
            "high" => MapResources {
                high_priority: vec![path],
                ..Default::default()
            },
            "extra" => MapResources {
                directories: vec![path],
                ..Default::default()
            },
            "low" => MapResources {
                low_priority: vec![path],
                ..Default::default()
            },
            _ => unreachable!(),
        };
        let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
        assert!(view.direct_mod_directory().unwrap().is_none());
        let root = view.materialize("TEMPERATE", &|| false).unwrap();
        assert_ne!(root, extra.canonicalize().unwrap());
        assert_ne!(root, f.0.canonicalize().unwrap());
        assert!(root.join(".complete").is_file());
        let manager = view.manager().unwrap();
        for (name, bytes) in files {
            assert_eq!(
                fs::read(root.join(name.to_ascii_lowercase())).unwrap(),
                bytes,
                "{priority}: materialized {name}"
            );
            if name.contains('/') {
                assert_eq!(
                    manager
                        .read_install_file(&name.to_ascii_uppercase())
                        .unwrap(),
                    bytes
                );
            } else {
                assert_eq!(manager.get_ref(&name.to_ascii_uppercase()), Some(bytes));
            }
            assert_eq!(fs::read(extra.join(name)).unwrap(), bytes);
        }
        for name in excluded {
            assert!(
                !root.join(name.to_ascii_lowercase()).exists(),
                "{priority}: {name}"
            );
            assert!(
                manager.read_install_file(name).is_none(),
                "{priority}: {name}"
            );
            assert_eq!(fs::read(extra.join(name)).unwrap(), b"not mounted");
        }
        assert_eq!(
            manager.get_ref("gi.shp"),
            Some(fs::read(f.0.join("gi.shp")).unwrap().as_slice())
        );
    }
}

#[test]
fn resource_directory_order_high_priority_base_archives_and_low_fallback() {
    let f = game();
    let high = dir(&f.0, "high");
    let first = dir(&f.0, "first");
    let second = dir(&f.0, "second");
    let low = dir(&f.0, "low");
    fs::write(first.join("GI.SHP"), b"first").unwrap();
    fs::write(second.join("gi.shp"), b"second").unwrap();
    fs::write(high.join("gi.shp"), b"high").unwrap();
    fs::write(low.join("gi.shp"), b"low").unwrap();
    fs::write(low.join("only-low.shp"), b"fallback").unwrap();
    fs::write(low.join("archived.shp"), b"wrong").unwrap();
    mix(
        &f.0.join("conquer.mix"),
        &[("archived.shp", b"base archive")],
    );
    let mut config = MapResources {
        directories: vec![ResourcePath::map(&first), ResourcePath::map(&second)],
        low_priority: vec![ResourcePath::map(&low)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let manager = view.manager().unwrap();
    assert_eq!(manager.get_ref("gi.shp"), Some(b"first".as_slice()));
    assert_eq!(
        manager.get_ref("archived.shp"),
        Some(b"base archive".as_slice())
    );
    assert_eq!(
        manager.get_ref("only-low.shp"),
        Some(b"fallback".as_slice())
    );
    assert_eq!(
        view.materialize("TEMPERATE", &|| false).unwrap(),
        ResourceView::open(&f.0, Some(&config), &|| false)
            .unwrap()
            .materialize("TEMPERATE", &|| false)
            .unwrap()
    );
    config.high_priority.push(ResourcePath::map(&high));
    assert_eq!(
        ResourceView::open(&f.0, Some(&config), &|| false)
            .unwrap()
            .manager()
            .unwrap()
            .get_ref("gi.shp"),
        Some(b"high".as_slice())
    );
    config.high_priority.clear();
    config.directories.swap(0, 1);
    assert_ne!(
        Revision::scan_with_resources(&f.0, Some(&config), &|| false).unwrap(),
        view.revision
    );
    assert_eq!(
        ResourceView::open(&f.0, Some(&config), &|| false)
            .unwrap()
            .manager()
            .unwrap()
            .get_ref("gi.shp"),
        Some(b"second".as_slice())
    );
}
#[test]
fn arbitrary_archives_keep_first_winners_without_replacing_stock_archives() {
    let f = game();
    let a = f.0.join("custom-one.dat");
    let b = f.0.join("custom-two.dat");
    mix(
        &a,
        &[
            ("shared.shp", b"first"),
            ("gi.shp", b"archive must lose to loose"),
        ],
    );
    mix(
        &b,
        &[("shared.shp", b"second"), ("only-extra.shp", b"extra")],
    );
    let a_mix = f.0.join("custom-one.mix");
    let b_mix = f.0.join("custom-two.mix");
    fs::rename(&a, &a_mix).unwrap();
    fs::rename(&b, &b_mix).unwrap();
    // Keep these archives out of the base startup wildcard families.
    mix(
        &f.0.join("langmd.mix"),
        &[
            ("shared.shp", b"language"),
            ("lang-only.shp", b"language retained"),
        ],
    );
    mix(
        &f.0.join("expandmd99.mix"),
        &[
            ("shared.shp", b"expansion"),
            ("expand-only.shp", b"expansion retained"),
        ],
    );
    let original = fs::read(f.0.join("langmd.mix")).unwrap();
    for mode in [AresMode::Off, AresMode::On] {
        let config = MapResources {
            archives: vec![ResourcePath::map(&a_mix), ResourcePath::map(&b_mix)],
            ares: mode,
            ..Default::default()
        };
        let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
        let manager = view.manager().unwrap();
        assert_eq!(manager.get_ref("shared.shp"), Some(b"first".as_slice()));
        assert_eq!(manager.get_ref("only-extra.shp"), Some(b"extra".as_slice()));
        assert_eq!(
            manager.get_ref("lang-only.shp"),
            Some(b"language retained".as_slice())
        );
        assert_eq!(
            manager.get_ref("expand-only.shp"),
            Some(b"expansion retained".as_slice())
        );
        assert_ne!(
            manager.get_ref("gi.shp"),
            Some(b"archive must lose to loose".as_slice())
        );
    }
    assert_eq!(fs::read(f.0.join("langmd.mix")).unwrap(), original);
}

#[test]
fn configured_encrypted_mix_is_loaded_through_the_editor_resource_view() {
    let f = game();
    let encrypted = f.0.join("encrypted-custom.mix");
    let mut archive = vec![0, 0, 2, 0];
    let mut key_block = [0; 80];
    key_block[0] = 2;
    key_block[40] = 1;
    archive.extend_from_slice(&key_block);
    archive.extend_from_slice(&[
        0x21, 0x20, 0xf1, 0x93, 0x17, 0x54, 0x51, 0xba, 0x43, 0x5f, 0xd8, 0x94, 0xf8, 0xc5, 0x33,
        0xbc, 0xbe, 0x16, 0x3b, 0x8b, 0x09, 0x96, 0x1f, 0x21,
    ]);
    archive.extend_from_slice(b"ok");
    fs::write(&encrypted, archive).unwrap();

    let resources = MapResources {
        archives: vec![ResourcePath::map(&encrypted)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&resources), &|| false).unwrap();
    let manager = view.manager().unwrap();
    let (source, archive) = manager
        .archive_with_source("expandmd99.mix")
        .expect("configured encrypted MIX is mounted");

    assert!(source.ends_with("expandmd99.mix"));
    assert_eq!(archive.get_by_id(42), Some(b"ok".as_slice()));
}

#[test]
fn map_resource_refresh_reuses_verified_game_revision_and_reloads_new_sources() {
    let f = game();
    let first = dir(&f.0, "first-sources");
    let second = dir(&f.0, "second-sources");
    fs::write(first.join("first.shp"), b"first").unwrap();
    fs::write(second.join("second.shp"), b"second").unwrap();
    let initial = crate::assets::Install::open_with_resources(
        &f.0,
        Some(MapResources {
            directories: vec![ResourcePath::map(&first)],
            ..Default::default()
        }),
        &|| false,
    )
    .unwrap();
    let base = initial.base_revision().clone();
    assert_eq!(
        initial.manager.get_ref("first.shp"),
        Some(b"first".as_slice())
    );
    let refreshed = initial
        .reconfigure_map_resources(
            Some(MapResources {
                directories: vec![ResourcePath::map(&second)],
                ..Default::default()
            }),
            &|| false,
        )
        .unwrap();
    assert_eq!(*refreshed.base_revision(), base);
    assert_ne!(*refreshed.revision, *initial.revision);
    assert!(refreshed.manager.get_ref("first.shp").is_none());
    assert_eq!(
        refreshed.manager.get_ref("second.shp"),
        Some(b"second".as_slice())
    );
}

#[test]
fn resource_switch_rebinds_picture_fallback_when_the_same_art_gains_a_shp() {
    let f = game();
    let first = dir(&f.0, "first-picture-sources");
    let second = dir(&f.0, "second-picture-sources");
    fs::write(
        f.0.join("rulesmd.ini"),
        "[InfantryTypes]\n0=PICT\n[PICT]\nImage=PICT\n",
    )
    .unwrap();
    fs::write(
        f.0.join("artmd.ini"),
        "[PICT]\nPicture=game.png\nPictureSize=1,1\n",
    )
    .unwrap();
    fs::write(
        f.0.join("game.png"),
        vera20k_core::assets::picture_file::encode_frames(1, 1, &[vec![255, 10, 20, 255]]).unwrap(),
    )
    .unwrap();
    for root in [&first, &second] {
        fs::write(root.join("artmd.ini"), "[PICT]\nImage=PICT\n").unwrap();
    }
    fs::copy(f.0.join("gi.shp"), second.join("PICT.shp")).unwrap();
    let resources = |root: &Path| {
        Some(MapResources {
            directories: vec![ResourcePath::map(root)],
            ..Default::default()
        })
    };
    let initial =
        crate::assets::Install::open_with_resources(&f.0, resources(&first), &|| false).unwrap();
    assert!(initial.catalog.art.declares_picture("PICT"));
    let refreshed = initial
        .reconfigure_map_resources_reusing_base_revision(resources(&second), &|| false)
        .unwrap();
    assert_eq!(initial.base_revision(), refreshed.base_revision());
    assert!(!refreshed.catalog.art.declares_picture("PICT"));
    let sprites = crate::sprites::SpritePalette::load(&refreshed, &refreshed.catalog);
    assert_eq!(
        sprites
            .get("Infantry", "PICT")
            .unwrap()
            .image
            .as_ref()
            .unwrap()
            .info
            .name,
        "PICT.SHP"
    );
}

#[test]
fn a_single_flat_resource_directory_is_mounted_directly_but_unknown_files_fall_back_to_overlay() {
    let f = game();
    let extra = dir(&f.0, "single-source");
    fs::write(extra.join("custom.shp"), b"custom asset").unwrap();
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let direct = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_eq!(
        direct.direct_mod_directory().unwrap(),
        Some(extra.canonicalize().unwrap())
    );
    let manager = direct.manager().unwrap();
    assert_eq!(
        manager.get_ref("custom.shp"),
        Some(b"custom asset".as_slice())
    );
    fs::write(extra.join("notes.md"), b"not a game resource").unwrap();
    let filtered = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert!(filtered.direct_mod_directory().unwrap().is_none());
    let manager = filtered.manager().unwrap();
    assert_eq!(
        manager.get_ref("custom.shp"),
        Some(b"custom asset".as_slice())
    );
    assert!(manager.get_ref("notes.md").is_none());
}

#[test]
fn mounted_scenario_files_are_staged_and_invalidate_only_the_configured_revision() {
    let f = game();
    let extra = dir(&f.0, "scenario-resources");
    fs::write(extra.join("readme.md"), b"force a materialized view").unwrap();
    let config = MapResources {
        high_priority: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let existing = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let old_root = existing.materialize("TEMPERATE", &|| false).unwrap();
    let scenario = b"[Map]\nSize=0,0,64,64\n";
    for extension in ["MAP", "MPR", "YRM", "MMX", "YRO"] {
        fs::write(extra.join(format!("Scenario.{extension}")), scenario).unwrap();
    }
    let updated = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_eq!(existing.base_revision, updated.base_revision);
    assert_ne!(existing.revision, updated.revision);
    assert_ne!(
        old_root,
        updated.materialize("TEMPERATE", &|| false).unwrap()
    );
    let manager = updated.manager().unwrap();
    for extension in ["map", "mpr", "yrm", "mmx", "yro"] {
        assert_eq!(
            manager.get_ref(&format!("scenario.{extension}")),
            Some(scenario.as_slice())
        );
    }
}

#[test]
fn picture_model_and_opus_files_are_mounted_from_a_resource_directory() {
    let f = game();
    let extra = dir(&f.0, "new-art");
    let files = [
        ("unit.webp", b"webp bytes".as_slice()),
        ("unit.png", b"png bytes".as_slice()),
        ("unit.glb", b"glb bytes".as_slice()),
        ("custom.opus", b"opus bytes".as_slice()),
    ];
    for (name, bytes) in files {
        fs::write(extra.join(name), bytes).unwrap();
    }
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let manager = view.manager().unwrap();
    for (name, bytes) in files {
        assert_eq!(manager.get_ref(name), Some(bytes));
    }
}

#[test]
fn map_resource_refresh_detects_base_game_changes_without_forgetting_the_cache() {
    let game = game();
    let initial = crate::assets::Install::open_with_resources(&game.0, None, &|| false).unwrap();
    let before = initial.base_revision().clone();
    fs::write(game.0.join("new-loose-resource.shp"), b"new game asset").unwrap();
    let refreshed = initial.reconfigure_map_resources(None, &|| false).unwrap();
    assert_ne!(*refreshed.base_revision(), before);
    assert_eq!(
        refreshed.manager.get_ref("new-loose-resource.shp"),
        Some(b"new game asset".as_slice())
    );
}

#[test]
fn ini_roots_and_auto_ares_survive_art_merge_staging() {
    let f = game();
    let extra = dir(&f.0, "extra");
    let lines = |items: &[&str]| {
        format!(
            "{}{}",
            items.join(&char::from(10).to_string()),
            char::from(10)
        )
    };
    fs::write(
        f.0.join("artmd.ini"),
        lines(&["[BASE]", "Height=3"]).as_bytes(),
    )
    .unwrap();
    fs::write(
        extra.join("custom.ini"),
        lines(&["[CUSTOM]", "Height=7"]).as_bytes(),
    )
    .unwrap();
    mix(&extra.join("ares.mix"), &[("extension.shp", b"ares")]);
    let mut config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    config.ini.insert("art".into(), "custom.ini".into());
    config.incremental_ini.insert("art".into());
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_eq!(view.ares, AresSetting::On);
    let manager = view.manager().unwrap();
    assert!(manager.ships_ares());
    let art = crate::assets::read_ini(&manager, manager.ini_roots().art()).unwrap();
    assert_eq!(art.section_or_empty("CUSTOM").read_int("Height", 0), 7);
    assert_eq!(art.section_or_empty("BASE").read_int("Height", 0), 3);
    config.ares = AresMode::Off;
    assert!(
        !ResourceView::open(&f.0, Some(&config), &|| false)
            .unwrap()
            .manager()
            .unwrap()
            .ships_ares()
    );
}
#[test]
fn imported_config_preserves_order_and_anchors_relative_paths_to_its_own_file() {
    let f = game();
    fs::create_dir(f.0.join("local")).unwrap();
    let path = f.0.join("resources.json");
    fs::write(
        &path,
        br#"{
        "directories": [
            {"path":"z", "base":"game"},
            {"path":"a", "base":"game"},
            {"path":"local", "base":"map"}
        ],
        "archives": [{"path":"custom.mix", "base":"game"}],
        "ini": {"art":"custom.ini"}
    }"#,
    )
    .unwrap();
    let config = MapResources::import(&path).unwrap();
    assert_eq!(config.directories[0].path, Path::new("z"));
    assert_eq!(config.directories[1].path, Path::new("a"));
    assert_eq!(config.directories[0].base, PathBase::Game);
    assert_eq!(
        config.directories[2].path,
        f.0.join("local").canonicalize().unwrap()
    );
    assert_eq!(config.ini["art"], "custom.ini");
    // Saving for another map keeps the imported resources attached to their origin.
    let moved = dir(&f.0, "maps").join("mission.map");
    config.write(&moved).unwrap();
    assert_eq!(MapResources::read(&moved).unwrap().unwrap(), config);
}

#[test]
fn incremental_art_entry_merges_over_original_without_ares_and_survives_staging() {
    let f = game();
    let extra = dir(&f.0, "art-patches");
    let original = b"[BASE]\nHeight=3\n[OVERRIDE]\nHeight=4\n";
    let patch = b"[CUSTOM]\nHeight=7\n[OVERRIDE]\nHeight=9\n[#include]\n0=artmd.ini\n";
    fs::write(f.0.join("artmd.ini"), original).unwrap();
    fs::write(extra.join("custom.ini"), patch).unwrap();
    fs::write(extra.join("artmd.ini"), patch).unwrap();

    for selected in ["custom.ini", "artmd.ini"] {
        let mut config = MapResources {
            directories: vec![ResourcePath::map(&extra)],
            ares: AresMode::Off,
            ..Default::default()
        };
        config.ini.insert("art".into(), selected.into());
        config.incremental_ini.insert("art".into());
        let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
        let manager = view.manager().unwrap();
        assert_eq!(manager.ini_roots().art(), "artmd.ini");
        assert_eq!(
            view.ini_config().art.as_deref(),
            Some("artmd.ini"),
            "the editor loads the composed alias instead of relying on Ares includes"
        );

        let art = crate::assets::read_art_ini(&manager).unwrap();
        assert_eq!(art.section_or_empty("BASE").read_int("Height", 0), 3);
        assert_eq!(art.section_or_empty("CUSTOM").read_int("Height", 0), 7);
        assert_eq!(art.section_or_empty("OVERRIDE").read_int("Height", 0), 9);
        assert!(art.section("#include").is_none());
        assert_eq!(fs::read(extra.join(selected)).unwrap(), patch);

        let staged = view.materialize("TEMPERATE", &|| false).unwrap();
        let staged_art = fs::read(staged.join("artmd.ini")).unwrap();
        let staged_art = vera20k_core::rules::ini_parser::IniFile::from_bytes(&staged_art).unwrap();
        assert_eq!(staged_art.section_or_empty("BASE").read_int("Height", 0), 3);
        assert_eq!(
            staged_art.section_or_empty("CUSTOM").read_int("Height", 0),
            7
        );
        assert_eq!(fs::read(extra.join(selected)).unwrap(), patch);
    }
}

#[test]
fn incremental_art_patch_does_not_follow_ares_include_when_ares_is_enabled() {
    let f = game();
    let extra = dir(&f.0, "art-patch");
    fs::write(f.0.join("artmd.ini"), b"[BASE]\nHeight=3\n").unwrap();
    fs::write(
        extra.join("patch.ini"),
        b"[CUSTOM]\nHeight=7\n[#include]\n0=missing.ini\n",
    )
    .unwrap();
    let mut config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ares: AresMode::On,
        ..Default::default()
    };
    config.ini.insert("art".into(), "patch.ini".into());
    config.incremental_ini.insert("art".into());

    let manager = ResourceView::open(&f.0, Some(&config), &|| false)
        .unwrap()
        .manager()
        .unwrap();
    assert!(manager.ships_ares());
    let art = crate::assets::read_art_ini(&manager).unwrap();
    assert_eq!(art.section_or_empty("BASE").read_int("Height", 0), 3);
    assert_eq!(art.section_or_empty("CUSTOM").read_int("Height", 0), 7);
    assert!(art.section("#include").is_none());
}

#[test]
fn incremental_ini_switch_is_applied_per_entry_without_ares() {
    let f = game();
    let extra = dir(&f.0, "ini-patches");
    let roots = INI_ENTRIES;
    for (index, (_, stock)) in roots.iter().enumerate() {
        fs::write(f.0.join(stock), format!("[BASE{index}]\nValue={index}\n")).unwrap();
    }
    for (key, _) in roots {
        fs::write(
            extra.join(format!("{key}-patch.ini")),
            format!("[CUSTOM_{key}]\nValue=9\n[#include]\n0=missing.ini\n"),
        )
        .unwrap();
    }
    let mut config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ares: AresMode::Off,
        ..Default::default()
    };
    for (key, _) in roots {
        config
            .ini
            .insert(key.to_string(), format!("{key}-patch.ini"));
        if *key != "art" {
            config.incremental_ini.insert(key.to_string());
        }
    }
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let manager = view.manager().unwrap();
    assert_eq!(manager.ini_roots().rules(), "rulesmd.ini");
    assert_eq!(manager.ini_roots().art(), "art-patch.ini");
    assert_eq!(manager.ini_roots().ai(), "aimd.ini");
    assert_eq!(manager.ini_roots().sound(), "soundmd.ini");
    assert_eq!(manager.ini_roots().eva(), "evamd.ini");
    assert_eq!(manager.ini_roots().theme(), "thememd.ini");
    let staged = view.materialize("TEMPERATE", &|| false).unwrap();
    for (index, (key, stock)) in roots.iter().enumerate() {
        let output = match *key {
            "art" => "art-patch.ini".to_owned(),
            _ => THEATERS
                .iter()
                .find(|(_, theater_key, _)| key.eq_ignore_ascii_case(theater_key))
                .map_or_else(
                    || stock.to_string(),
                    |(_, _, control)| format!("{control}editorres.ini"),
                ),
        };
        let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(
            &fs::read(staged.join(output)).unwrap(),
        )
        .unwrap();
        if *key == "art" {
            assert!(ini.section(&format!("BASE{index}")).is_none());
        } else {
            assert_eq!(
                ini.section_or_empty(&format!("BASE{index}"))
                    .read_int("Value", -1),
                index as i32,
                "preserve original {key} values"
            );
        }
        assert_eq!(
            ini.section_or_empty(&format!("CUSTOM_{key}"))
                .read_int("Value", -1),
            9,
            "apply only selected {key} patch"
        );
        if *key != "art" {
            assert!(ini.section("#include").is_none());
        }
    }
    assert_eq!(
        fs::read(extra.join("rules-patch.ini")).unwrap(),
        b"[CUSTOM_rules]\nValue=9\n[#include]\n0=missing.ini\n"
    );

    config.incremental_ini.remove("rules");
    let replacement = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_ne!(view.revision, replacement.revision);
    assert_ne!(
        staged,
        replacement.materialize("TEMPERATE", &|| false).unwrap()
    );
    let manager = replacement.manager().unwrap();
    assert_eq!(manager.ini_roots().rules(), "rules-patch.ini");
    let rules = crate::assets::read_ini(&manager, manager.ini_roots().rules()).unwrap();
    assert!(rules.section("BASE0").is_none());
    assert_eq!(
        rules.section_or_empty("CUSTOM_rules").read_int("Value", 0),
        9
    );
}

#[test]
fn missing_or_same_size_corrupt_cache_payload_is_rebuilt_from_source() {
    let f = game();
    let extra = dir(&f.0, "extra");
    fs::write(extra.join("unique.shp"), b"source").unwrap();
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let root = view.materialize("TEMPERATE", &|| false).unwrap();
    fs::remove_file(root.join("unique.shp")).unwrap();
    let restored = view.materialize("TEMPERATE", &|| false).unwrap();
    assert_eq!(fs::read(restored.join("unique.shp")).unwrap(), b"source");
    fs::write(restored.join("unique.shp"), b"broken").unwrap();
    let restored = view.materialize("TEMPERATE", &|| false).unwrap();
    assert_eq!(fs::read(restored.join("unique.shp")).unwrap(), b"source");
    assert_eq!(fs::read(extra.join("unique.shp")).unwrap(), b"source");
}

#[test]
fn terrain_tiles_are_linked_into_a_cache_sibling_of_the_resource_directory() {
    let f = game();
    let extra = dir(&f.0, "terrain-source");
    let source = extra.join("large-set.tem");
    fs::write(&source, b"terrain data").unwrap();
    let probe = extra.join("hard-link-probe.tem");
    let hard_links_supported = fs::hard_link(&source, &probe).is_ok();
    let _ = fs::remove_file(probe);
    let staged_probe = extra.join("staged-probe.tem");
    let method = stage_file_with_method(&source, &staged_probe).unwrap();
    if hard_links_supported {
        assert_eq!(method, StageMethod::HardLink);
    }
    fs::remove_file(staged_probe).unwrap();

    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let root = view.materialize("TEMPERATE", &|| false).unwrap();
    let cache = root.parent().unwrap().to_owned();
    assert!(!root.starts_with(&extra));
    assert_eq!(
        fs::read(root.join("large-set.tem")).unwrap(),
        b"terrain data"
    );
    fs::remove_dir_all(&root).unwrap();
    let _ = fs::remove_dir(cache);
    assert_eq!(fs::read(&source).unwrap(), b"terrain data");
}

#[test]
fn large_terrain_sets_are_loaded_from_the_generated_expansion_mix() {
    let f = game();
    mix(
        &f.0.join("expandmd99.mix"),
        &[
            ("stock-expansion.shp", b"stock content"),
            ("tile001.tem", b"stock terrain"),
        ],
    );
    fs::write(f.0.join("tile000.tem"), b"installed loose terrain").unwrap();
    let extra = dir(&f.0, "large-terrain");
    for index in 0..258 {
        let bytes = match index {
            0 => b"map loose terrain".to_vec(),
            1 => b"map archive terrain".to_vec(),
            _ => vec![index as u8],
        };
        fs::write(extra.join(format!("tile{index:03}.tem")), bytes).unwrap();
    }
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert!(view.direct_mod_directory().unwrap().is_none());
    let manager = view.manager().unwrap();
    assert_eq!(
        manager.get_ref("tile000.tem"),
        Some(b"map loose terrain".as_slice())
    );
    assert_eq!(
        manager.get_ref("tile001.tem"),
        Some(b"map archive terrain".as_slice())
    );
    for index in [128, 256] {
        let name = format!("tile{index:03}.tem");
        assert_eq!(manager.get_ref(&name), Some([index as u8].as_slice()));
    }
    assert_eq!(
        manager.get_ref("stock-expansion.shp"),
        Some(b"stock content".as_slice())
    );
    let root = view.materialize("TEMPERATE", &|| false).unwrap();
    assert!(
        root.join("expandmd99.mix").is_file(),
        "overlay root: {root:?}"
    );
}

#[test]
fn install_relative_subdirectories_survive_and_participate_in_resource_identity() {
    let f = game();
    let taunts = dir(&f.0, "Taunts");
    fs::write(taunts.join("tauam01.wav"), b"base taunt").unwrap();
    let extra = dir(&f.0, "extra");
    let custom = dir(&extra, "Taunts");
    fs::write(custom.join("tauam01.wav"), b"map taunt").unwrap();
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let before = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_eq!(
        before
            .manager()
            .unwrap()
            .read_install_file("TAUNTS/TAUAM01.WAV")
            .unwrap(),
        b"map taunt"
    );
    fs::write(custom.join("tauam01.wav"), b"changed taunt").unwrap();
    let after = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_ne!(before.revision, after.revision);
    assert_eq!(
        after
            .manager()
            .unwrap()
            .read_install_file("taunts/tauam01.wav")
            .unwrap(),
        b"changed taunt"
    );
    assert_eq!(fs::read(taunts.join("tauam01.wav")).unwrap(), b"base taunt");
}

#[test]
fn low_priority_tracks_live_theater_mounts_instead_of_unmounted_archive_catalogue() {
    let f = game();
    let low = dir(&f.0, "low");
    let snow = f.0.join("temporary.mix");
    mix(&snow, &[("fallback.shp", b"snow")]);
    let bytes = fs::read(&snow).unwrap();
    fs::remove_file(snow).unwrap();
    mix(&f.0.join("ra2md.mix"), &[("isosnow.mix", &bytes)]);
    fs::write(low.join("fallback.shp"), b"fallback").unwrap();
    fs::copy(f.0.join("temperatmd.ini"), f.0.join("snowmd.ini")).unwrap();
    let config = MapResources {
        low_priority: vec![ResourcePath::map(&low)],
        ..Default::default()
    };
    let view = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_eq!(
        view.manager_for_theater("TEMPERATE")
            .unwrap()
            .get_ref("fallback.shp"),
        Some(b"fallback".as_slice())
    );
    assert_eq!(
        view.manager_for_theater("SNOW")
            .unwrap()
            .get_ref("fallback.shp"),
        Some(b"snow".as_slice())
    );
    assert_eq!(
        view.manager_for_theater("TEMPERATE")
            .unwrap()
            .get_ref("fallback.shp"),
        Some(b"fallback".as_slice())
    );
}
#[cfg(windows)]
#[test]
fn symlink_payload_changes_invalidate_resource_profiles_and_views() {
    let f = game();
    let extra = dir(&f.0, "extra");
    let source = f.0.join("payload.bin");
    fs::write(&source, b"before").unwrap();
    if std::os::windows::fs::symlink_file(&source, extra.join("linked.shp")).is_err() {
        return;
    }
    let config = MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let before = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    let before_root = before.materialize("TEMPERATE", &|| false).unwrap();
    let before_manager = before.manager().unwrap();
    assert_eq!(
        before_manager.get_ref("linked.shp"),
        Some(b"before".as_slice())
    );
    fs::write(&source, b"after!").unwrap();
    let after = ResourceView::open(&f.0, Some(&config), &|| false).unwrap();
    assert_ne!(before.revision, after.revision);
    assert_ne!(
        before_root,
        after.materialize("TEMPERATE", &|| false).unwrap()
    );
    assert_eq!(
        before_manager.get_ref("linked.shp"),
        Some(b"before".as_slice())
    );
    assert_eq!(
        after.manager().unwrap().get_ref("linked.shp"),
        Some(b"after!".as_slice())
    );
}

#[test]
fn resource_refresh_detects_same_size_loose_ini_edits_with_same_stamp() {
    let game = game();
    let path = game.0.join("rulesmd.ini");
    fs::write(&path, b"[General]\nBuildSpeed=.7\n").unwrap();
    let stamp = crate::profile::FileStamp::read(&path).unwrap();
    let modified = fs::metadata(&path).unwrap().modified().unwrap();
    let initial = crate::assets::Install::open_with_resources(&game.0, None, &|| false).unwrap();
    let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    fs::write(&path, b"[General]\nBuildSpeed=.8\n").unwrap();
    file.set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();
    assert_eq!(stamp, crate::profile::FileStamp::read(&path).unwrap());
    let refreshed = initial.reconfigure_map_resources(None, &|| false).unwrap();
    assert_ne!(initial.base_revision(), refreshed.base_revision());
    assert_eq!(
        refreshed.manager.get_ref("rulesmd.ini"),
        Some(b"[General]\nBuildSpeed=.8\n".as_slice())
    );
}

#[test]
fn custom_modes_replace_or_extend_the_editor_game_mode_choices() {
    let fixture = game();
    let stock = b"[Battle]\n1=GUI:Stock,STT:Stock,stock.ini,stock-filter,true\n2=GUI:Retained,STT:Retained,retained.ini,retained-filter,true\n";
    fs::write(fixture.0.join("MPModesMD.ini"), stock).unwrap();
    let extra = dir(&fixture.0, "custom-modes");
    let patch = b"[Battle]\n1=GUI:Custom,STT:Custom,custom.ini,custom-filter,true\n3=GUI:New,STT:New,new.ini,new-filter,true\n";
    fs::write(extra.join("modes.ini"), patch).unwrap();
    for ares in [AresMode::Off, AresMode::On] {
        for incremental in [false, true] {
            let config = MapResources {
                directories: vec![ResourcePath::map(&extra)],
                ini: [("MODES".into(), "modes.ini".into())].into(),
                incremental_ini: if incremental {
                    ["MoDeS".into()].into()
                } else {
                    Default::default()
                },
                ares,
                ..Default::default()
            };
            let view = ResourceView::open(&fixture.0, Some(&config), &|| false).unwrap();
            let manager = view.manager().unwrap();
            assert_eq!(
                manager.ini_roots().modes(),
                if incremental {
                    "MPModesMD.ini"
                } else {
                    "modes.ini"
                }
            );
            assert_eq!(manager.ini_roots().rules(), "rulesmd.ini");
            let resources = crate::mission_resources::load(&manager);
            let filters: Vec<_> = resources.choices["GameMode"]
                .iter()
                .map(|(id, _)| id.as_str())
                .collect();
            let expected = if incremental {
                vec!["custom-filter", "new-filter", "retained-filter"]
            } else {
                vec!["custom-filter", "new-filter"]
            };
            assert_eq!(
                filters, expected,
                "incremental={incremental}, Ares={ares:?}"
            );
        }
    }
    assert_eq!(fs::read(fixture.0.join("MPModesMD.ini")).unwrap(), stock);
    assert_eq!(fs::read(extra.join("modes.ini")).unwrap(), patch);
}

#[test]
fn desert_uses_generated_resource_view_without_map_configuration_and_preserves_mod_art() {
    let f = game();
    for (from, to) in [
        ("temperatmd.ini", "desertmd.ini"),
        ("isotem.pal", "isodes.pal"),
        ("unittem.pal", "unitdes.pal"),
        ("clear01.tem", "clear01.des"),
    ] {
        fs::copy(f.0.join(from), f.0.join(to)).unwrap();
    }
    let view = ResourceView::open(&f.0, None, &|| false).unwrap();
    assert_eq!(
        view.materialize("TEMPERATE", &|| false).unwrap(),
        f.0.canonicalize().unwrap()
    );
    let root = view.materialize("DESERT", &|| false).unwrap();
    assert_ne!(
        root,
        f.0.canonicalize().unwrap(),
        "plain maps need the built-in desert art view"
    );
    assert!(root.join(".complete").exists());
    view.manager_for_theater("DESERT").unwrap();
    let extra = dir(&f.0, "desert-mod");
    let art = fs::read(f.0.join("clear01.des")).unwrap();
    fs::write(extra.join("ovrps01.des"), &art).unwrap();
    let resources = MapResources {
        high_priority: vec![ResourcePath::map(&extra)],
        ..Default::default()
    };
    let custom = ResourceView::open(&f.0, Some(&resources), &|| false).unwrap();
    let manager = custom.manager_for_theater("DESERT").unwrap();
    assert_eq!(manager.get_ref("ovrps01.des"), Some(art.as_slice()));
    assert_eq!(fs::read(extra.join("ovrps01.des")).unwrap(), art);
}

#[test]
fn extension_overrides_reach_rules_and_invalidate_resource_and_catalog_caches() {
    use crate::map_resources::ExtensionMode;
    use vera20k_core::rules::ini_parser::IniFile;
    use vera20k_core::rules::process_owner::NativeScenarioRulesPrefix;
    let fixture = game();
    fs::write(fixture.0.join("rulesmd.ini"), b"[General]\n").unwrap();
    fs::write(fixture.0.join("artmd.ini"), b"[Movies]\n").unwrap();
    let old: MapResources = serde_json::from_str(r#"{"ares":"off"}"#).unwrap();
    assert!(
        old.extension_modes()
            .iter()
            .all(|(_, mode)| *mode == ExtensionMode::Auto)
    );
    let base = ResourceView::open(&fixture.0, Some(&old), &|| false).unwrap();
    let base_install =
        crate::assets::Install::open_with_resources(&fixture.0, Some(old.clone()), &|| false)
            .unwrap();
    for modes in [
        [ExtensionMode::On, ExtensionMode::Off, ExtensionMode::Auto],
        [ExtensionMode::Off, ExtensionMode::On, ExtensionMode::Off],
    ] {
        let config = MapResources {
            npatch: modes[0],
            kratos: modes[1],
            phobos: modes[2],
            ..old.clone()
        };
        let encoded = serde_json::to_vec(&config).unwrap();
        assert_eq!(
            serde_json::from_slice::<MapResources>(&encoded).unwrap(),
            config
        );
        let view = ResourceView::open(&fixture.0, Some(&config), &|| false).unwrap();
        assert_ne!(view.revision.resources, base.revision.resources);
        let manager = view.manager().unwrap();
        let updated = base_install
            .reconfigure_map_resources(Some(config.clone()), &|| false)
            .unwrap();
        assert!(!std::sync::Arc::ptr_eq(
            &base_install.catalog,
            &updated.catalog
        ));
        let mut owner = crate::mission_resources::rules_process_owner(&manager, None).unwrap();
        let map = IniFile::from_str("[General]\nNPatch=yes\nKratos=yes\nPhobos=yes\n");
        let loaded = owner
            .load_scenario(NativeScenarioRulesPrefix::NonCampaign(None), &map)
            .unwrap();
        let rules = loaded.rules();
        assert_eq!(
            [rules.npatch(), rules.kratos(), rules.phobos()],
            modes.map(|mode| mode != ExtensionMode::Off)
        );
        assert!(
            !rules.ares(),
            "other extension switches must not force Ares"
        );
    }
}
