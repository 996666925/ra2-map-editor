use super::*;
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
    let p = std::env::temp_dir().join(format!("yr-campaign-refuse-{}", std::process::id()));
    let report = Report {
        passed: false,
        entry: "A.MAP".into(),
        shell_campaign: "all1".into(),
        dependencies: vec![],
        warnings: vec![],
        files: vec![],
    };
    assert!(
        export(
            Prepared {
                payload: BTreeMap::new(),
                report
            },
            &p
        )
        .is_err()
    );
    assert!(!p.exists());
    let report = Report {
        passed: true,
        entry: "A.MAP".into(),
        shell_campaign: "all1".into(),
        dependencies: vec![],
        warnings: vec![],
        files: vec![],
    };
    assert!(
        export(
            Prepared {
                payload: BTreeMap::new(),
                report
            },
            &std::env::temp_dir()
        )
        .is_err()
    );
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
