//! Read-only validation, sharing publication sources and command-line diagnostics.
use crate::{
    cli::{Issue, MapReport, validate_scene},
    map_input::{self, Input},
};
use anyhow::{Result, ensure};
use ra2_map_assets::{assets::Install, map_resources::MapResources};
use serde::Serialize;
use std::{path::PathBuf, time::Instant};
use vera20k_core::util::sha256::sha256_hex;

mod snapshot;
pub use snapshot::{FrozenBytes, FrozenMap, run_snapshot};

pub const REPORT_LIMIT: usize = 8 * 1024 * 1024;
#[derive(Clone)]
pub struct Request {
    pub game_dir: PathBuf,
    pub maps: Vec<Input>,
    pub strict: bool,
    pub dependencies: bool,
}
impl Request {
    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.maps.is_empty() && self.maps.len() <= 16,
            "Choose 1..16 maps"
        );
        for input in &self.maps {
            input.check()?;
        }
        let game_dir = self.game_dir.to_str().unwrap_or_default();
        ensure!(
            self.game_dir.is_absolute()
                && !game_dir.chars().any(char::is_control)
                && game_dir.chars().count() <= 4096,
            "Use an absolute game directory path of at most 4096 printable characters"
        );
        Ok(())
    }
}
#[derive(Serialize)]
struct CheckedMap {
    #[serde(flatten)]
    report: MapReport,
    input_source: serde_json::Value,
    source: Option<serde_json::Value>,
    origin: String,
    source_sha256: Option<String>,
    byte_length: Option<usize>,
    resource_config_sha256: Option<String>,
    resource_revision: Option<String>,
}
fn checkpoint(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "Batch validation cancelled");
    Ok(())
}
fn source_label(input: &Input) -> String {
    match input {
        Input::Disk { path } => path.display().to_string(),
        Input::Archive {
            path,
            member,
            containers,
        } => std::iter::once(path.display().to_string())
            .chain(containers.iter().cloned())
            .chain(std::iter::once(member.clone()))
            .collect::<Vec<_>>()
            .join("!"),
    }
}
fn check_map(
    request: &Request,
    input: &Input,
    install: &mut Install,
    cancelled: &dyn Fn() -> bool,
) -> CheckedMap {
    let started = Instant::now();
    let label = source_label(input);
    let mut result = CheckedMap {
        report: MapReport {
            input: label.clone(),
            passed: false,
            issues: Vec::new(),
            dependencies: None,
            output: None,
            elapsed_ms: 0.,
        },
        input_source: serde_json::to_value(input).unwrap(),
        source: None,
        origin: label,
        source_sha256: None,
        byte_length: None,
        resource_config_sha256: None,
        resource_revision: None,
    };
    let work = (|| -> Result<()> {
        checkpoint(cancelled)?;
        let (bytes, source) = map_input::source_bytes(input, cancelled)?;
        result.source = Some(source);
        result.source_sha256 = Some(sha256_hex(&bytes));
        result.byte_length = Some(bytes.len());
        let resources = match map_input::resource_config_bytes(input)? {
            Some(bytes) => {
                result.resource_config_sha256 = Some(sha256_hex(&bytes));
                Some(serde_json::from_slice::<MapResources>(&bytes)?.for_map(input.path())?)
            }
            None => None,
        };
        checkpoint(cancelled)?;
        let mut scoped;
        let effective = if let Some(resources) = resources {
            scoped = Install::open_with_resources(&request.game_dir, Some(resources), cancelled)?;
            &mut scoped
        } else {
            install
        };
        let name = match input {
            Input::Disk { .. } => result.report.input.as_str(),
            Input::Archive { .. } => input.name()?,
        };
        let scene = ra2_map_scene::map::load_scene_bytes_controlled(
            effective,
            name,
            result.origin.clone(),
            bytes,
            started,
            Default::default(),
            cancelled,
        )?;
        result.resource_revision = Some(scene.revision.id());
        checkpoint(cancelled)?;
        let (issues, dependencies, passed) = validate_scene(
            &scene,
            effective,
            &result.report.input,
            request.strict,
            request.dependencies,
        )?;
        result.report.issues = issues;
        result.report.dependencies = dependencies;
        result.report.passed = passed;
        checkpoint(cancelled)
    })();
    if let Err(error) = work {
        result.report.issues.push(Issue {
            severity: "error",
            code: "LOAD_OR_IO".into(),
            location: String::new(),
            message: format!("{error:#}"),
        });
    }
    result.report.elapsed_ms = started.elapsed().as_secs_f64() * 1000.;
    result
}

