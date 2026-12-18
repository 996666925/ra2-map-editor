use super::*;
use crate::cli::Headless;
use clap::Parser;
use std::ffi::OsString;
const EMPTY: &[u8] = b"\0asm\x01\0\0\0";

#[test]
fn embedding_checks_module_and_preserves_other_fields() {
    let base = b"[Basic]\nVeraMinVersion=0.4.1\nName=Test\n[Other]\nKey=Keep\n";
    assert!(embed(base, b"not wasm").is_err());
    let embedded = embed(base, EMPTY).unwrap();
    assert_eq!(extract(&embedded).unwrap().as_deref(), Some(EMPTY));
    assert_eq!(embed(&embedded, EMPTY).unwrap(), embedded);
    let removed = remove(&embedded).unwrap();
    assert!(extract(&removed).unwrap().is_none());
    assert!(
        removed
            .windows(b"VeraMinVersion=0.4.1".len())
            .any(|v| v == b"VeraMinVersion=0.4.1")
    );
    assert!(removed.windows(b"Key=Keep".len()).any(|v| v == b"Key=Keep"));
}

#[test]
fn reimport_raises_a_low_minimum_but_preserves_a_higher_one() {
    let original = embed(b"[Basic]\nName=Test\n", EMPTY).unwrap();
    let lowered = ini_writer::set_ini_values(&original, "Basic", &[(MIN_VERSION, "0.4.1")]);
    let changed = embed(&lowered, EMPTY).unwrap();
    let minimum = |bytes: &[u8]| {
        IniFile::from_bytes(bytes)
            .unwrap()
            .section_or_empty("Basic")
            .read_string(MIN_VERSION, "", 32)
    };
    assert_eq!(minimum(&changed), version::GAME_VERSION);
    assert_eq!(minimum(&remove(&changed).unwrap()), "0.4.1");
    let future = embed(b"[Basic]\nVeraMinVersion=999.0\n", EMPTY).unwrap();
    assert_eq!(minimum(&remove(&future).unwrap()), "999.0");
}

#[test]
fn map_embedding_and_removal_are_undoable() {
    let mut doc = ra2_map_document::test_support::document();
    let original = doc.snapshot().bytes().unwrap();
    assert!(apply(&mut doc, Some(EMPTY)).unwrap());
    let embedded = doc.snapshot().bytes().unwrap();
    assert!(!apply(&mut doc, Some(EMPTY)).unwrap());
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), original);
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), embedded);
    assert!(apply(&mut doc, None).unwrap());
    assert!(extract(&doc.snapshot().bytes().unwrap()).unwrap().is_none());
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), embedded);
}

#[test]
fn cli_map_write_preserves_concurrent_changes_and_resource_sidecars() {
    let root = tempfile::tempdir().unwrap();
    let input = root.path().join("input.map");
    let bytes = ra2_map_document::new_map::NewMapOptions::default()
        .bytes()
        .unwrap();
    fs::write(&input, &bytes).unwrap();
    let input_resources = MapResources {
        ares: ra2_map_assets::map_resources::AresMode::Off,
        ..Default::default()
    };
    input_resources.write(&input).unwrap();
    let changed = ini_writer::set_ini_values(&bytes, "Basic", &[("Name", "External save")]);
    let resources = MapResources {
        ares: ra2_map_assets::map_resources::AresMode::On,
        ..Default::default()
    };
    // Cover both an existing destination and a file created after the command
    // began, as well as an in-place update of the input map.
    for (name, existing) in [
        ("existing.map", true),
        ("new.map", false),
        ("input.map", true),
    ] {
        let output = root.path().join(name);
        if existing {
            fs::write(&output, &bytes).unwrap();
        }
        let expected = Stamp::file(&output).unwrap();
        fs::write(&output, &changed).unwrap();
        resources.write(&output).unwrap();
        assert!(write_map(&input, &output, &bytes, expected).is_err());
        assert_eq!(fs::read(&output).unwrap(), changed);
        assert_eq!(
            MapResources::read(&output).unwrap(),
            Some(resources.clone())
        );
    }
}

// A minimal binary with one () -> i32 host import; no WAT compiler dependency.
fn importing(kind: ModuleKind) -> Vec<u8> {
    let (namespace, name) = match kind {
        ModuleKind::Rules => ("vera:sim@1.0", "frame"),
        ModuleKind::Ui => ("vera:client@1.0", "client_frame"),
    };
    let mut wasm = EMPTY.to_vec();
    wasm.extend_from_slice(&[1, 5, 1, 0x60, 0, 1, 0x7f]); // type: () -> i32
    let mut imports = vec![1, namespace.len() as u8];
    imports.extend_from_slice(namespace.as_bytes());
    imports.push(name.len() as u8);
    imports.extend_from_slice(name.as_bytes());
    imports.extend_from_slice(&[0, 0]); // function import, type 0
    wasm.extend_from_slice(&[2, imports.len() as u8]);
    wasm.extend(imports);
    wasm
}

