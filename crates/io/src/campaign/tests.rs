use super::*;

#[test]
fn campaign_warnings_follow_the_ui_language_but_export_stable_text() {
    let warning = Warning::OneTimeOnly {
        file: "测试{file}.map".into(),
    };
    let original = warning.message();
    assert_eq!(
        original,
        "测试{file}.map OneTimeOnly 会返回主界面，不进入下一关"
    );
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    assert_eq!(serde_json::to_value(&warning).unwrap(), original);
    assert_eq!(
        warning.message(),
        "测试{file}.map: OneTimeOnly returns to the main menu instead of continuing to the next mission"
    );
}

#[test]
fn checked_project_save_refuses_changed_or_newly_created_target_without_residue() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("campaign.json");
    let project = Project {
        version: 1,
        id: "TEST".into(),
        entry: "A.MAP".into(),
        missions: vec![ra2_map_document::campaign::Mission {
            file: "A.MAP".into(),
            source: "A.map".into(),
            side: "GDI".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    save_project_checked(&path, &project, None).unwrap();
    let stamp = crate::editor_io::Stamp::file(&path).unwrap();
    std::fs::write(&path, b"changed externally").unwrap();
    assert!(save_project_checked(&path, &project, stamp).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"changed externally");
    assert!(save_project_checked(&path, &project, None).is_err());
    assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn csf_overrides_preserve_base_records_and_unicode_and_reject_truncation() {
    let mut base = Vec::new();
    for word in [0x43534620u32, 3, 1, 1, 0, 9, 0x4c424c20, 1, 4] {
        base.extend(word.to_le_bytes());
    }
    base.extend(b"BASE");
    for word in [0x53545257u32, 1] {
        base.extend(word.to_le_bytes());
    }
    base.extend((!65u16).to_le_bytes());
    base.extend(3u32.to_le_bytes());
    base.extend(b"xyz");
    let strings = BTreeMap::from([
        ("BASE".into(), "改写😀".into()),
        ("NEW".into(), "新增\n第二行".into()),
    ]);
    let out = merge_csf(&base, &strings).unwrap();
    assert_eq!(&out[24..base.len()], &base[24..]);
    let table = CsfFile::from_bytes(&out).unwrap();
    assert_eq!(table.language, 9);
    assert_eq!(table.get("base"), Some("改写😀"));
    assert_eq!(table.get("NEW"), Some("新增\n第二行"));
    assert!(merge_csf(&base[..base.len() - 1], &strings).is_err());
}
#[test]
fn ini_metadata_preserves_unrelated_bytes_and_refuses_duplicate_target() {
    let original = b";old\r\n[OTHER]\r\nName=\xD6\xD0\r\n[A.MAP]\r\nUIName=OLD ; note\r\n";
    let out = patch_ini(original, &[("A.MAP".into(), "UIName".into(), "NEW".into())]).unwrap();
    assert!(out.starts_with(b";old\r\n[OTHER]\r\nName=\xD6\xD0\r\n"));
    assert!(out.ends_with(b"UIName=NEW ; note\r\n"));
    assert!(patch_ini(b"[A]\nx=1\nx=2\n", &[("A".into(), "x".into(), "3".into())]).is_err());
}
#[test]
fn export_refuses_missing_dependencies_or_existing_destination() {
    let root = tempfile::tempdir().unwrap();
    let p = root.path().join("package");
    let mut report = Report {
        passed: false,
        entry: "A.MAP".into(),
        shell_campaign: "all1".into(),
        dependencies: vec![],
        warnings: vec![],
        files: vec![],
    };
    let package = |report, payload| Prepared { report, payload };
    assert!(export(package(report.clone(), BTreeMap::new()), &p).is_err());
    assert!(!p.exists());
    report.passed = true;
    let mut payload = BTreeMap::from([("A.MAP".to_owned(), b"map".to_vec())]);
    payload.insert("Z/invalid.map".into(), vec![]);
    assert!(export(package(report.clone(), payload.clone()), &p).is_err());
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);

    payload.remove("Z/invalid.map");
    export(package(report.clone(), payload), &p).unwrap();
    assert!(export(package(report, BTreeMap::new()), &p).is_err());
    assert_eq!(fs::read(p.join("A.MAP")).unwrap(), b"map");
    assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
}

#[test]
fn opus_campaign_audio_overrides_precede_legacy_sound_and_theme_files() {
    let sound = first_audio_file("click", true, |candidate| {
        candidate.eq_ignore_ascii_case("click.opus") || candidate.eq_ignore_ascii_case("click.wav")
    });
    assert_eq!(sound.as_deref(), Some("click.opus"));

    let theme = first_audio_file("Drok.wav", false, |candidate| {
        candidate.eq_ignore_ascii_case("Drok.opus") || candidate.eq_ignore_ascii_case("Drok.wav")
    });
    assert_eq!(theme.as_deref(), Some("Drok.opus"));

    let legacy = first_audio_file("click", true, |candidate| {
        candidate.eq_ignore_ascii_case("click.wav")
    });
    assert_eq!(legacy.as_deref(), Some("click.wav"));

    let opus = vera20k_core::test_fixture::bytes("tests/fixtures/audio/sine440.opus");
    assert!(valid_audio_dependency("click.opus", opus));
    assert!(!valid_audio_dependency(
        "click.opus",
        b"not an Ogg Opus stream"
    ));
    assert_eq!(
        first_valid_audio_file("click", true, |candidate| {
            candidate.eq_ignore_ascii_case("click.wav")
        })
        .as_deref(),
        Some("click.wav"),
        "when an Opus override is invalid, resolution can continue to WAV"
    );

    assert!(audio_dependency_resolved(true, false, true, false));
    assert!(!audio_dependency_resolved(true, true, true, false));
    assert!(audio_dependency_resolved(true, true, false, true));
}

#[test]
fn campaign_audit_accepts_indexed_sound_without_a_loose_audio_file() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let mut install = fixture.install();
    let mut bytes = ra2_map_document::test_support::fixture();
    bytes.extend_from_slice(b"\n[ScriptTypes]\n0=AudioTest\n[AudioTest]\nName=AudioTest\n0=25,0\n");
    let map = crate::editor_io::validate(&bytes).unwrap();
    let mut idx: Vec<u8> = [0u32, 1, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let mut name = [0u8; 16];
    name[..5].copy_from_slice(b"click");
    idx.extend(name);
    for word in [0u32, 2, 22050, 4] {
        idx.extend(word.to_le_bytes());
    }
    let mut csf: Vec<u8> = [0x43534620u32, 3, 1, 1, 0, 9, 0x4c424c20, 1, 4]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    csf.extend(b"BASE");
    for word in [0x53545220u32, 1] {
        csf.extend(word.to_le_bytes());
    }
    csf.extend((!65u16).to_le_bytes());
    let mut payload = BTreeMap::from([
        ("test.map".into(), bytes),
        ("artmd.ini".into(), Vec::new()),
        ("ra2md.csf".into(), csf),
        (
            "soundmd.ini".into(),
            b"[SoundList]\n0=Click\n[Click]\nSounds=click\n".to_vec(),
        ),
        ("audio.idx".into(), idx),
        ("audio.bag".into(), vec![0, 0]),
    ]);
    let project = Project {
        entry: "test.map".into(),
        missions: vec![ra2_map_document::campaign::Mission {
            file: "test.map".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = audit_resources(&project, std::slice::from_ref(&map), &payload, &install).unwrap();
    let sound = report
        .dependencies
        .iter()
        .find(|dep| dep.kind == "File" && dep.name == "click")
        .unwrap();
    assert!(
        sound.resolved,
        "an indexed BAG sample needs no loose file: {sound:?}"
    );
    assert_eq!(sound.source, "package audio.idx/audio.bag");
    // Audit the same active root as the editor and playtest, rather than a
    // different stock catalog that happens to remain independently readable.
    let custom = payload.remove("soundmd.ini").unwrap();
    payload.insert("custom-sound.ini".into(), custom);
    let roots = vera20k_core::util::ini_roots::IniRootConfig {
        sound: Some("custom-sound.ini".into()),
        ..Default::default()
    }
    .resolve(|_| true)
    .unwrap();
    install.manager = install.manager.with_selected_ini_roots(roots);
    let report = audit_resources(&project, std::slice::from_ref(&map), &payload, &install).unwrap();
    assert!(
        report
            .dependencies
            .iter()
            .find(|dep| dep.kind == "File" && dep.name == "click")
            .unwrap()
            .resolved
    );

    // A broken index must still fail; neither a loose file nor a claimed
    // catalog entry makes an out-of-bounds BAG slice playable.
    payload.insert("audio.bag".into(), Vec::new());
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(
        !report
            .dependencies
            .iter()
            .find(|dep| dep.kind == "File" && dep.name == "click")
            .unwrap()
            .resolved
    );
}

#[test]
fn exported_manifest_describes_git_engine_and_hashes_payload() {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("campaign");
    let bytes = b"[Basic]\nName=Manifest test\n".to_vec();
    let report = Report {
        passed: true,
        entry: "test.map".into(),
        shell_campaign: "all1".into(),
        dependencies: vec![],
        warnings: vec![],
        files: vec!["test.map".into()],
    };
    export(
        Prepared {
            payload: BTreeMap::from([("test.map".into(), bytes.clone())]),
            report,
        },
        &output,
    )
    .unwrap();
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(output.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["engine"], "VERA20k (pinned Git dependency)");
    assert_eq!(
        manifest["files_sha256"]["test.map"],
        vera20k_core::util::sha256::sha256_hex(&bytes)
    );
    assert_eq!(fs::read(output.join("test.map")).unwrap(), bytes);
}

fn movie_audit_input(
    extra_ini: &str,
) -> (
    Project,
    vera20k_core::map::map_file::MapFile,
    BTreeMap<String, Vec<u8>>,
) {
    let mut bytes = ra2_map_document::test_support::fixture();
    bytes.extend_from_slice(b"\n");
    bytes.extend_from_slice(extra_ini.as_bytes());
    let map = crate::editor_io::validate(&bytes).unwrap();
    let project = Project {
        entry: "test.map".into(),
        missions: vec![ra2_map_document::campaign::Mission {
            file: "test.map".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let empty_csf: Vec<u8> = [0x43534620u32, 3, 0, 0, 0, 9]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let csf = merge_csf(
        &empty_csf,
        &BTreeMap::from([("BASE".into(), "Base".into())]),
    )
    .unwrap();
    let payload = BTreeMap::from([
        ("test.map".into(), bytes),
        ("ra2md.csf".into(), csf),
        ("artmd.ini".into(), b"[Movies]\n0=TeSt\n".to_vec()),
    ]);
    (project, map, payload)
}

fn movie_file_dependencies(report: &Report) -> Vec<(&str, &str, bool)> {
    report
        .dependencies
        .iter()
        .filter(|dep| dep.kind == "File")
        .map(|dep| (dep.name.as_str(), dep.source.as_str(), dep.resolved))
        .collect()
}

#[test]
fn movie_presence_candidates_keep_bik_fallback_and_engine_replacement_spelling() {
    assert_eq!(
        movie_dependency_files("TeSt.BIK", |name| name.eq_ignore_ascii_case("test.bik")),
        ["TeSt.BIK"]
    );
    assert_eq!(movie_dependency_files("TeSt.BIK", |_| false), ["TeSt.BIK"]);
    #[cfg(not(target_arch = "wasm32"))]
    {
        assert_eq!(
            movie_dependency_files("TeSt.BIK", |_| true),
            ["TeSt.webm", "TeSt.BIK"]
        );
        assert_eq!(
            movie_dependency_files("TeSt.BIK", |name| name.eq_ignore_ascii_case("test.webm")),
            ["TeSt.webm"]
        );
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_audit_matches_engine_catalog_presence_not_decode_validation() {
    let webm = vera20k_core::test_fixture::bytes("tests/fixtures/webm/solid_sine.webm");
    for (replacement, has_bik) in [
        (None, false),
        (None, true),
        (Some(webm), false),
        (Some(webm), true),
        (Some(b"not a WebM".as_slice()), false),
        (Some(b"not a WebM".as_slice()), true),
    ] {
        let fixture = ra2_map_assets::test_support::Fixture::new();
        if let Some(bytes) = replacement {
            fs::write(fixture.0.join("TEST.WeBm"), bytes).unwrap();
        }
        if has_bik {
            // BIK bytes are deliberately not decoded by a presence audit either.
            fs::write(fixture.0.join("TEST.BiK"), b"BIK presence only").unwrap();
        }
        let install = fixture.install();
        let (project, map, payload) = movie_audit_input("[Basic]\nIntro=tEsT\n");
        let report = audit_resources(&project, &[map], &payload, &install).unwrap();
        assert_eq!(
            report.passed,
            vera20k_core::assets::movie_media::movie_installed(&install.manager, "test.BIK")
        );
        let files = movie_file_dependencies(&report);
        let expected = match (replacement.is_some(), has_bik) {
            (true, true) => vec![
                ("TeSt.webm", "base installation (catalog presence)", true),
                ("TeSt.bik", "base installation (catalog presence)", true),
            ],
            (true, false) => vec![("TeSt.webm", "base installation (catalog presence)", true)],
            (false, true) => vec![("TeSt.bik", "base installation (catalog presence)", true)],
            (false, false) => vec![("TeSt.bik", "missing", false)],
        };
        assert_eq!(files, expected);
        assert!(
            report
                .warnings
                .iter()
                .any(|warning| matches!(warning, Warning::MoviePresence))
        );
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_audit_package_webm_overrides_base_case_insensitively_and_keeps_bik() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    fs::write(fixture.0.join("TEST.WEBM"), b"base WebM").unwrap();
    fs::write(fixture.0.join("TEST.BIK"), b"base BIK").unwrap();
    let install = fixture.install();
    let (project, map, mut payload) = movie_audit_input("[Basic]\nIntro=tEsT\nWin=TEST\n");
    payload.insert("test.webm".into(), b"declared WebM (not decoded)".to_vec());
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(report.passed, "{report:?}");
    for dep in report
        .dependencies
        .iter()
        .filter(|dep| dep.name.ends_with(".webm"))
    {
        assert_eq!(dep.source, "package:TeSt.webm");
        assert!(dep.resolved);
    }
    assert!(movie_file_dependencies(&report).contains(&(
        "TeSt.bik",
        "base installation (catalog presence)",
        true
    )));
    assert!(report.files.iter().any(|name| name == "test.webm"));
    assert_eq!(
        report
            .warnings
            .iter()
            .filter(|warning| matches!(warning, Warning::MoviePresence))
            .count(),
        1
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_audit_catalog_check_does_not_read_video_payloads() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let path = fixture.0.join("TEST.WEBM");
    fs::write(&path, b"catalog entry only").unwrap();
    let install = fixture.install();
    fs::remove_file(path).unwrap();
    assert!(install.manager.contains("test.webm"));
    // This cannot be read or decoded, but the installed catalog still contains
    // it, exactly like movie_installed. No source lookup should load the video.
    assert!(install.manager.get_ref("test.webm").is_none());
    let (project, map, payload) = movie_audit_input("[Basic]\nIntro=TEST\n");
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(report.passed, "{report:?}");
    assert_eq!(
        movie_file_dependencies(&report),
        [("TeSt.webm", "base installation (catalog presence)", true)]
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_script_ordinal_resolves_webm_and_unknown_movie_still_fails() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let install = fixture.install();
    let (project, map, mut payload) =
        movie_audit_input("[ScriptTypes]\n0=MovieTest\n[MovieTest]\nName=MovieTest\n0=26,0\n");
    payload.insert("test.webm".into(), b"presence only".to_vec());
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(report.passed, "{report:?}");
    assert_eq!(
        movie_file_dependencies(&report),
        [("TeSt.webm", "package:TeSt.webm", true)]
    );

    let (project, map, mut payload) = movie_audit_input("[Basic]\nIntro=Unknown\n");
    payload.insert("unknown.webm".into(), b"not registered in Movies".to_vec());
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(!report.passed);
    assert!(
        report
            .dependencies
            .iter()
            .any(|dep| dep.kind == "Movie" && dep.name == "Unknown" && !dep.resolved)
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_export_and_clean_install_carry_webm_and_available_bik_fallback() {
    let webm = vera20k_core::test_fixture::bytes("tests/fixtures/webm/solid_sine.webm");
    for declared in [false, true] {
        for bik in [false, true] {
            let fixture = ra2_map_assets::test_support::Fixture::new();
            // The package variant is deliberately broken: static publication
            // must not claim it can play or drop an available BIK fallback.
            let replacement = if declared {
                b"broken replacement".as_slice()
            } else {
                webm
            };
            fs::write(fixture.0.join("TEST.WeBm"), webm).unwrap();
            if bik {
                fs::write(fixture.0.join("TEST.BiK"), b"fallback bytes").unwrap();
            }
            let install = fixture.install();
            let (project, map, mut payload) = movie_audit_input("[Basic]\nIntro=TEST\n");
            if declared {
                payload.insert("test.webm".into(), replacement.to_vec());
            }
            let report = audit_resources(&project, &[map], &payload, &install).unwrap();
            assert!(report.passed, "{report:?}");
            let root = tempfile::tempdir().unwrap();
            let package = root.path().join("package");
            export(Prepared { payload, report }, &package).unwrap();
            let manifest: serde_json::Value =
                serde_json::from_slice(&fs::read(package.join("manifest.json")).unwrap()).unwrap();
            if declared {
                assert_eq!(fs::read(package.join("test.webm")).unwrap(), replacement);
                assert_eq!(
                    manifest["files_sha256"]["test.webm"],
                    vera20k_core::util::sha256::sha256_hex(replacement)
                );
            } else {
                assert!(
                    !package.join("test.webm").exists(),
                    "base assets are dependencies, not automatically bundled"
                );
            }
            let clean = root.path().join("clean");
            install_clean(&package, &fixture.0, &clean).unwrap();
            assert_eq!(fs::read(clean.join("test.webm")).unwrap(), replacement);
            assert_eq!(clean.join("test.bik").exists(), bik);
            if bik {
                assert_eq!(fs::read(clean.join("test.bik")).unwrap(), b"fallback bytes");
            }
        }
    }
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_audit_uses_mounted_mix_presence_for_webm() {
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let webm = vera20k_core::test_fixture::bytes("tests/fixtures/webm/solid_sine.webm");
    let mut mix = 0u32.to_le_bytes().to_vec(); // Unencrypted new-format MIX.
    mix.extend(1u16.to_le_bytes());
    mix.extend((webm.len() as u32).to_le_bytes());
    mix.extend(vera20k_core::assets::mix_hash::mix_hash("TEST.WEBM").to_le_bytes());
    mix.extend(0u32.to_le_bytes());
    mix.extend((webm.len() as u32).to_le_bytes());
    mix.extend(webm);
    fs::write(fixture.0.join("expandmd99.mix"), mix).unwrap();
    let mut install = fixture.install();
    install.manager.load_all_disk_mixes().unwrap();
    assert!(vera20k_core::assets::movie_media::movie_installed(
        &install.manager,
        "TEST.BIK"
    ));
    let (project, map, payload) = movie_audit_input("[Basic]\nIntro=TEST\n");
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(report.passed, "{report:?}");
    assert_eq!(
        movie_file_dependencies(&report),
        [("TeSt.webm", "base installation (catalog presence)", true)]
    );
}

#[test]
#[cfg(not(target_arch = "wasm32"))]
fn movie_clean_install_keeps_engine_bik_fallback_for_undecodable_webm_first_frame() {
    use std::sync::Arc;
    use vera20k_core::assets::{
        asset_manager::AssetManager,
        movie_media::{MovieMedia, open_movie},
        webm_file::WebmMovie,
    };

    // This container parses, but its first AV1 picture is deliberately damaged.
    // Exercise the production decoder only in this focused regression, never
    // in the static campaign dependency audit itself.
    let webm = vera20k_core::test_fixture::bytes("tests/fixtures/webm/solid_sine.webm");
    let movie = WebmMovie::parse(Arc::from(webm)).unwrap();
    let packet = movie.video_packet(0).unwrap();
    let start = webm
        .windows(packet.len())
        .position(|bytes| bytes == packet)
        .unwrap();
    let mut damaged = webm.to_vec();
    damaged[start..start + packet.len()].fill(0xff);
    assert!(WebmMovie::parse(Arc::from(damaged.clone())).is_ok());
    let corpus = vera20k_core::test_fixture::json("tools/bink_audio_oracle.json");
    let bik =
        vera20k_core::test_fixture::unhex(corpus["synthetic"][0]["bik_hex"].as_str().unwrap());

    let fixture = ra2_map_assets::test_support::Fixture::new();
    fs::write(fixture.0.join("TEST.BIK"), &bik).unwrap();
    let install = fixture.install();
    let (project, map, mut payload) = movie_audit_input("[Basic]\nIntro=TEST\n");
    payload.insert("test.webm".into(), damaged.clone());
    let report = audit_resources(&project, &[map], &payload, &install).unwrap();
    assert!(report.passed, "{report:?}");
    let root = tempfile::tempdir().unwrap();
    let package = root.path().join("package");
    export(Prepared { payload, report }, &package).unwrap();
    let clean = root.path().join("clean");
    install_clean(&package, &fixture.0, &clean).unwrap();
    assert_eq!(fs::read(clean.join("test.webm")).unwrap(), damaged);
    assert_eq!(fs::read(clean.join("test.bik")).unwrap(), bik);
    let assets = AssetManager::from_ini_probe_root(&clean).unwrap();
    let (media, _) = open_movie(&assets, "TEST.BIK").unwrap().unwrap();
    assert!(
        matches!(media, MovieMedia::Bink(_)),
        "the real loader falls back to the preserved BIK"
    );
}