/// No map, sidecar, preferences or report file is written. The caller owns retention.
pub fn run(request: &Request, cancelled: &dyn Fn() -> bool) -> Result<serde_json::Value> {
    request.check()?;
    checkpoint(cancelled)?;
    let mut install = Install::open_controlled(&request.game_dir, cancelled)?;
    let mut maps = Vec::new();
    let mut report_bytes = 0usize;
    for input in &request.maps {
        checkpoint(cancelled)?;
        let report = check_map(request, input, &mut install, cancelled);
        checkpoint(cancelled)?;
        report_bytes = report_bytes.saturating_add(serde_json::to_vec(&report)?.len());
        ensure!(
            report_bytes < REPORT_LIMIT - 32768,
            "Batch report exceeds 8 MiB; check fewer maps"
        );
        maps.push(report);
    }
    Ok(
        serde_json::json!({"schema_version":1,"command":"validate","editor_version":env!("CARGO_PKG_VERSION"),"game_dir":request.game_dir,"strict":request.strict,"dependencies":request.dependencies,"passed":maps.iter().all(|m|m.report.passed),"maps":maps}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_assets::test_support::Fixture;
    use std::{fs, io::Write};
    use vera20k_core::assets::mix_archive::test_support::make_new_format_mix_bytes;

    fn map_bytes() -> Vec<u8> {
        let mut bytes = b"; Exact original bytes\r\n".to_vec();
        bytes.extend(
            ra2_map_document::new_map::NewMapOptions {
                title: "Archive source".into(),
                width: 20,
                height: 20,
                ..Default::default()
            }
            .bytes()
            .unwrap(),
        );
        bytes
    }
    fn request(fixture: &Fixture, maps: Vec<Input>) -> Request {
        Request {
            game_dir: fixture.0.clone(),
            maps,
            strict: false,
            dependencies: false,
        }
    }
    struct CwdMap(PathBuf);
    impl CwdMap {
        fn create(name: &str) -> Self {
            let path = std::env::current_dir().unwrap().join(name);
            let mut file = fs::File::create_new(&path).unwrap();
            file.write_all(b"CWD shadow must not be read").unwrap();
            fs::write(MapResources::sidecar(&path), b"invalid CWD sidecar").unwrap();
            Self(path)
        }
    }
    impl Drop for CwdMap {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
            let _ = fs::remove_file(MapResources::sidecar(&self.0));
        }
    }

    #[test]
    fn explicit_archive_validation_ignores_same_name_loose_cwd_and_sidecars() {
        let fixture = Fixture::with_startup_archives();
        let member = format!(
            "batch-{}.map",
            fixture.0.file_name().unwrap().to_string_lossy()
        );
        let _cwd = CwdMap::create(&member);
        let bytes = map_bytes();
        let inner = make_new_format_mix_bytes(&[(&member, &bytes)]);
        let archive = make_new_format_mix_bytes(&[(&member, &bytes), ("inner.mix", &inner)]);
        let path = fixture.0.join("exact.mix");
        fs::write(&path, &archive).unwrap();
        fs::write(fixture.0.join(&member), b"loose shadow must not be read").unwrap();
        fs::write(
            MapResources::sidecar(&fixture.0.join(&member)),
            b"invalid loose sidecar",
        )
        .unwrap();
        fs::write(MapResources::sidecar(&path), b"invalid archive sidecar").unwrap();
        let inputs = vec![
            Input::Archive {
                path: path.clone(),
                member: member.clone(),
                containers: vec![],
            },
            Input::Archive {
                path: path.clone(),
                member: member.clone(),
                containers: vec!["inner.mix".into()],
            },
        ];
        let expected = serde_json::to_value(&inputs).unwrap();
        let report = run(&request(&fixture, inputs), &|| false).unwrap();
        assert_eq!(report["passed"], true, "{report}");
        for (index, map) in report["maps"].as_array().unwrap().iter().enumerate() {
            assert_eq!(map["input_source"], expected[index]);
            assert_eq!(map["source"]["kind"], "archive");
            assert_eq!(map["source"]["path"], path.to_str().unwrap());
            assert_eq!(map["source"]["archive_sha256"], sha256_hex(&archive));
            assert_eq!(map["source"]["member"], member);
            assert_eq!(map["source_sha256"], sha256_hex(&bytes));
            assert_eq!(map["byte_length"], bytes.len());
            assert!(map["resource_config_sha256"].is_null());
            assert!(!map["resource_revision"].as_str().unwrap().is_empty());
            assert_eq!(map["input"], map["origin"]);
        }
        assert_eq!(
            report["maps"][1]["source"]["containers"][0]["sha256"],
            sha256_hex(&inner)
        );
        assert!(
            report["maps"][1]["origin"]
                .as_str()
                .unwrap()
                .ends_with(&format!("!inner.mix!{member}"))
        );
        assert_eq!(fs::read(&path).unwrap(), archive);
    }

    #[test]
    fn missing_disk_archive_and_member_do_not_change_source_kind() {
        let fixture = Fixture::with_startup_archives();
        let bytes = map_bytes();
        let path = fixture.0.join("maps.mix");
        fs::write(
            &path,
            make_new_format_mix_bytes(&[("archived.map", &bytes)]),
        )
        .unwrap();
        fs::write(fixture.0.join("loose.map"), &bytes).unwrap();
        let inputs = vec![
            Input::Disk {
                path: fixture.0.join("archived.map"),
            },
            Input::Archive {
                path: path.clone(),
                member: "loose.map".into(),
                containers: vec![],
            },
            Input::Archive {
                path: fixture.0.join("missing.mix"),
                member: "loose.map".into(),
                containers: vec![],
            },
            Input::Archive {
                path,
                member: "archived.map".into(),
                containers: vec!["missing.mix".into()],
            },
        ];
        let expected = serde_json::to_value(&inputs).unwrap();
        let report = run(&request(&fixture, inputs), &|| false).unwrap();
        assert_eq!(report["passed"], false);
        for (index, map) in report["maps"].as_array().unwrap().iter().enumerate() {
            assert_eq!(map["input_source"], expected[index]);
            assert_eq!(map["passed"], false);
            assert_eq!(map["issues"][0]["code"], "LOAD_OR_IO");
            assert!(map["source_sha256"].is_null());
            assert!(map["byte_length"].is_null());
            assert!(map["source"].is_null());
        }
    }

    #[test]
    fn disk_validation_hashes_exact_map_and_sidecar_and_rejects_broken_sidecar() {
        let fixture = Fixture::with_startup_archives();
        let path = fixture.0.join("local.map");
        let bytes = map_bytes();
        let sidecar = br#"{"phobos":"off"}"#;
        fs::write(&path, &bytes).unwrap();
        fs::write(MapResources::sidecar(&path), sidecar).unwrap();
        let request = request(&fixture, vec![Input::Disk { path: path.clone() }]);
        let report = run(&request, &|| false).unwrap();
        let map = &report["maps"][0];
        assert_eq!(map["passed"], true, "{report}");
        assert_eq!(map["input"], path.to_str().unwrap());
        assert_eq!(map["source"]["kind"], "disk");
        assert_eq!(map["source_sha256"], sha256_hex(&bytes));
        assert_eq!(map["resource_config_sha256"], sha256_hex(sidecar));
        fs::write(MapResources::sidecar(&path), b"broken sidecar").unwrap();
        let report = run(&request, &|| false).unwrap();
        assert_eq!(report["maps"][0]["passed"], false);
        assert_eq!(report["maps"][0]["issues"][0]["code"], "LOAD_OR_IO");
        assert_eq!(report["maps"][0]["source_sha256"], sha256_hex(&bytes));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    #[test]
    fn cancellation_precedes_installation_access_and_paths_are_checked() {
        let request = Request {
            game_dir: std::env::temp_dir().join("missing-install"),
            maps: vec![Input::Disk {
                path: std::env::temp_dir().join("missing.map"),
            }],
            strict: false,
            dependencies: true,
        };
        assert!(
            run(&request, &|| true)
                .unwrap_err()
                .to_string()
                .contains("cancelled")
        );
        let mut bad = request.clone();
        bad.maps.clear();
        assert!(bad.check().is_err());
        bad = request.clone();
        bad.maps[0] = Input::Disk {
            path: "relative.map".into(),
        };
        assert!(bad.check().is_err());
        bad = request;
        bad.maps = vec![
            Input::Disk {
                path: std::env::temp_dir().join("a.map")
            };
            17
        ];
        assert!(bad.check().is_err());
        let archive = std::env::temp_dir().join("maps.mix");
        for member in [
            "",
            ".",
            "..",
            "sub/map.map",
            "sub\\map.map",
            "C:map.map",
            "bad\n.map",
        ] {
            bad.maps = vec![Input::Archive {
                path: archive.clone(),
                member: member.into(),
                containers: vec![],
            }];
            assert!(bad.check().is_err(), "{member:?}");
        }
        bad.maps = vec![Input::Archive {
            path: archive,
            member: "valid.map".into(),
            containers: vec!["nested.mix".into(); 9],
        }];
        assert!(bad.check().is_err());
    }
}