fn ini_value(bytes: &[u8], section: &str, key: &str) -> String {
    IniFile::from_bytes(bytes)
        .unwrap()
        .section_or_empty(section)
        .read_string(key, "", 64)
}

#[test]
fn kinds_use_distinct_real_engine_abis_and_map_limits() {
    assert_eq!(ModuleKind::default(), ModuleKind::Rules);
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let module = importing(kind);
        verify_kind(kind, &module).unwrap();
        assert!(verify_kind(kind.other(), &module).is_err());
        let mut excessive_memory = EMPTY.to_vec();
        // Memory minimum 257 pages exceeds Limits::MAP (256 pages).
        excessive_memory.extend_from_slice(&[5, 4, 1, 0, 0x81, 2]);
        assert!(verify_kind(kind, &excessive_memory).is_err());
    }
}

#[test]
fn both_module_orders_preserve_packs_and_restore_shared_version_metadata() {
    for first in [ModuleKind::Rules, ModuleKind::Ui] {
        for removed_first in [ModuleKind::Rules, ModuleKind::Ui] {
            for minimum in ["", "0.4.1", version::GAME_VERSION, "999.0"] {
                let base = ini_writer::set_ini_values(
                    b"[Basic]\nName=Keep\n[Other]\nKey=Keep\n",
                    "Basic",
                    &[(MIN_VERSION, minimum)],
                );
                let bytes = embed_kind(first, &base, &importing(first)).unwrap();
                let both = embed_kind(first.other(), &bytes, &importing(first.other())).unwrap();
                for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                    assert_eq!(extract_kind(kind, &both).unwrap(), Some(importing(kind)));
                    assert_eq!(embed_kind(kind, &both, &importing(kind)).unwrap(), both);
                }
                verify_map(&IniFile::from_bytes(&both).unwrap()).unwrap();
                let remaining = remove_kind(removed_first, &both).unwrap();
                assert!(extract_kind(removed_first, &remaining).unwrap().is_none());
                assert_eq!(
                    extract_kind(removed_first.other(), &remaining).unwrap(),
                    Some(importing(removed_first.other()))
                );
                assert_eq!(ini_value(&remaining, pack::SECTION, "Api"), "1.0");
                assert_eq!(
                    ini_value(&remaining, "Basic", MIN_VERSION),
                    ini_value(&both, "Basic", MIN_VERSION)
                );
                let removed = remove_kind(removed_first.other(), &remaining).unwrap();
                assert_eq!(ini_value(&removed, "Basic", MIN_VERSION), minimum);
                for key in [
                    "Api",
                    pack::RULES_SIZE,
                    pack::UI_SIZE,
                    VERSION_ADDED,
                    VERSION_LEGACY,
                    VERSION_PREVIOUS,
                ] {
                    assert_eq!(ini_value(&removed, pack::SECTION, key), "", "{key}");
                }
                assert_eq!(ini_value(&removed, "Basic", "Name"), "Keep");
                assert_eq!(ini_value(&removed, "Other", "Key"), "Keep");
            }
        }
    }
}

#[test]
fn legacy_version_record_survives_removing_either_module_first() {
    for first in [ModuleKind::Rules, ModuleKind::Ui] {
        let rules = embed(
            b"[Basic]\nVeraMinVersion=0.4.1\n",
            &importing(ModuleKind::Rules),
        )
        .unwrap();
        let old = ini_writer::remove_ini_keys(&rules, pack::SECTION, &[VERSION_ADDED]);
        let old = ini_writer::set_ini_values(
            &old,
            pack::SECTION,
            &[(VERSION_LEGACY, version::GAME_VERSION)],
        );
        let both = embed_kind(ModuleKind::Ui, &old, &importing(ModuleKind::Ui)).unwrap();
        let remaining = remove_kind(first, &both).unwrap();
        assert_eq!(
            ini_value(&remaining, pack::SECTION, VERSION_LEGACY),
            version::GAME_VERSION
        );
        assert_eq!(
            ini_value(&remaining, pack::SECTION, VERSION_PREVIOUS),
            "0.4.1"
        );
        let removed = remove_kind(first.other(), &remaining).unwrap();
        assert_eq!(ini_value(&removed, "Basic", MIN_VERSION), "0.4.1");
        assert_eq!(ini_value(&removed, pack::SECTION, VERSION_LEGACY), "");
    }
}

