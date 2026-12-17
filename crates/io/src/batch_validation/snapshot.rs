//! Full diagnostics for a frozen document, without a save destination.
use super::*;
use ra2_map_document::document::Snapshot;
use serde_json::{Value, json};

#[derive(Clone)]
pub enum FrozenBytes {
    Document(Snapshot),
    Candidate(Vec<u8>),
}
#[derive(Clone)]
pub struct FrozenMap {
    pub bytes: FrozenBytes,
    pub directory: PathBuf,
    pub resources: Option<MapResources>,
    pub expected_revision: String,
    pub reads_ares: bool,
    pub name: String,
    pub origin: String,
    pub source: Value,
}

pub fn run_snapshot(
    frozen: &FrozenMap,
    strict: bool,
    dependencies: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<Value> {
    checkpoint(cancelled)?;
    ensure!(
        frozen.directory.is_absolute(),
        "Use an absolute game directory"
    );
    ensure!(!frozen.name.is_empty(), "Map name is required");
    let started = Instant::now();
    let mut map = CheckedMap {
        report: MapReport {
            input: frozen.name.clone(),
            passed: false,
            issues: Vec::new(),
            dependencies: None,
            output: None,
            elapsed_ms: 0.,
        },
        input_source: frozen.source.clone(),
        source: None,
        origin: frozen.origin.clone(),
        source_sha256: None,
        byte_length: None,
        resource_config_sha256: None,
        resource_revision: None,
    };
    let work = (|| -> Result<()> {
        let bytes = match &frozen.bytes {
            FrozenBytes::Document(snapshot) => snapshot.bytes()?,
            FrozenBytes::Candidate(bytes) => bytes.clone(),
        };
        ensure!(
            bytes.len() <= ra2_map_document::source::MAX_SOURCE_BYTES,
            "Map exceeds 32 MiB"
        );
        checkpoint(cancelled)?;
        map.source_sha256 = Some(sha256_hex(&bytes));
        map.byte_length = Some(bytes.len());
        map.source = Some(frozen.source.clone());
        map.resource_config_sha256 = frozen
            .resources
            .as_ref()
            .map(|resources| serde_json::to_vec(resources).map(|bytes| sha256_hex(&bytes)))
            .transpose()?;
        let mut install =
            Install::open_with_resources(&frozen.directory, frozen.resources.clone(), cancelled)?;
        let revision = install.revision.id();
        map.resource_revision = Some(revision.clone());
        ensure!(
            revision == frozen.expected_revision,
            "Resources changed after capture; refresh and validate again"
        );
        ensure!(
            install.manager.ships_ares() == frozen.reads_ares,
            "Map INI dialect differs from the captured resources"
        );
        let scene = ra2_map_scene::map::load_scene_bytes_controlled(
            &mut install,
            &frozen.name,
            frozen.origin.clone(),
            bytes,
            started,
            Default::default(),
            cancelled,
        )?;
        checkpoint(cancelled)?;
        let (issues, audit, passed) =
            validate_scene(&scene, &install, &frozen.name, strict, dependencies)?;
        ra2_map_assets::profile::Revision::scan_with_resources(
            &frozen.directory,
            frozen.resources.as_ref(),
            cancelled,
        )?
        .check(Some(&frozen.expected_revision))?;
        map.report.issues = issues;
        map.report.dependencies = audit;
        map.report.passed = passed;
        Ok(())
    })();
    checkpoint(cancelled)?;
    if let Err(error) = work {
        map.report.issues.push(Issue {
            severity: "error",
            code: "LOAD_OR_IO".into(),
            location: String::new(),
            message: format!("{error:#}"),
        });
    }
    map.report.elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
    let report = json!({"schema_version":1,"command":"validate_snapshot","editor_version":env!("CARGO_PKG_VERSION"),"game_dir":frozen.directory,"strict":strict,"dependencies":dependencies,"resource_config_source":"captured_effective_configuration","passed":map.report.passed,"maps":[map]});
    ensure!(
        serde_json::to_vec(&report)?.len() < REPORT_LIMIT,
        "Validation report exceeds 8 MiB"
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_assets::test_support::Fixture;

    fn frozen() -> (Fixture, FrozenMap) {
        let fixture = Fixture::with_startup_archives();
        // Dependency auditing opens the installation CSF catalog. The
        // rendering fixture has no game text, so provide one valid record.
        let mut csf = b" FSC".to_vec();
        for word in [3u32, 1, 1, 0, 9] {
            csf.extend(word.to_le_bytes());
        }
        csf.extend(b" LBL");
        csf.extend(1u32.to_le_bytes());
        csf.extend(7u32.to_le_bytes());
        csf.extend(b"GENERAL");
        csf.extend(b" RTS");
        csf.extend(7u32.to_le_bytes());
        csf.extend(
            "General"
                .encode_utf16()
                .flat_map(|unit| (!unit).to_le_bytes()),
        );
        std::fs::write(fixture.0.join("ra2md.csf"), csf).unwrap();
        std::fs::write(fixture.0.join("artmd.ini"), b"[Movies]\r\n").unwrap();
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 20,
            height: 20,
            title: "Unsaved validation".into(),
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let install = Install::open_controlled(&fixture.0, &|| false).unwrap();
        let map = FrozenMap {
            bytes: FrozenBytes::Candidate(bytes),
            directory: fixture.0.clone(),
            resources: None,
            expected_revision: install.revision.id(),
            reads_ares: install.manager.ships_ares(),
            name: "unsaved.map".into(),
            origin: "Current unsaved document".into(),
            source: json!({"kind":"current_document","document_id":"frozen","document_revision":"1","target":null}),
        };
        (fixture, map)
    }
    #[test]
    fn snapshot_full_validation_uses_exact_bytes_without_sidecars_or_output_files() {
        let (fixture, map) = frozen();
        let bytes = match &map.bytes {
            FrozenBytes::Candidate(bytes) => bytes.clone(),
            _ => unreachable!(),
        };
        std::fs::write(
            fixture.0.join("unsaved.map.assets.json"),
            b"broken disk sidecar",
        )
        .unwrap();
        let report = run_snapshot(&map, false, false, &|| false).unwrap();
        assert_eq!(report["passed"], true, "{report}");
        assert_eq!(report["maps"][0]["source_sha256"], sha256_hex(&bytes));
        assert_eq!(
            report["maps"][0]["input_source"]["kind"],
            "current_document"
        );
        assert!(report["maps"][0]["output"].is_null());
        assert!(!fixture.0.join("unsaved.map").exists());
        let mut changed = map.clone();
        let embedded = crate::wasm_mission::embed_kind(
            crate::wasm_mission::ModuleKind::Rules,
            &bytes,
            b"\0asm\x01\0\0\0",
        )
        .unwrap();
        changed.bytes = FrozenBytes::Candidate(vera20k_core::util::ini_writer::set_ini_values(
            &embedded,
            "VeraWasm",
            &[("Api", "2.0")],
        ));
        let report = run_snapshot(&changed, false, false, &|| false).unwrap();
        assert_eq!(report["passed"], false, "{report}");
        assert!(
            report["maps"][0]["issues"]
                .as_array()
                .unwrap()
                .iter()
                .any(|issue| issue["code"] == "WASM_MODULE")
        );
    }
    #[test]
    fn snapshot_resource_change_and_cancellation_never_validate_another_revision() {
        let (_fixture, mut map) = frozen();
        assert!(
            run_snapshot(&map, false, true, &|| true)
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
        map.expected_revision = "different".into();
        let report = run_snapshot(&map, false, true, &|| false).unwrap();
        assert_eq!(report["passed"], false);
        assert!(
            report["maps"][0]["issues"][0]["message"]
                .as_str()
                .unwrap()
                .contains("Resources changed")
        );
        assert!(report["maps"][0]["dependencies"].is_null());
    }
    #[test]
    fn snapshot_diagnostics_and_dependencies_match_the_shared_validator() {
        let (_fixture, map) = frozen();
        let bytes = match &map.bytes {
            FrozenBytes::Candidate(bytes) => bytes.clone(),
            _ => unreachable!(),
        };
        let mut install =
            Install::open_with_resources(&map.directory, map.resources.clone(), &|| false).unwrap();
        let scene = ra2_map_scene::map::load_scene_bytes_controlled(
            &mut install,
            &map.name,
            map.origin.clone(),
            bytes,
            Instant::now(),
            Default::default(),
            &|| false,
        )
        .unwrap();
        for strict in [false, true] {
            let expected = validate_scene(&scene, &install, &map.name, strict, true).unwrap();
            let actual = run_snapshot(&map, strict, true, &|| false).unwrap();
            assert_eq!(actual["strict"], strict);
            assert_eq!(
                actual["maps"][0]["issues"],
                serde_json::to_value(expected.0).unwrap()
            );
            assert_eq!(
                actual["maps"][0]["dependencies"],
                serde_json::to_value(expected.1).unwrap()
            );
            assert_eq!(actual["passed"], expected.2);
        }
    }
}
