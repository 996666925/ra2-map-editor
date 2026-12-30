use crate::editor_io::*;
use ra2_map_document::test_support::{document, fixture};
use std::{fs, path::PathBuf};
fn root() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "yr-p2-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&root).unwrap();
    root
}

#[test]
fn io_worker_uses_the_language_of_each_request() {
    use ra2_map_i18n::{Language, enter};
    let root = tempfile::tempdir().unwrap();
    let io = EditorIo::new(egui::Context::default(), root.path().to_owned()).unwrap();
    let receive = || {
        io.results
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
    };
    assert!(matches!(receive(), Done::Scan(Ok(_))));
    assert!(matches!(receive(), Done::PlaytestScan(Ok(_))));
    let file = root.path().join("bad.yrrec");
    fs::write(&file, b"invalid header").unwrap();
    for language in [Language::English, Language::Chinese] {
        let _language = enter(language);
        io.send(Job::Restore(file.clone())).unwrap();
    }
    for expected in ["Invalid recovery file header", "恢复文件头无效"] {
        let Done::Restore {
            result: Err(error), ..
        } = receive()
        else {
            panic!("expected invalid recovery file")
        };
        assert_eq!(error.to_string(), expected);
    }
}

#[test]
fn recovery_worker_retains_the_document_ini_dialect() {
    let root = root();
    let mut bytes = ra2_map_document::new_map::NewMapOptions::default()
        .bytes()
        .unwrap();
    bytes.extend_from_slice(b"\n[Custom]\nX=first\nX=last\n");
    let (source, _) = ra2_map_document::source::SourceMap::parse_with_ares(
        "ares.map".into(),
        "test".into(),
        bytes,
        true,
    )
    .unwrap();
    let doc = ra2_map_document::document::MapDocument::new(source.edit_base.unwrap());
    let io = EditorIo::new(egui::Context::default(), root.clone()).unwrap();
    let receive = || {
        io.results
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap()
    };
    assert!(matches!(receive(), Done::Scan(Ok(_))));
    assert!(matches!(receive(), Done::PlaytestScan(Ok(_))));
    let path = root.join("ares.yrrec");
    io.send(Job::Recover {
        snapshot: doc.snapshot(),
        path: path.clone(),
        meta: RecoveryMeta {
            version: 1,
            name: "ares.map".into(),
            directory: root.clone(),
            target: None,
            expected: None,
            resource_profile: None,
            reads_ares: None,
        },
    })
    .unwrap();
    assert!(matches!(receive(), Done::Recover { result: Ok(()), .. }));
    io.send(Job::Restore(path)).unwrap();
    let Done::Restore { result, .. } = receive() else {
        panic!("restore response")
    };
    let (base, meta) = result.unwrap();
    assert_eq!(meta.reads_ares, Some(true));
    assert!(base.reads_ares);
    assert_eq!(
        ra2_map_document::document::MapDocument::new(base).ini_text("Custom", "X"),
        "last"
    );
    drop(io);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_config_loads_mission_overrides_and_base_assets_without_changing_install() {
    use std::collections::BTreeMap;
    use vera20k_core::{
        assets::{asset_manager::AssetManager, csf_file::CsfFile},
        util::config::GameConfig,
    };

    let fixture = ra2_map_assets::test_support::Fixture::new();
    let empty: Vec<u8> = [0x43534620u32, 3, 0, 0, 0, 9]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let base = crate::campaign::merge_csf(
        &empty,
        &BTreeMap::from([("BASE:TEXT".into(), "原版文本".into())]),
    )
    .unwrap();
    fs::write(fixture.0.join("RA2MD.CSF"), &base).unwrap();
    fs::write(fixture.0.join("ARTMD.INI"), b"[Movies]\nBASE=base\n").unwrap();
    fs::write(fixture.0.join("expandmd01.mix"), b"archive bytes").unwrap();
    fs::write(fixture.0.join("VERA.INI"), b"[VERA]\nFullScreen=Yes\n").unwrap();
    let csf = crate::campaign::merge_csf(
        &base,
        &BTreeMap::from([("TSTX12345678".into(), "苏军正在逼近！".into())]),
    )
    .unwrap();
    let root = root();
    let game_dir = prepare_playtest_files(
        &root,
        &fixture.0,
        None,
        BTreeMap::from([
            ("ra2md.csf".into(), csf),
            ("artmd.ini".into(), b"[Movies]\nINTRO=intro\n".to_vec()),
            ("intro.bik".into(), b"mission movie".to_vec()),
            ("subtitlemd.txt".into(), b"mission subtitles".to_vec()),
        ]),
        &crate::playtest::PlayOptions::default(),
    )
    .unwrap();
    let config = GameConfig::load_from(&root, &root.join("vera20k.exe")).unwrap();
    assert_eq!(config.paths.ra2_dir, game_dir);
    let manager = AssetManager::from_ini_probe_root(&config.paths.ra2_dir).unwrap();
    let (loaded, _) =
        CsfFile::load_active(manager.ships_ares(), |name| manager.get_ref(name)).unwrap();
    assert_eq!(loaded.get("TSTX12345678"), Some("苏军正在逼近！"));
    assert_eq!(loaded.get("BASE:TEXT"), Some("原版文本"));
    assert_eq!(
        manager.get_ref("artmd.ini"),
        Some(b"[Movies]\nINTRO=intro\n".as_slice())
    );
    assert_eq!(
        manager.get_ref("intro.bik"),
        Some(b"mission movie".as_slice())
    );
    assert_eq!(
        manager.get_ref("subtitlemd.txt"),
        Some(b"mission subtitles".as_slice())
    );
    assert_eq!(
        manager.get_ref("gi.shp"),
        Some(fs::read(fixture.0.join("gi.shp")).unwrap().as_slice())
    );
    assert_eq!(
        fs::read(game_dir.join("expandmd01.mix")).unwrap(),
        b"archive bytes"
    );
    assert!(!game_dir.join("vera.ini").exists());
    // Writing a session's loose resource must never mutate the source install.
    fs::write(game_dir.join("temperatmd.ini"), b"session change").unwrap();
    assert_ne!(
        fs::read(fixture.0.join("temperatmd.ini")).unwrap(),
        b"session change"
    );
    assert_eq!(fs::read(fixture.0.join("RA2MD.CSF")).unwrap(), base);
    assert_eq!(
        fs::read(fixture.0.join("ARTMD.INI")).unwrap(),
        b"[Movies]\nBASE=base\n"
    );
    assert!(!fixture.0.join("intro.bik").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_without_mission_resources_keeps_the_original_asset_directory() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let root = root();
    let game_dir = prepare_playtest_files(
        &root,
        &fixture.0,
        None,
        Default::default(),
        &crate::playtest::PlayOptions::default(),
    )
    .unwrap();
    let config =
        vera20k_core::util::config::GameConfig::load_from(&root, &root.join("vera20k.exe"))
            .unwrap();
    assert_eq!(game_dir, fixture.0);
    assert_eq!(config.paths.ra2_dir, fixture.0);
    assert!(!root.join("assets").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_config_path_updates_preserve_other_sections_and_escape_values() {
    let original = "# comment\r\n[paths]\r\nra2_dir = 'old' # prior\r\n# mod = \"\"\r\n[profile]\r\nname = \"Commander\"\r\n";
    let updates = [
        ("paths", "ra2_dir", Some("C:\\Games\\RA2 \"YR\"")),
        ("paths", "mod", Some("Winter War")),
    ];
    let edited = edit_playtest_config(original, &updates).unwrap();
    assert_eq!(
        edited,
        "# comment\r\n[paths]\r\nra2_dir = \"C:\\\\Games\\\\RA2 \\\"YR\\\"\" # prior\r\nmod = \"Winter War\"\r\n# mod = \"\"\r\n[profile]\r\nname = \"Commander\"\r\n"
    );
    assert_eq!(edit_playtest_config(&edited, &updates).unwrap(), edited);
}

#[test]
fn playtest_config_uses_single_line_strings_and_bare_keys() {
    let original = "\u{feff}[paths] # settings\n'ra2_dir'='old'\n[ini]\nprofile = 'yr'\n";
    let value = "C:\\玩家\\O'Brien #1\\\"YR\"\t\n\r\u{7f}";
    let updates = [
        ("paths", "ra2_dir", Some(value)),
        ("ini", "profile", Some("custom")),
        ("ini", "sound", None),
    ];
    let edited = edit_playtest_config(original, &updates).unwrap();
    assert!(edited.starts_with("[paths] # settings\nra2_dir=\""));
    assert_eq!(edited.lines().count(), 4);
    let doc = edited.parse::<toml_edit::DocumentMut>().unwrap();
    assert_eq!(doc["paths"]["ra2_dir"].as_str(), Some(value));
    assert_eq!(doc["ini"]["profile"].as_str(), Some("custom"));
    assert!(doc["ini"].get("sound").is_none());
}

#[test]
fn playtest_config_quoted_table_and_keys_load_in_the_engine() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let session = tempfile::tempdir().unwrap();
    let text = edit_playtest_config(
        "# header\r\n['paths'] # paths\r\n# game\r\n'ra2_dir' = 'old' # keep\r\n",
        &[
            ("paths", "ra2_dir", Some(&fixture.0.to_string_lossy())),
            (
                "paths",
                "settings_dir",
                Some(&session.path().join("settings").to_string_lossy()),
            ),
        ],
    )
    .unwrap();
    crate::playtest::PlayOptions::default()
        .write_settings(&session.path().join("settings"))
        .unwrap();
    fs::write(session.path().join("config.toml"), &text).unwrap();
    let config = vera20k_core::util::config::GameConfig::load_from(
        session.path(),
        &session.path().join("vera20k.exe"),
    )
    .unwrap();
    assert_eq!(config.paths.ra2_dir, fixture.0);
    assert!(text.starts_with("# header\r\n[paths] # paths\r\n# game\r\nra2_dir = "));
    assert!(text.contains(" # keep\r\n"));
}

#[test]
fn playtest_config_rejects_malformed_or_conflicting_tables() {
    for text in [
        "[paths",
        "paths = 1",
        "[paths]\nra2_dir = 42",
        "[paths]\nra2_dir = { nested = 'value' }",
        "[paths]\n[paths]",
        "[paths.ra2_dir]\n",
    ] {
        assert!(edit_playtest_config(text, &[("paths", "ra2_dir", Some("game"))]).is_err());
    }
}

#[test]
fn playtest_activates_a_selected_native_mod_in_its_isolated_profile() {
    use ra2_map_assets::map_resources::{MapResources, ResourcePath};

    let game = ra2_map_assets::test_support::Fixture::new();
    let stock_csf = {
        let mut bytes = b" FSC".to_vec();
        for word in [3u32, 1, 1, 0, 9] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.extend_from_slice(b" LBL");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(b"GUI:OK");
        bytes.extend_from_slice(b" RTS");
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend("OK".encode_utf16().flat_map(|unit| (!unit).to_le_bytes()));
        bytes
    };
    fs::write(game.0.join("ra2md.csf"), stock_csf).unwrap();
    for archive in [
        "ra2md.mix",
        "ra2.mix",
        "cachemd.mix",
        "cache.mix",
        "localmd.mix",
        "local.mix",
        "conqmd.mix",
        "conquer.mix",
        "cameomd.mix",
        "cameo.mix",
    ] {
        fs::write(game.0.join(archive), [0u8; 10]).unwrap();
    }
    let root = root();
    let source = root.join("mission.yrm");
    let mut bytes = ra2_map_document::new_map::NewMapOptions {
        width: 40,
        height: 25,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(
        "\n[VeraUI]\nParts=Caption\n[VeraUI.Caption]\nType=Button\nLabel=中文按钮\nArt=ra2ui_default.pcx\n".as_bytes(),
    );
    fs::write(&source, &bytes).unwrap();

    let mod_root = root.join("RedOpenSource");
    fs::create_dir(&mod_root).unwrap();
    fs::write(
        mod_root.join("mod.ini"),
        b"[Mod]\nName=RedOpenSource\nVersion=1\n[Files]\nRules=modrules.ini\nArt=modart.ini\nAI=modai.ini\n",
    )
    .unwrap();
    fs::write(mod_root.join("probe.webp"), b"mod picture").unwrap();
    let pack = mod_root.join("hd_art/pack");
    fs::create_dir_all(pack.join("ground")).unwrap();
    // Ground-only packs are valid even without a sprite reference palette.
    fs::write(pack.join("ground/Plans_Tem.TSV"), b"ground plan").unwrap();
    fs::write(pack.join("ground/Plans_Tem.webp"), b"ground sheet").unwrap();
    fs::write(pack.join("ground/notes.tsv"), b"unrelated").unwrap();
    fs::write(
        mod_root.join("modrules.ini"),
        b"[General]\nCrateMinimum=7\n",
    )
    .unwrap();
    fs::write(mod_root.join("modart.ini"), b"[VehicleTypes]\n").unwrap();
    fs::write(mod_root.join("modai.ini"), b"[AITriggerTypes]\n").unwrap();
    fs::write(
        mod_root.join("expandmd97.mix"),
        vera20k_core::assets::asset_manager::test_support::make_new_format_mix_bytes(
            "mod-probe.bin",
            b"from selected mod archive",
        ),
    )
    .unwrap();
    let resources = MapResources {
        directories: vec![ResourcePath::map(&mod_root)],
        ..Default::default()
    };
    resources.write(&source).unwrap();

    let session = SessionResources::read(&game.0, Some(&source), None).unwrap();
    let folder = root.join("session");
    fs::create_dir(&folder).unwrap();
    let prepared = session
        .prepare(&bytes, &folder, &crate::playtest::PlayOptions::default())
        .unwrap();
    let config =
        vera20k_core::util::config::GameConfig::load_from(&folder, &folder.join("vera20k.exe"))
            .unwrap();

    assert_eq!(config.paths.ra2_dir, prepared.directory);
    assert_eq!(config.paths.mod_name(), Some("MapResources"));
    let staged_mod = config.paths.mods_dir().join("MapResources");
    assert_eq!(
        fs::read(staged_mod.join("mod.ini")).unwrap(),
        fs::read(mod_root.join("mod.ini")).unwrap()
    );
    assert_eq!(
        fs::read(staged_mod.join("expandmd97.mix")).unwrap(),
        fs::read(mod_root.join("expandmd97.mix")).unwrap()
    );
    assert!(!staged_mod.join("probe.webp").exists());
    let staged_pack = crate::map_picture::session_hd_pack(&folder, &prepared.directory).unwrap();
    assert_eq!(
        fs::read(staged_pack.join("ground/plans_tem.tsv")).unwrap(),
        b"ground plan"
    );
    assert_eq!(
        fs::read(staged_pack.join("ground/plans_tem.webp")).unwrap(),
        b"ground sheet"
    );
    assert!(!staged_pack.join("ground/notes.tsv").exists());
    // The ordinary resource-view merge keeps loose mod files in the session's
    // asset root, while the selected Mod contributes its manifest and archives.
    assert_eq!(
        fs::read(prepared.directory.join("probe.webp")).unwrap(),
        b"mod picture"
    );

    let selected = vera20k_core::util::mod_package::ModFolder::loose(staged_mod.clone());
    let definition =
        vera20k_core::assets::mod_definition::ModDefinition::read(&staged_mod).unwrap();
    let mod_resources =
        vera20k_core::assets::asset_manager::mod_resources(&selected, &definition, &config.ini)
            .unwrap();
    let manager = vera20k_core::assets::asset_manager::AssetManager::with_mod_and_ares(
        &config.paths.ra2_dir,
        Some(&selected),
        vera20k_core::assets::asset_manager::MediaArchiveMode::STOCK_DIGITAL,
        prepared.ares,
        &mod_resources.archives,
    )
    .unwrap()
    .with_resource_config(&mod_resources)
    .unwrap();
    assert_eq!(manager.ini_roots().rules(), "modrules.ini");
    let rules = vera20k_core::rules::ini_parser::IniFile::from_bytes(
        manager.get_ref(manager.ini_roots().rules()).unwrap(),
    )
    .unwrap();
    assert_eq!(
        rules
            .section_or_empty("General")
            .read_int("CrateMinimum", 0),
        7
    );
    assert_eq!(
        manager.get_ref("mod-probe.bin"),
        Some(&b"from selected mod archive"[..])
    );
    assert_eq!(
        manager.get_ref(ra2_map_assets::ui_art::DEFAULT_ART),
        Some(ra2_map_assets::ui_art::DEFAULT_PCX)
    );
    let compiled = crate::map_ui_text::compile(&bytes).unwrap();
    let (label, text) = compiled.strings.iter().next().unwrap();
    for table in [
        prepared.directory.join("ra2md.csf"),
        staged_mod.join("ra2md.csf"),
    ] {
        let bytes = fs::read(table).unwrap();
        let strings = vera20k_core::assets::csf_file::CsfFile::from_bytes(&bytes).unwrap();
        assert_eq!(strings.get(label), Some(text.as_str()));
        assert_eq!(strings.get("GUI:OK"), Some("OK"));
    }
    drop(session);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_resolves_default_art_without_csf_or_a_saved_map() {
    use ra2_map_assets::ui_art::{DEFAULT_ART, DEFAULT_PCX};
    use vera20k_core::assets::{asset_manager::AssetManager, pcx_file::PcxFile};
    let game = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let folder = tempfile::tempdir().unwrap();
    let mut bytes = ra2_map_document::new_map::NewMapOptions::default()
        .bytes()
        .unwrap();
    bytes.extend_from_slice(b"\n[VeraUI]\nParts=Row\n[VeraUI.Row]\nType=Row\nParts=Photo\n[VeraUI.Photo]\nType=Image\nArt=ra2ui_default.pcx\n");
    let session = SessionResources::read(&game.0, None, None).unwrap();
    let prepared = session
        .prepare(
            &bytes,
            folder.path(),
            &crate::playtest::PlayOptions::default(),
        )
        .unwrap();
    assert_eq!(prepared.bytes, bytes);
    let name = prepared
        .map
        .ini
        .section_or_empty("VeraUI.Photo")
        .read_string("Art", "", 128);
    assert_eq!(name, DEFAULT_ART);
    let manager = AssetManager::from_ini_probe_root(&prepared.directory).unwrap();
    let asset = manager.get_ref(&name).unwrap();
    assert_eq!(asset, DEFAULT_PCX);
    let image = PcxFile::from_bytes(asset).unwrap();
    // VERA's native UI decoder rejects direct RGB when built without Phobos.
    assert!(image.is_indexed());
    assert_eq!((image.width, image.height), (256, 192));
    assert!(!game.0.join(DEFAULT_ART).exists());
}

#[test]
fn playtest_keeps_plain_resource_directories_out_of_the_mod_profile() {
    use ra2_map_assets::map_resources::{MapResources, ResourcePath};

    let game = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let root = root();
    let source = root.join("plain-resources.yrm");
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 40,
        height: 25,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    fs::write(&source, &bytes).unwrap();
    let assets = root.join("plain-assets");
    fs::create_dir(&assets).unwrap();
    fs::write(assets.join("probe.webp"), b"loose map asset").unwrap();
    MapResources {
        directories: vec![ResourcePath::map(&assets)],
        ..Default::default()
    }
    .write(&source)
    .unwrap();

    let session = SessionResources::read(&game.0, Some(&source), None).unwrap();
    let folder = root.join("plain-session");
    fs::create_dir(&folder).unwrap();
    let prepared = session
        .prepare(&bytes, &folder, &crate::playtest::PlayOptions::default())
        .unwrap();
    let config =
        vera20k_core::util::config::GameConfig::load_from(&folder, &folder.join("vera20k.exe"))
            .unwrap();
    assert_eq!(config.paths.mod_name(), None);
    assert_eq!(
        fs::read(prepared.directory.join("probe.webp")).unwrap(),
        b"loose map asset"
    );
    assert!(!config.paths.mods_dir().join("MapResources").exists());

    drop(session);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_mod_staging_normalizes_names_before_resource_overlays() {
    let root = root();
    let native = root.join("native");
    let overlay = root.join("overlay");
    let staged = root.join("staged");
    fs::create_dir(&native).unwrap();
    fs::create_dir(&overlay).unwrap();
    let manifest = b"[Mod]\nName=legacy-\xe9\n";
    fs::write(native.join("MOD.INI"), manifest).unwrap();
    fs::write(native.join("EXPANDMD99.MIX"), b"original").unwrap();
    stage_playtest_mod(&native, &staged).unwrap();
    let names = || {
        let mut names: Vec<_> = fs::read_dir(&staged)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(), ["expandmd99.mix", "mod.ini"]);
    fs::write(overlay.join("expandmd99.mix"), b"override").unwrap();
    stage_session_assets(&staged, &[overlay.as_path()], Default::default()).unwrap();
    assert_eq!(names(), ["expandmd99.mix", "mod.ini"]);
    assert_eq!(
        fs::read(staged.join("expandmd99.mix")).unwrap(),
        b"override"
    );
    assert_eq!(
        fs::read(native.join("EXPANDMD99.MIX")).unwrap(),
        b"original"
    );
    pin_playtest_mod_loading(&staged).unwrap();
    assert!(
        fs::read(staged.join("mod.ini"))
            .unwrap()
            .starts_with(manifest)
    );
    assert_eq!(fs::read(native.join("MOD.INI")).unwrap(), manifest);
    // A second pass is inert, and explicit file/archive/extension declarations
    // are retained byte for byte rather than replaced by session defaults.
    let pinned = fs::read(staged.join("mod.ini")).unwrap();
    pin_playtest_mod_loading(&staged).unwrap();
    assert_eq!(fs::read(staged.join("mod.ini")).unwrap(), pinned);
    for declarations in [
        b"[Files]\nArt=custom.ini\n".as_slice(),
        b"[Archives]\nExpansionPrefix=custom\n".as_slice(),
        b"[Extensions]\nAres=yes\n".as_slice(),
    ] {
        fs::write(staged.join("mod.ini"), declarations).unwrap();
        pin_playtest_mod_loading(&staged).unwrap();
        assert_eq!(fs::read(staged.join("mod.ini")).unwrap(), declarations);
    }
    let mut maximum_metadata = b"[Mod]\nName=Large manifest\nVersion=1\nAuthor=Author\nAbout=About\nTerms=Terms\nNeeds=Needs\n[HUD]\nUnitCommandPanel=yes\nRadarCoverage=yes\n;".to_vec();
    maximum_metadata.resize(64 * 1024, b'x');
    fs::write(staged.join("mod.ini"), &maximum_metadata).unwrap();
    let before = vera20k_core::assets::mod_definition::ModDefinition::read(&staged).unwrap();
    pin_playtest_mod_loading(&staged).unwrap();
    let after = vera20k_core::assets::mod_definition::ModDefinition::read(&staged).unwrap();
    assert!(after.declares_loading());
    assert_eq!(after.name, before.name);
    assert_eq!(after.version, before.version);
    assert_eq!(after.author, before.author);
    assert_eq!(after.about, before.about);
    assert_eq!(after.terms, before.terms);
    assert_eq!(after.needs, before.needs);
    assert!(after.unit_command_panel && after.radar_coverage);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn staged_archive_overrides_never_modify_original_hard_links() {
    let root = root();
    let original = root.join("original.mix");
    fs::write(&original, b"original archive").unwrap();
    let overrides = root.join("overrides");
    fs::create_dir(&overrides).unwrap();
    fs::write(overrides.join("base.mix"), b"replacement archive").unwrap();
    for payload in [false, true] {
        let staged = root.join(format!("staged-{payload}"));
        fs::create_dir(&staged).unwrap();
        ra2_map_assets::resource_view::stage_file(&original, &staged.join("base.mix")).unwrap();
        let resources = if payload {
            [("base.mix".into(), b"replacement archive".to_vec())].into()
        } else {
            Default::default()
        };
        stage_session_assets(&staged, &[overrides.as_path()], resources).unwrap();
        assert_eq!(
            fs::read(staged.join("base.mix")).unwrap(),
            b"replacement archive"
        );
        assert_eq!(fs::read(&original).unwrap(), b"original archive");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_preserves_game_folder_art_for_picture_fallback() {
    use ra2_map_assets::map_resources::{MapResources, ResourcePath};
    use vera20k_core::assets::asset_manager::{AssetManager, MediaArchiveMode};
    let game = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let base_art = b"; picture pack\n[PICT]\nPicture=pack.png\nPictureSize=1,1\n";
    fs::write(game.0.join("artmd.ini"), base_art).unwrap();
    fs::write(
        game.0.join("rulesmd.ini"),
        b"[InfantryTypes]\n0=PICT\n[PICT]\nImage=PICT\n",
    )
    .unwrap();
    fs::write(
        game.0.join("pack.png"),
        vera20k_core::assets::picture_file::encode_frames(1, 1, &[vec![255, 10, 20, 255]]).unwrap(),
    )
    .unwrap();
    let root = root();
    for (native_mod, client_metadata) in [
        (false, 0),
        (true, 0),
        (false, 1),
        (true, 1),
        (false, 2),
        (true, 2),
    ] {
        let source = root.join(format!("picture-{native_mod}-{client_metadata}.yrm"));
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 25,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        fs::write(&source, &bytes).unwrap();
        let patch = root.join(format!("patch-{native_mod}-{client_metadata}"));
        fs::create_dir(&patch).unwrap();
        let patch_art = b"; legacy mod\n[PICT]\nImage=PICT\n";
        fs::write(patch.join("artmd.ini"), patch_art).unwrap();
        if native_mod {
            fs::write(
                patch.join("mod.ini"),
                b"[Mod]\nName=PictureTest\nVersion=1\n",
            )
            .unwrap();
        }
        if client_metadata != 0 {
            // Ordinary resource folders may carry unused launcher metadata.
            // Creating an isolated Mod must not opt into a new loader policy.
            fs::create_dir(patch.join("Resources")).unwrap();
            fs::write(
                patch.join("Resources/ClientDefinitions.ini"),
                if client_metadata == 2 {
                    format!("[Settings]\nUnused={}\n", "x".repeat(4096))
                } else {
                    "[Settings]\n".to_owned()
                },
            )
            .unwrap();
            fs::create_dir(patch.join("INI")).unwrap();
            fs::write(patch.join("INI/MPMaps.ini"), b"[GameModes]\n0=Standard\n").unwrap();
        }
        MapResources {
            directories: vec![ResourcePath::map(&patch)],
            ..Default::default()
        }
        .write(&source)
        .unwrap();
        let session = SessionResources::read(&game.0, Some(&source), None).unwrap();
        let folder = root.join(format!("session-{native_mod}-{client_metadata}"));
        fs::create_dir(&folder).unwrap();
        let prepared = session
            .prepare(&bytes, &folder, &Default::default())
            .unwrap();
        let config =
            vera20k_core::util::config::GameConfig::load_from(&folder, &folder.join("vera20k.exe"))
                .unwrap();
        let staged = config.paths.mods_dir().join("MapResources");
        assert_eq!(config.paths.mod_name(), Some("MapResources"));
        let selected = vera20k_core::util::mod_package::ModFolder::loose(staged.clone());
        let definition =
            vera20k_core::assets::mod_definition::ModDefinition::read(&staged).unwrap();
        let resources =
            vera20k_core::assets::asset_manager::mod_resources(&selected, &definition, &config.ini)
                .unwrap();
        assert!(resources.client_install.is_none());
        let mut manager = AssetManager::with_mod_and_ares(
            &prepared.directory,
            Some(&selected),
            MediaArchiveMode::STOCK_DIGITAL,
            prepared.ares,
            &resources.archives,
        )
        .unwrap()
        .with_resource_config(&resources)
        .unwrap();
        assert_eq!(
            manager
                .base_asset_candidates("artmd.ini", 64 << 20)
                .next()
                .unwrap()
                .0,
            base_art,
            "the game's picture declarations must remain a separate base source"
        );
        assert_eq!(manager.get_ref("artmd.ini").unwrap(), patch_art);
        let theater = vera20k_core::map::theater::load_theater(&mut manager, "TEMPERATE").unwrap();
        let catalog = ra2_map_assets::catalog::Catalog::load(&manager, &theater);
        assert_eq!(
            catalog
                .art
                .resolve_declared_picture("PICT", "PICT")
                .unwrap()
                .1
                .file,
            "pack.png"
        );
        fs::write(staged.join("artmd.ini"), b"session-only edit").unwrap();
        assert_eq!(fs::read(patch.join("artmd.ini")).unwrap(), patch_art);
        assert_eq!(fs::read(game.0.join("artmd.ini")).unwrap(), base_art);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_window_options_are_written_to_the_isolated_vera_profile() {
    let root = root();
    let settings = root.join("settings");
    let mut options = crate::playtest::PlayOptions::default();
    for display in [None, Some(r"\\.\DISPLAY2".to_owned())] {
        for full_screen in [true, false] {
            options.display = display.clone();
            options.full_screen = full_screen;
            options.zoom = if full_screen { 150 } else { 100 };
            options.write_settings(&settings).unwrap();
            let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(
                &fs::read(settings.join("VERA.INI")).unwrap(),
            )
            .unwrap();
            let vera = ini.section_or_empty("VERA");
            assert_eq!(vera.read_bool("FullScreen", !full_screen), full_screen);
            let video = ini.section_or_empty("Video");
            assert!(!video.is_present("ScreenWidth"));
            assert!(!video.is_present("ScreenHeight"));
            assert_eq!(vera.read_int("Zoom", -1), options.zoom as i32);
            assert!(!vera.is_present("WindowWidth"));
            assert!(!vera.is_present("WindowHeight"));
            assert_eq!(
                vera.read_name("Display", 128).unwrap_or_default(),
                display.as_deref().unwrap_or_default(),
            );
        }
    }
    for (mission, enabled, expected) in [
        (true, false, false),
        (false, false, false),
        (false, true, true),
        (true, true, false),
    ] {
        options.mission = mission;
        options.dropship_loadout = enabled;
        options.automation_allowed = !enabled;
        options.write_settings(&settings).unwrap();
        let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(
            &fs::read(settings.join("VERA.INI")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            ini.section_or_empty("VERA")
                .read_bool("DropshipLoadout", !expected),
            expected
        );
        let automation = !mission && !enabled;
        assert_eq!(
            ini.section_or_empty("VERA")
                .read_bool("AutomationAllowed", !automation),
            automation
        );
    }
    options.display = Some("DISPLAY2\r\n[Audio]".into());
    assert!(options.write_settings(&root.join("invalid")).is_err());
    assert!(!root.join("invalid").exists());
    options.display = None;
    for zoom in [0, 100, 200] {
        options.zoom = zoom;
        options.write_settings(&settings).unwrap();
        let ini = vera20k_core::rules::ini_parser::IniFile::from_bytes(
            &fs::read(settings.join("VERA.INI")).unwrap(),
        )
        .unwrap();
        assert_eq!(
            ini.section_or_empty("VERA").read_int("Zoom", -1),
            zoom as i32
        );
    }
    for percent in [25, 50, 75, 99, 125, 10050] {
        options.zoom = percent;
        assert!(options.write_settings(&root.join("invalid")).is_err());
    }
    assert!(!root.join("invalid").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_checks_map_assets_and_detects_changed_resources() {
    use ra2_map_assets::{map_resources::MapResources, profile::Revision};

    let fixture = ra2_map_assets::test_support::Fixture::new();
    let root = root();
    let assets = root.join("任意素材名");
    fs::create_dir(&assets).unwrap();
    fs::write(assets.join("custom.shp"), b"custom sprite").unwrap();
    let source = root.join("campus.yrm");
    MapResources {
        directories: vec![ra2_map_assets::map_resources::ResourcePath::map(&assets)],
        ..Default::default()
    }
    .write(&source)
    .unwrap();
    let resources = MapResources::read(&source).unwrap().unwrap();
    let revision = Revision::scan_with_resources(&fixture.0, Some(&resources), &|| false).unwrap();
    assert_ne!(revision, Revision::scan(&fixture.0).unwrap());
    SessionResources::read(&fixture.0, Some(&source), Some(&revision.id())).unwrap();
    assert!(SessionResources::read(&fixture.0, None, Some(&revision.id())).is_err());
    fs::write(assets.join("custom.shp"), b"changed sprite").unwrap();
    assert!(SessionResources::read(&fixture.0, Some(&source), Some(&revision.id())).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn saved_and_published_maps_carry_ordered_sources_and_failed_saves_restore_sidecars() {
    use ra2_map_assets::map_resources::{AresMode, MapResources, PathBase, ResourcePath};
    let root = root();
    let assets = root.join("custom");
    fs::create_dir(&assets).unwrap();
    let source = root.join("source.yrm");
    let output = root.join("out");
    fs::create_dir(&output).unwrap();
    let resources = MapResources {
        directories: vec![
            ResourcePath::map(&assets),
            ResourcePath {
                path: "shared".into(),
                base: PathBase::Game,
            },
        ],
        ares: AresMode::Off,
        ..Default::default()
    };
    resources.write(&source).unwrap();
    let resolved = MapResources::read(&source).unwrap().unwrap();
    let target = output.join("published.map");
    replace_map_with_resources(&target, &fixture(), None, Some(&resolved), true).unwrap();
    assert_eq!(MapResources::read(&target).unwrap(), Some(resolved.clone()));
    let old_sidecar = fs::read(MapResources::sidecar(&target)).unwrap();
    let old_map = fs::read(&target).unwrap();
    assert!(
        replace_map_with_resources(&target, b"broken", Some(Stamp::bytes(&old_map)), None, true)
            .is_err()
    );
    assert_eq!(fs::read(&target).unwrap(), old_map);
    assert_eq!(
        fs::read(MapResources::sidecar(&target)).unwrap(),
        old_sidecar
    );
    let blocked = output.join("blocked.map");
    fs::create_dir(MapResources::sidecar(&blocked)).unwrap();
    assert!(replace_map_with_resources(&blocked, &fixture(), None, Some(&resolved), true).is_err());
    assert!(!blocked.exists());
    let valid = MapResources::default();
    replace_map_with_resources(
        &target,
        &fixture(),
        Some(Stamp::bytes(&old_map)),
        Some(&valid),
        true,
    )
    .unwrap();
    assert!(MapResources::read(&target).unwrap().unwrap().is_empty());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn rollback_does_not_overwrite_or_delete_an_externally_changed_sidecar() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("published.map");
    let sidecar = MapResources::sidecar(&target);
    fs::write(&sidecar, b"external").unwrap();
    assert!(update_sidecar(&target, Some(b"staged"), Some(b"previous")).is_err());
    assert!(update_sidecar(&target, Some(b"staged"), None).is_err());
    assert_eq!(fs::read(sidecar).unwrap(), b"external");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn publish_without_overwrite_protects_both_map_and_resource_sidecar() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("published.map");
    let sidecar = MapResources::sidecar(&target);
    let publish = |resources: Option<&MapResources>| {
        publish_map_with_resources(&target, &fixture(), resources, false)
    };
    fs::write(&sidecar, b"other configuration").unwrap();
    assert!(publish(None).is_err());
    assert!(publish(Some(&MapResources::default())).is_err());
    assert_eq!(fs::read(&sidecar).unwrap(), b"other configuration");
    assert!(!target.exists());
    fs::remove_file(&sidecar).unwrap();
    fs::write(&target, b"other map").unwrap();
    assert!(publish(Some(&MapResources::default())).is_err());
    assert_eq!(fs::read(&target).unwrap(), b"other map");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn locked_map_restores_exact_sidecar_and_leaves_a_complete_recovery_file() {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("locked.map");
    let sidecar = MapResources::sidecar(&target);
    let original = fixture();
    fs::write(&target, &original).unwrap();
    fs::write(&sidecar, b"legacy, not JSON").unwrap();
    // Readers and writers may open the map, but it cannot be renamed over.
    let _lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&target)
        .unwrap();
    let mut edited = original.clone();
    edited.extend_from_slice(b"\n; edited\n");
    let error = replace_map_with_resources(
        &target,
        &edited,
        Some(Stamp::bytes(&original)),
        Some(&MapResources::default()),
        true,
    )
    .unwrap_err();
    assert_eq!(fs::read(&target).unwrap(), original);
    assert_eq!(fs::read(&sidecar).unwrap(), b"legacy, not JSON");
    let files: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    let temp = files
        .iter()
        .find(|p| p.extension().is_some_and(|ext| ext == "tmp"))
        .unwrap();
    assert_eq!(fs::read(temp).unwrap(), edited);
    assert!(error.to_string().contains(temp.to_string_lossy().as_ref()));
    assert_eq!(files.len(), 4); // Map, sidecar, backup, recovery.
}

#[test]
fn playtest_stages_map_assets_with_case_insensitive_precedence_and_write_isolation() {
    use std::collections::BTreeMap;
    use vera20k_core::assets::asset_manager::AssetManager;

    let fixture = ra2_map_assets::test_support::Fixture::new();
    let root = root();
    let assets = root.join("custom-resources");
    fs::create_dir(&assets).unwrap();
    fs::write(fixture.0.join("expandmd01.mix"), b"base archive").unwrap();
    fs::write(assets.join("GI.SHP"), b"map sprite").unwrap();
    fs::write(assets.join("custom.pal"), b"map palette").unwrap();
    fs::write(assets.join("isotem.pal"), b"map terrain palette").unwrap();
    fs::write(assets.join("OVERRIDE.SHP"), b"map resource").unwrap();
    fs::write(assets.join("RA2MD.INI"), b"do not import settings").unwrap();
    let session = root.join("session");
    fs::create_dir(&session).unwrap();
    let game = prepare_playtest_files(
        &session,
        &fixture.0,
        Some(&assets),
        BTreeMap::from([("override.shp".into(), b"mission override".to_vec())]),
        &Default::default(),
    )
    .unwrap();
    let manager = AssetManager::from_ini_probe_root(&game).unwrap();
    assert_eq!(manager.get_ref("gi.shp"), Some(b"map sprite".as_slice()));
    assert_eq!(
        manager.get_ref("custom.pal"),
        Some(b"map palette".as_slice())
    );
    assert_eq!(
        manager.get_ref("isotem.pal"),
        Some(b"map terrain palette".as_slice())
    );
    assert_eq!(
        manager.get_ref("override.shp"),
        Some(b"mission override".as_slice())
    );
    assert!(manager.get_ref("clear01.tem").is_some());
    assert_eq!(
        fs::read(game.join("expandmd01.mix")).unwrap(),
        b"base archive"
    );
    assert!(!game.join("ra2md.ini").exists());
    fs::write(game.join("gi.shp"), b"session edit").unwrap();
    assert_eq!(fs::read(assets.join("GI.SHP")).unwrap(), b"map sprite");
    assert_ne!(fs::read(fixture.0.join("gi.shp")).unwrap(), b"session edit");
    let second = root.join("no-payload");
    fs::create_dir(&second).unwrap();
    let game = prepare_playtest_files(
        &second,
        &fixture.0,
        Some(&assets),
        BTreeMap::new(),
        &Default::default(),
    )
    .unwrap();
    assert_eq!(fs::read(game.join("gi.shp")).unwrap(), b"map sprite");
    drop(manager);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn embedded_preview_export_preserves_custom_pixels_and_rejects_missing_or_broken_pack() {
    let root = root();
    let path = root.join("自定义预览.png");
    let old_temp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&old_temp, b"unrelated file").unwrap();
    let rgba = [1, 2, 3, 255, 120, 80, 40, 255, 250, 240, 230, 255];
    // The thumbnail is custom artwork, independent of terrain and game assets.
    let bytes = ra2_map_document::preview::embed(b"[Basic]\nName=Custom\n", 3, 1, &rgba).unwrap();
    let size = crate::publication::preview_png(&bytes, &path).unwrap();
    assert_eq!(size, [3, 1]);
    let image = image::open(&path).unwrap().to_rgba8();
    assert_eq!(image.dimensions(), (3, 1));
    assert_eq!(image.as_raw(), &rgba);
    // Replacing an existing output also works on Windows.
    crate::publication::preview_png(&bytes, &path).unwrap();
    let exported = fs::read(&path).unwrap();
    let error = crate::publication::preview_png(b"[Basic]\nName=NoPreview\n", &path).unwrap_err();
    assert!(format!("{error:#}").contains("PreviewPack"));
    assert!(
        crate::publication::preview_png(
            b"[Preview]\nSize=0,0,3,1\n[PreviewPack]\n1=invalid!\n",
            &path,
        )
        .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), exported);
    assert_eq!(fs::read(&old_temp).unwrap(), b"unrelated file");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn hd_preview_failure_preserves_existing_png_and_snapshot() {
    let root = root();
    let path = root.join("高清预览.png");
    fs::write(&path, b"keep existing output").unwrap();
    let bytes = fixture();
    let original = bytes.clone();
    let error = crate::map_picture::export(
        &bytes,
        &root.join("missing-engine.exe"),
        &root,
        &root,
        &path,
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("VERA20k"));
    assert_eq!(fs::read(&path).unwrap(), b"keep existing output");
    assert_eq!(bytes, original);
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires retail RA2_DIR, VERA20K_EXE and a GPU"]
fn retail_engine_hd_preview_exports_the_current_snapshot() {
    let directory = PathBuf::from(std::env::var_os("RA2_DIR").expect("RA2_DIR required"));
    let exe = PathBuf::from(std::env::var_os("VERA20K_EXE").expect("VERA20K_EXE required"));
    let root = root();
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: 40,
        height: 25,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let path = root.join("高清预览.png");
    fs::write(&path, b"previous output").unwrap();
    let size = crate::map_picture::export(&bytes, &exe, &directory, &root, &path).unwrap();
    let image = image::open(&path).unwrap().to_rgb8();
    assert_eq!([image.width(), image.height()], size);
    assert!(size.iter().all(|side| *side > 0 && *side <= 4096));
    assert!(image.pixels().any(|p| p.0 != [0; 3]));
    assert_eq!(fs::read_dir(root.join("map-pictures")).unwrap().count(), 0);
    fs::remove_dir_all(root).unwrap();
}

#[test]
#[ignore = "requires retail RA2_DIR, VERA20K_EXE, RA2_MAP, PLAYTEST_OUTPUT and a desktop"]
fn retail_map_assets_playtest_uses_the_loaded_profile() {
    use ra2_map_assets::{assets::Install, map_resources::MapResources};
    use ra2_map_document::{document::MapDocument, source::SourceMap};
    use std::time::{Duration, Instant};

    let directory = PathBuf::from(std::env::var_os("RA2_DIR").expect("RA2_DIR required"));
    let source = PathBuf::from(std::env::var_os("RA2_MAP").expect("RA2_MAP required"));
    let exe = PathBuf::from(std::env::var_os("VERA20K_EXE").expect("VERA20K_EXE required"));
    let output =
        PathBuf::from(std::env::var_os("PLAYTEST_OUTPUT").expect("PLAYTEST_OUTPUT required"));
    fs::create_dir_all(&output).unwrap();
    let resources = MapResources::read(&source).unwrap();
    let install = Install::open_with_resources(&directory, resources, &|| false).unwrap();
    let bytes = fs::read(&source).unwrap();
    let (map, _) = SourceMap::parse(source.display().to_string(), "test".into(), bytes).unwrap();
    let mut doc = MapDocument::new(map.edit_base.unwrap());
    doc.resource_profile = Some(install.revision.id());
    let io = EditorIo::new(egui::Context::default(), output.clone()).unwrap();
    io.send(Job::Play {
        options: Default::default(),
        snapshot: doc.snapshot(),
        exe,
        directory,
        source: Some(source),
        root: output.clone(),
    })
    .unwrap();
    let mut process = loop {
        let result = io.results.recv_timeout(Duration::from_secs(120)).unwrap();
        if let Done::Play(result) = result {
            break result.unwrap();
        }
    };
    let started = Instant::now();
    let mut status = None;
    while started.elapsed() < Duration::from_secs(10) {
        status = process.child.try_wait().unwrap();
        if status.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let running = status.is_none();
    if running {
        process.child.kill().unwrap();
    }
    process.child.wait().unwrap();
    let provenance: serde_json::Value =
        serde_json::from_slice(&fs::read(process.folder.join("editor-session.json")).unwrap())
            .unwrap();
    assert_eq!(
        provenance["resource_profile"],
        serde_json::to_value(&*install.revision).unwrap()
    );
    fs::write(
        output.join("report.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "passed": running,
            "running_seconds": started.elapsed().as_secs_f64(),
            "session": process.folder,
            "resource_profile": *install.revision,
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(
        running,
        "playtest exited early: {status:?}, logs: {}",
        process.folder.display()
    );
}
#[test]
fn preview_includes_the_last_waypoint_when_publication_terminates_its_line() {
    use ra2_map_document::{new_map::NewMapOptions, preview};
    use vera20k_core::map::scenario_menu::preview_source_bounds_from_verified_source;

    let resources = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let mut bytes = b"[Header]\r\nNumberStartingPoints=1\r\nWaypoint1=1,2\r\n".to_vec();
    let map = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(map.strip_suffix(b"\r\n").unwrap());
    assert_eq!(validate(&bytes).unwrap().waypoints.len(), 1);
    for saved in [
        crate::publication::Publisher::default()
            .map_bytes(bytes.clone(), &resources.0)
            .unwrap(),
        preview::embed(&bytes, 1, 1, &[0; 4]).unwrap(),
        preview::save_without_render(&bytes).unwrap(),
    ] {
        let reopened = validate(&saved).unwrap();
        let frame = preview_source_bounds_from_verified_source(&reopened.ini).unwrap();
        assert_eq!(reopened.waypoints.len(), 2);
        assert_eq!(frame.start_points.len(), reopened.waypoints.len());
        let last = reopened.waypoints[&1];
        let (x, y) = (i32::from(last.rx), i32::from(last.ry));
        let point = frame.start_points[1];
        assert_eq!((point.x, point.y), ((x - y + 512) / 2, (x + y + 1) / 2));
    }
}

#[test]
fn save_worker_preserves_named_maps_with_and_without_preview_resources() {
    use ra2_map_document::{
        document::{Baseline, MapDocument},
        new_map::NewMapOptions,
    };
    let resources = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let root = root();
    let bytes = NewMapOptions {
        title: "Named battlefield".into(),
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let map = validate(&bytes).unwrap();
    let mut doc = MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap());
    doc.waypoint(7, [20, 20]).unwrap();
    doc.waypoint(0, [19, 20]).unwrap();
    doc.commit("edit without renaming");
    let snapshot = doc.snapshot().bytes().unwrap();
    let io = EditorIo::new(egui::Context::default(), root.clone()).unwrap();
    let receive = || {
        io.results
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
    };
    assert!(matches!(receive(), Done::Scan(Ok(_))));
    assert!(matches!(receive(), Done::PlaytestScan(Ok(_))));
    for (index, directory) in [None, Some(resources.0.clone())].into_iter().enumerate() {
        let path = root.join(format!("named-{index}.yrm"));
        io.send(Job::Save {
            directory,
            source: None,
            snapshot: doc.snapshot(),
            path: path.clone(),
            expected: Expected::Exact(None),
        })
        .unwrap();
        let Done::Save { result, .. } = receive() else {
            panic!("save response")
        };
        let saved = result.unwrap();
        let bytes = fs::read(&path).unwrap();
        assert_eq!(saved.stamp, Stamp::bytes(&bytes));
        assert_eq!(bytes, ra2_map_document::digest::embed(&bytes).unwrap());
        assert_eq!(bytes.windows(8).filter(|w| *w == b"[Digest]").count(), 1);
        let map = validate(&bytes).unwrap();
        assert_eq!(map.basic.name.as_deref(), Some("Named battlefield"));
        assert!(map.waypoints.contains_key(&7));
        assert_eq!(map.preview.decoded.is_some(), index == 1);
        if let Some(preview) = &map.preview.decoded {
            let frame =
                vera20k_core::map::scenario_menu::preview_source_bounds_from_verified_source(
                    &map.ini,
                )
                .unwrap();
            assert_eq!(
                (frame.width * 2, frame.height),
                (preview.width, preview.height)
            );
            assert_eq!(
                frame.start_points.len(),
                2,
                "slot 7 must not become player 3"
            );
            let first = frame.start_points[0];
            assert_eq!((first.x, first.y), (255, 20));
            let col = 2 * (first.x - frame.origin_x) as u32;
            let row = (first.y - frame.origin_y) as u32;
            let pixel = ((row * preview.width + col) * 4) as usize;
            assert_eq!(&preview.rgba[pixel..pixel + 4], &[240, 0, 0, 255]);
            assert_eq!(
                ra2_map_document::preview::embed(
                    &snapshot,
                    preview.width,
                    preview.height,
                    &preview.rgba
                )
                .unwrap(),
                bytes
            );
        }
    }
    // Publishing must not add derived data to the editable/recovery state.
    assert_eq!(doc.snapshot().bytes().unwrap(), snapshot);
    drop(io);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn atomic_save_replaces_on_windows_backs_up_original_and_rejects_external_changes() {
    let root = root();
    let path = root.join("中文地图.map");
    let original = fixture();
    let stamp = replace_map(&path, &original, None).unwrap();
    let mut doc = document();
    doc.waypoint(1, [3, 2]).unwrap();
    doc.commit("start");
    let edited = doc.snapshot().bytes().unwrap();
    let new = replace_map(&path, &edited, Some(stamp)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), edited);
    assert_ne!(new, stamp);
    let backups: Vec<_> = fs::read_dir(&root)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "bak"))
        .collect();
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read(backups[0].path()).unwrap(), original);
    fs::write(&path, b"external edit").unwrap();
    assert!(replace_map(&path, &edited, Some(new)).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"external edit");
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn failed_validation_preserves_original_and_complete_temp() {
    let root = root();
    let path = root.join("original.map");
    let original = fixture();
    let stamp = replace_map(&path, &original, None).unwrap();
    let invalid = b"[Map]\nSize=0,0,512,512\n";
    let error = replace_map(&path, invalid, Some(stamp)).unwrap_err();
    assert_eq!(fs::read(&path).unwrap(), original);
    let temp = fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|path| path.extension().is_some_and(|e| e == "tmp"))
        .unwrap();
    assert_eq!(fs::read(&temp).unwrap(), invalid);
    assert!(error.to_string().contains(temp.to_string_lossy().as_ref()));
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn recovery_roundtrip_is_independent_and_truncation_is_rejected() {
    let root = root();
    let path = root.join("recovery.yrrec");
    let original = root.join("original.map");
    let bytes = fixture();
    fs::write(&original, &bytes).unwrap();
    let meta = RecoveryMeta {
        version: 1,
        name: "中文地图.map".into(),
        directory: root.clone(),
        target: Some(original.clone()),
        expected: Some(Stamp::bytes(&bytes)),
        resource_profile: Some("schema:resources".into()),
        reads_ares: Some(true),
    };
    write_recovery(&path, &meta, &bytes).unwrap();
    let (restored, again) = read_recovery(&path).unwrap();
    assert_eq!(restored.target, meta.target);
    assert_eq!(restored.resource_profile, meta.resource_profile);
    assert_eq!(restored.reads_ares, Some(true));
    let mut legacy = serde_json::to_value(&meta).unwrap();
    legacy.as_object_mut().unwrap().remove("reads_ares");
    assert!(
        serde_json::from_value::<RecoveryMeta>(legacy)
            .unwrap()
            .reads_ares
            .is_none()
    );
    assert_eq!(again, bytes);
    assert_eq!(fs::read(&original).unwrap(), bytes);
    let mut bad = fs::read(&path).unwrap();
    bad.truncate(14);
    fs::write(&path, bad).unwrap();
    assert!(read_recovery(&path).is_err());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn playtest_spawn_and_preview_use_the_map_resources_dialect() {
    use ra2_map_assets::map_resources::{AresMode, MapResources};
    use vera20k_core::rules::{ares_switch::read_ares_way, ini_parser::IniFile};

    let game = ra2_map_assets::test_support::Fixture::new();
    let root = root();
    let source = root.join("mission.map");
    let mut bytes = fixture();
    bytes.extend_from_slice(b"\n[Basic]\nPlayer=Missing\nPlayer=Americans\n[Houses]\n0=Americans\n[Americans]\nCountry=Americans\n");
    let options = crate::playtest::PlayOptions {
        mission: true,
        ..Default::default()
    };
    for (mode, outer_ares) in [(AresMode::On, false), (AresMode::Off, true)] {
        MapResources {
            ares: mode,
            ..Default::default()
        }
        .write(&source)
        .unwrap();
        let session = root.join(mode.setting().ini_value());
        fs::create_dir(&session).unwrap();
        let _other_map = read_ares_way(outer_ares);
        let prepared = SessionResources::read(&game.0, Some(&source), None)
            .unwrap()
            .prepare(&bytes, &session, &options)
            .unwrap();
        let ini = prepared.map.ini.section_or_empty("Basic");
        assert_eq!(
            ini.read_name("Player", 64),
            Some(if outer_ares { "Missing" } else { "Americans" })
        );
        let spawn = options.spawn_ini_with_ares(&prepared.map, prepared.ares);
        if mode == AresMode::On {
            let spawn = IniFile::from_str(&spawn.unwrap());
            assert_eq!(
                spawn.section_or_empty("Settings").read_name("Ares", 16),
                Some("On")
            );
        } else {
            assert!(spawn.unwrap_err().to_string().contains("Missing"));
        }
        assert!(
            fs::read_to_string(session.join("settings/VERA.INI"))
                .unwrap()
                .contains(&format!("Ares={}", mode.setting().ini_value()))
        );
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn session_config_uses_selected_ini_roots_and_keeps_original_art_available() {
    use ra2_map_assets::map_resources::{AresMode, MapResources, ResourcePath};
    let game = ra2_map_assets::test_support::Fixture::new();
    // Empty native archives keep the fixture independent of a retail installation.
    for name in [
        "ra2md.mix",
        "ra2.mix",
        "cachemd.mix",
        "cache.mix",
        "localmd.mix",
        "local.mix",
        "conqmd.mix",
        "conquer.mix",
        "cameomd.mix",
        "cameo.mix",
    ] {
        fs::write(game.0.join(name), [0u8; 10]).unwrap();
    }
    fs::write(game.0.join("artmd.ini"), b"[BASE]\nHeight=3\n").unwrap();
    let root = root();
    let extra = root.join("extra");
    fs::create_dir(&extra).unwrap();
    fs::write(extra.join("custom.ini"), b"[CUSTOM]\nHeight=7\n").unwrap();
    fs::write(
        extra.join("custom-theme.ini"),
        b"[Themes]\n0=CUSTOM_THEME\n",
    )
    .unwrap();
    fs::write(
        extra.join("custom-modes.ini"),
        b"[Battle]\n1=GUI:Custom,STT:Custom,custom-mode.ini,custom-filter,true\n",
    )
    .unwrap();
    let source = root.join("mission.map");
    MapResources {
        directories: vec![ResourcePath::map(&extra)],
        ini: [
            ("art".into(), "custom.ini".into()),
            ("theme".into(), "custom-theme.ini".into()),
            ("modes".into(), "custom-modes.ini".into()),
            ("temperate".into(), "temperatmd.ini".into()),
        ]
        .into(),
        ares: AresMode::Off,
        ..Default::default()
    }
    .write(&source)
    .unwrap();
    let session = root.join("session");
    fs::create_dir(&session).unwrap();
    let prepared = SessionResources::read(&game.0, Some(&source), None)
        .unwrap()
        .prepare(&fixture(), &session, &Default::default())
        .unwrap();
    let text = fs::read_to_string(session.join("config.toml")).unwrap();
    assert_eq!(text.lines().filter(|s| *s == "[ini]").count(), 1);
    let loaded =
        vera20k_core::util::config::GameConfig::load_from(&session, &session.join("vera20k.exe"))
            .unwrap();
    assert_eq!(loaded.ini.art.as_deref(), Some("custom.ini"));
    assert_eq!(loaded.ini.theme.as_deref(), Some("custom-theme.ini"));
    assert_eq!(loaded.ini.modes.as_deref(), Some("custom-modes.ini"));
    assert_eq!(loaded.ini.theater_suffix.as_deref(), Some("editorres"));
    let roots = loaded.ini.resolve(|_| true).unwrap();
    let manager = vera20k_core::assets::asset_manager::AssetManager::with_mod_and_ares(
        &prepared.directory,
        None,
        vera20k_core::assets::asset_manager::MediaArchiveMode::STOCK_DIGITAL,
        prepared.ares,
        &Default::default(),
    )
    .unwrap()
    .with_selected_ini_roots(roots);
    let modes = vera20k_core::skirmish_modes::skirmish_modes_from_assets(&manager).unwrap();
    assert_eq!(modes.len(), 1);
    assert_eq!(modes[0].map_filter, "custom-filter");
    let art = ra2_map_assets::assets::read_ini(&manager, manager.ini_roots().art()).unwrap();
    let theme = ra2_map_assets::assets::read_ini(&manager, manager.ini_roots().theme()).unwrap();
    assert_eq!(
        theme.section_or_empty("Themes").read_string("0", "", 128),
        "CUSTOM_THEME"
    );
    assert_eq!(
        ra2_map_assets::assets::read_ini(&manager, "artmd.ini")
            .unwrap()
            .section_or_empty("BASE")
            .read_int("Height", 0),
        3
    );
    assert_eq!(art.section_or_empty("CUSTOM").read_int("Height", 0), 7);
    assert_eq!(
        fs::read(prepared.directory.join("artmd.ini")).unwrap(),
        b"[BASE]\nHeight=3\n"
    );
    assert_eq!(
        fs::read(prepared.directory.join("custom.ini")).unwrap(),
        b"[CUSTOM]\nHeight=7\n"
    );
    drop(manager);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn wasm_cli_round_trip_carries_the_resource_sidecar() {
    let dir = root();
    let input = dir.join("input.map");
    let output = dir.join("embedded.map");
    let cleaned = dir.join("cleaned.map");
    let module = dir.join("rules.wasm");
    let extracted = dir.join("extracted.wasm");
    let wasm = b"\0asm\x01\0\0\0";
    fs::write(
        &input,
        ra2_map_document::new_map::NewMapOptions::default()
            .bytes()
            .unwrap(),
    )
    .unwrap();
    fs::write(&module, wasm).unwrap();
    let resources = ra2_map_assets::map_resources::MapResources {
        ares: ra2_map_assets::map_resources::AresMode::Off,
        ..Default::default()
    };
    resources.write(&input).unwrap();
    let run = |command: &str, paths: &[&std::path::Path]| {
        use clap::Parser;
        crate::cli::Headless::try_parse_from(
            [
                std::ffi::OsStr::new("editor"),
                std::ffi::OsStr::new(command),
            ]
            .into_iter()
            .chain(paths.iter().map(|p| p.as_os_str())),
        )?
        .run()
    };
    assert_eq!(run("wasm-embed", &[&input, &module, &output]).unwrap(), 0);
    assert_eq!(run("wasm-check", &[&output]).unwrap(), 0);
    assert_eq!(run("wasm-extract", &[&output, &extracted]).unwrap(), 0);
    assert!(run("wasm-extract", &[&output, &extracted]).is_err());
    assert_eq!(fs::read(&extracted).unwrap(), wasm);
    assert_eq!(run("wasm-remove", &[&output, &cleaned]).unwrap(), 0);
    assert!(
        crate::wasm_mission::extract(&fs::read(&cleaned).unwrap())
            .unwrap()
            .is_none()
    );
    for map in [&input, &output, &cleaned] {
        assert_eq!(
            ra2_map_assets::map_resources::MapResources::read(map).unwrap(),
            Some(resources.clone())
        );
        fs::remove_file(ra2_map_assets::map_resources::MapResources::sidecar(map)).unwrap();
        fs::remove_file(map).unwrap();
    }
    fs::remove_file(module).unwrap();
    fs::remove_file(extracted).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn session_and_spawn_preserve_all_extension_overrides_for_skirmish_and_campaign() {
    use ra2_map_assets::map_resources::{ExtensionMode, MapResources};
    use vera20k_core::rules::ini_parser::IniFile;
    let game = ra2_map_assets::test_support::Fixture::new();
    let root = root();
    let source = root.join("extensions.map");
    let config = MapResources {
        npatch: ExtensionMode::Off,
        kratos: ExtensionMode::On,
        phobos: ExtensionMode::On,
        ..Default::default()
    };
    config.write(&source).unwrap();
    let mut bytes = ra2_map_document::new_map::NewMapOptions::default()
        .bytes()
        .unwrap();
    for (section, values) in [
        ("Basic", vec![("Player", "Americans")]),
        ("Houses", vec![("0", "Americans")]),
        ("Americans", vec![("Country", "Americans")]),
    ] {
        bytes = vera20k_core::util::ini_writer::set_ini_values(&bytes, section, &values);
    }
    for mission in [false, true] {
        let folder = root.join(if mission { "campaign" } else { "skirmish" });
        fs::create_dir(&folder).unwrap();
        let options = crate::playtest::PlayOptions {
            mission,
            ai: 0,
            ..Default::default()
        };
        let prepared = SessionResources::read(&game.0, Some(&source), None)
            .unwrap()
            .prepare(&bytes, &folder, &options)
            .unwrap();
        let spawn = IniFile::from_str(&prepared.spawn_ini(&options).unwrap());
        let profile =
            IniFile::from_bytes(&fs::read(folder.join("settings/VERA.INI")).unwrap()).unwrap();
        for (key, mode) in config.extension_modes() {
            let expected = mode.extension_setting().ini_value();
            assert_eq!(
                spawn.section_or_empty("Settings").read_name(key, 16),
                Some(expected)
            );
            assert_eq!(
                profile.section_or_empty("VERA").read_name(key, 16),
                Some(expected)
            );
        }
    }
    assert_eq!(MapResources::read(&source).unwrap().unwrap(), config);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn prepared_playtest_keeps_the_validated_bot_after_the_source_is_removed() {
    let game = ra2_map_assets::test_support::Fixture::new();
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("机器人.wasm");
    let bytes = b"\0asm\x01\0\0\0";
    fs::write(&source, bytes).unwrap();
    let folder = temp.path().join("session");
    fs::create_dir(&folder).unwrap();
    let options = crate::playtest::PlayOptions {
        observer: true,
        ai: 2,
        ai_bot: source.display().to_string(),
        ..Default::default()
    };
    let map = ra2_map_document::new_map::NewMapOptions {
        players: 2,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let prepared = SessionResources::read(&game.0, None, None)
        .unwrap()
        .prepare(&map, &folder, &options)
        .unwrap();
    fs::remove_file(&source).unwrap();
    let spawn = prepared.spawn_ini(&options).unwrap();
    let ini = vera20k_core::rules::ini_parser::IniFile::from_str(&spawn);
    let staged = fs::read(folder.join("settings/Bots/editor-bot.wasm")).unwrap();
    assert_eq!(staged, bytes);
    let digest = vera20k_core::util::sha256::sha256_hex(&staged);
    for slot in ["Multi2", "Multi3"] {
        assert_eq!(
            ini.section_or_empty("HouseBotDigests").read_name(slot, 65),
            Some(digest.as_str())
        );
    }
}