#[test]
fn missing_module_removal_keeps_other_module_and_user_minimum_changes() {
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let embedded = embed_kind(kind, b"[Basic]\n", &importing(kind)).unwrap();
        assert_eq!(remove_kind(kind.other(), &embedded).unwrap(), embedded);
        let changed = ini_writer::set_ini_values(&embedded, "Basic", &[(MIN_VERSION, "999.0")]);
        assert_eq!(
            ini_value(&remove_kind(kind, &changed).unwrap(), "Basic", MIN_VERSION),
            "999.0"
        );
    }
}

#[test]
fn map_verification_rejects_wrong_client_abi_and_shared_api_is_not_downgraded() {
    let both = embed_kind(ModuleKind::Ui, &embed(b"[Basic]\n", EMPTY).unwrap(), EMPTY).unwrap();
    let invalid = importing(ModuleKind::Rules);
    let packed = pack::pack_lines(&invalid);
    let values: Vec<_> = packed
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    let corrupt = ini_writer::replace_ini_section(&both, pack::UI_PACK, &values);
    let corrupt = ini_writer::set_ini_values(
        &corrupt,
        pack::SECTION,
        &[(pack::UI_SIZE, &invalid.len().to_string())],
    );
    assert!(
        verify_map(&IniFile::from_bytes(&corrupt).unwrap())
            .unwrap_err()
            .to_string()
            .contains("ui.wasm")
    );
    assert_eq!(extract(&corrupt).unwrap().as_deref(), Some(EMPTY));
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let future = ini_writer::set_ini_values(&both, pack::SECTION, &[("Api", "2.0")]);
        assert!(embed_kind(kind, &future, EMPTY).is_err());
        let repaired = remove_kind(kind, &future).unwrap();
        assert_eq!(ini_value(&repaired, pack::SECTION, "Api"), "2.0");
        assert!(
            IniFile::from_bytes(&repaired)
                .unwrap()
                .section(kind.other().section())
                .is_some()
        );
    }
}

#[test]
fn both_modules_are_independently_undoable_and_stale_workers_cannot_overwrite_them() {
    let mut doc = ra2_map_document::test_support::document();
    let original = doc.snapshot().bytes().unwrap();
    let stale = prepare_kind(
        ModuleKind::Ui,
        doc.snapshot(),
        doc.edit_revision(),
        Some(&importing(ModuleKind::Ui)),
    )
    .unwrap();
    apply(&mut doc, Some(&importing(ModuleKind::Rules))).unwrap();
    let rules = doc.snapshot().bytes().unwrap();
    assert!(doc.replace_prepared(stale, "stale UI worker").is_err());
    assert_eq!(doc.snapshot().bytes().unwrap(), rules);
    assert!(
        apply_kind(
            ModuleKind::Ui,
            &mut doc,
            Some(&importing(ModuleKind::Rules))
        )
        .is_err()
    );
    assert_eq!(doc.snapshot().bytes().unwrap(), rules);
    apply_kind(ModuleKind::Ui, &mut doc, Some(&importing(ModuleKind::Ui))).unwrap();
    let both = doc.snapshot().bytes().unwrap();
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), rules);
    assert!(doc.undo());
    assert_eq!(doc.snapshot().bytes().unwrap(), original);
    assert!(doc.redo());
    assert!(doc.redo());
    assert_eq!(doc.snapshot().bytes().unwrap(), both);
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        apply_kind(kind, &mut doc, None).unwrap();
        assert_eq!(
            extract_kind(kind.other(), &doc.snapshot().bytes().unwrap()).unwrap(),
            Some(importing(kind.other()))
        );
        assert!(doc.undo());
        assert_eq!(doc.snapshot().bytes().unwrap(), both);
    }
}

#[test]
fn cli_supports_ui_and_rules_without_overwriting_other_modules_or_extractions() {
    let root = tempfile::tempdir().unwrap();
    let map = root.path().join("双模块 map.map");
    fs::write(
        &map,
        ra2_map_document::new_map::NewMapOptions::default()
            .bytes()
            .unwrap(),
    )
    .unwrap();
    let run = |command: &str, arguments: Vec<OsString>| {
        let mut args = vec![OsString::from("editor"), command.into()];
        args.extend(arguments);
        Headless::try_parse_from(args)?.run()
    };
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let module = root.path().join(kind.file_name());
        fs::write(&module, importing(kind)).unwrap();
        let mut args = vec![
            map.clone().into_os_string(),
            module.clone().into_os_string(),
            map.clone().into_os_string(),
        ];
        // Default rules remains compatible; options may follow paths.
        if kind == ModuleKind::Ui {
            args.extend(["--kind".into(), "ui".into()]);
        }
        assert_eq!(run("wasm-embed", args).unwrap(), 0);
        for input in [&map, &module] {
            assert_eq!(
                run(
                    "wasm-check",
                    vec![
                        "--kind".into(),
                        kind.as_str().into(),
                        input.as_os_str().into()
                    ]
                )
                .unwrap(),
                0
            );
        }
        assert!(
            run(
                "wasm-check",
                vec![
                    "--kind".into(),
                    kind.other().as_str().into(),
                    module.into_os_string()
                ]
            )
            .is_err()
        );
        let extracted = root.path().join(format!("extracted-{}", kind.file_name()));
        let args = vec![
            map.clone().into_os_string(),
            extracted.clone().into_os_string(),
            format!("--kind={}", kind.as_str()).into(),
        ];
        assert_eq!(run("wasm-extract", args.clone()).unwrap(), 0);
        assert_eq!(fs::read(&extracted).unwrap(), importing(kind));
        assert!(run("wasm-extract", args).is_err());
        assert_eq!(fs::read(&extracted).unwrap(), importing(kind));
    }
    let both = fs::read(&map).unwrap();
    for first in [ModuleKind::Rules, ModuleKind::Ui] {
        fs::write(&map, &both).unwrap();
        for kind in [first, first.other()] {
            let args = vec![
                "--kind".into(),
                kind.as_str().into(),
                map.clone().into_os_string(),
                map.clone().into_os_string(),
            ];
            assert_eq!(run("wasm-remove", args).unwrap(), 0);
            assert!(
                extract_kind(kind, &fs::read(&map).unwrap())
                    .unwrap()
                    .is_none()
            );
            if kind == first {
                assert_eq!(
                    extract_kind(kind.other(), &fs::read(&map).unwrap()).unwrap(),
                    Some(importing(kind.other()))
                );
            }
        }
    }
    fs::write(&map, &both).unwrap();
    let wrong = root.path().join("rules.wasm");
    assert!(
        run(
            "wasm-embed",
            vec![
                "--kind".into(),
                "ui".into(),
                map.clone().into_os_string(),
                wrong.into_os_string(),
                map.clone().into_os_string()
            ]
        )
        .is_err()
    );
    assert_eq!(fs::read(&map).unwrap(), both);
}

#[test]
fn cli_rejects_invalid_duplicate_and_missing_kind_options() {
    for args in [
        vec!["--kind"],
        vec!["--kind", "typo", "input"],
        vec!["--kind", "ui", "--kind", "rules", "input"],
        vec!["--unknown", "rules"],
    ] {
        assert!(
            Headless::try_parse_from(["editor", "wasm-check"].into_iter().chain(args)).is_err()
        );
    }
    let parsed =
        Headless::try_parse_from(["editor", "wasm-extract", "--", "--kind", "ui"]).unwrap();
    let Headless::Wasm(WasmCommand::WasmExtract { kind, map, out }) = parsed else {
        panic!("wrong command")
    };
    assert_eq!(kind, ModuleKind::Rules);
    assert_eq!(map, Path::new("--kind"));
    assert_eq!(out, Path::new("ui"));
    let err =
        Headless::try_parse_from(["editor", "wasm-build", "--kind", "ui", "project"]).unwrap_err();
    assert_eq!(err.kind(), clap::error::ErrorKind::UnknownArgument);
    assert!(err.to_string().contains("--kind"));
}

#[test]
fn upgrading_an_editor_managed_minimum_retains_the_original_baseline() {
    for marker in [VERSION_LEGACY, VERSION_ADDED] {
        for first in [ModuleKind::Rules, ModuleKind::Ui] {
            for baseline in ["none", "0.0.0"] {
                let bytes = embed_kind(first, b"[Basic]\n", &importing(first)).unwrap();
                let bytes = ini_writer::remove_ini_keys(
                    &bytes,
                    pack::SECTION,
                    &[VERSION_ADDED, VERSION_LEGACY],
                );
                let bytes = ini_writer::set_ini_values(&bytes, "Basic", &[(MIN_VERSION, "0.0.1")]);
                let bytes = ini_writer::set_ini_values(
                    &bytes,
                    pack::SECTION,
                    &[(marker, "0.0.1"), (VERSION_PREVIOUS, baseline)],
                );
                let both = embed_kind(first.other(), &bytes, &importing(first.other())).unwrap();
                assert_eq!(
                    ini_value(&both, "Basic", MIN_VERSION),
                    version::GAME_VERSION
                );
                assert_eq!(ini_value(&both, pack::SECTION, VERSION_PREVIOUS), baseline);
                let remaining = remove_kind(first, &both).unwrap();
                let removed = remove_kind(first.other(), &remaining).unwrap();
                assert_eq!(
                    ini_value(&removed, "Basic", MIN_VERSION),
                    if baseline == "none" { "" } else { baseline }
                );
            }
        }
    }
}
