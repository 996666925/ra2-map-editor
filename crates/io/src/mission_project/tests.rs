use super::*;

fn module(kind: ModuleKind) -> &'static [u8] {
    // Real ABI-specific host imports, with one () -> i32 function type.
    match kind {
            ModuleKind::Rules => b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x02\x16\x01\x0cvera:sim@1.0\x05frame\0\0",
            ModuleKind::Ui => b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x02\x20\x01\x0fvera:client@1.0\x0cclient_frame\0\0",
        }
}

// 单模块布局仅用于验证已有工程和子模块的编译，不再提供创建入口。
fn single_module_fixture(project: &Path, kind: ModuleKind) {
    fs::create_dir_all(project).unwrap();
    fs::write(project.join("vera.json"), serde_json::to_vec(&serde_json::json!({
            "kind": kind.as_str(), "entry": "src/main.ts", "out": format!("dist/{}", kind.file_name())
        })).unwrap()).unwrap();
}

fn write_kind(project: &Path, kind: &str) {
    let path = project.join("vera.json");
    let mut config: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    config["kind"] = kind.into();
    fs::write(path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

#[test]
fn project_kind_uses_only_the_engine_module_config() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    assert!(project_kind(&project).is_err());
    single_module_fixture(&project, ModuleKind::Rules);
    assert_eq!(project_kind(&project).unwrap(), ModuleKind::Rules);
    write_kind(&project, "typo");
    assert!(
        project_kind(&project)
            .unwrap_err()
            .to_string()
            .contains("kind")
    );
    write_kind(&project, "ui");
    assert_eq!(project_kind(&project).unwrap(), ModuleKind::Ui);
    assert_eq!(project_type(&project).unwrap(), ProjectKind::Ui);
}

#[test]
fn project_type_rejects_invalid_package_markers_without_falling_back() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    single_module_fixture(&project, ModuleKind::Rules);
    for value in [
        "[]",
        "null",
        "{",
        r#"{"vera":null}"#,
        r#"{"vera":true}"#,
        r#"{"vera":"extension"}"#,
        r#"{"vera":{"kind":"rules"}}"#,
        r#"{"vera":{}}"#,
    ] {
        fs::write(project.join("package.json"), value).unwrap();
        assert!(project_type(&project).is_err(), "{value}");
        assert!(
            build_modules_using(&project, |_, _| panic!("must validate before compiling")).is_err()
        );
    }
    fs::write(project.join("package.json"), b"{}").unwrap();
    assert_eq!(project_type(&project).unwrap(), ProjectKind::Rules);
}

#[test]
fn build_captures_kind_and_promotes_only_validated_matching_artifact() {
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("项目 with spaces");
        single_module_fixture(&project, kind);
        let other = if kind == ModuleKind::Rules {
            ModuleKind::Ui
        } else {
            ModuleKind::Rules
        };
        fs::create_dir(project.join("dist")).unwrap();
        fs::write(
            project.join("dist").join(other.file_name()),
            b"keep other module",
        )
        .unwrap();
        fs::write(
            project.join("dist").join(kind.file_name()),
            b"previous artifact",
        )
        .unwrap();
        let result = build_project_using(&project, |_, wasm| {
            assert_eq!(wasm.file_name().unwrap(), kind.file_name());
            fs::write(wasm, module(kind))?;
            Ok(())
        })
        .unwrap();
        assert_eq!(result.kind, kind);
        assert_eq!(
            result.path,
            project
                .canonicalize()
                .unwrap()
                .join("dist")
                .join(kind.file_name())
        );
        assert_eq!(fs::read(result.path).unwrap(), module(kind));
        assert_eq!(
            fs::read(project.join("dist").join(other.file_name())).unwrap(),
            b"keep other module"
        );
        assert_eq!(fs::read_dir(project.join("dist")).unwrap().count(), 2);
    }
}

#[test]
fn failed_or_concurrently_reconfigured_build_preserves_both_artifacts() {
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        for failure in [
            "kind",
            "package",
            "entry",
            "invalid",
            "wrong-abi",
            "missing",
            "compiler",
        ] {
            let root = tempfile::tempdir().unwrap();
            let project = root.path().join("project");
            single_module_fixture(&project, kind);
            fs::create_dir(project.join("dist")).unwrap();
            for name in ["rules.wasm", "ui.wasm"] {
                fs::write(project.join("dist").join(name), name.as_bytes()).unwrap();
            }
            let result = build_project_using(&project, |project, wasm| {
                fs::write(wasm, module(kind))?;
                match failure {
                    "kind" => write_kind(
                        project,
                        if kind == ModuleKind::Rules {
                            "ui"
                        } else {
                            "rules"
                        },
                    ),
                    "package" => fs::write(
                        project.join("package.json"),
                        br#"{"vera":{"kind":"extension"}}"#,
                    )?,
                    "entry" => {
                        let mut config: serde_json::Value =
                            serde_json::from_slice(&fs::read(project.join("vera.json"))?)?;
                        config["entry"] = "src/changed.ts".into();
                        fs::write(project.join("vera.json"), serde_json::to_vec(&config)?)?;
                    }
                    "invalid" => fs::write(wasm, b"invalid Wasm")?,
                    "wrong-abi" => fs::write(
                        wasm,
                        module(if kind == ModuleKind::Rules {
                            ModuleKind::Ui
                        } else {
                            ModuleKind::Rules
                        }),
                    )?,
                    "missing" => fs::remove_file(wasm)?,
                    "compiler" => anyhow::bail!("compiler failed"),
                    _ => unreachable!(),
                }
                Ok(())
            });
            assert!(result.is_err(), "{kind:?}: {failure}");
            for name in ["rules.wasm", "ui.wasm"] {
                assert_eq!(
                    fs::read(project.join("dist").join(name)).unwrap(),
                    name.as_bytes()
                );
            }
            assert_eq!(fs::read_dir(project.join("dist")).unwrap().count(), 2);
        }
    }
}

#[test]
fn combined_project_has_one_package_two_modules_and_shared_sources() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("联合项目 with spaces");
    create_project(&project).unwrap();
    assert_eq!(project_type(&project).unwrap(), ProjectKind::Extension);
    assert!(!project.join("vera.json").exists());
    assert!(project.join("shared/protocol.ts").is_file());
    // The editor embeds the same templates as the npm scaffolder. Check every
    // extension resource so a new file cannot silently be omitted here.
    let templates =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../create-vera-app/template/extension");
    let mut directories = vec![templates.clone()];
    while let Some(directory) = directories.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if entry.file_type().unwrap().is_dir() {
                directories.push(path);
                continue;
            }
            let relative = path.strip_prefix(&templates).unwrap();
            let output = if relative == Path::new("_package.json") {
                project.join("package.json")
            } else {
                project.join(relative)
            };
            assert_eq!(
                fs::read(&output).unwrap(),
                fs::read(&path).unwrap(),
                "template mismatch: {}",
                relative.display()
            );
        }
    }
    let package: serde_json::Value =
        serde_json::from_slice(&fs::read(project.join("package.json")).unwrap()).unwrap();
    assert_eq!(package["scripts"]["build"], "ra2-mission-project .");
    assert_eq!(package["vera"], serde_json::json!({"kind": "extension"}));
    for directory in [project.clone(), project.join("rules"), project.join("ui")] {
        assert!(!directory.join("vera-mission.json").exists());
    }
    assert_eq!(package["devDependencies"]["assemblyscript"], "^0.28.20");
    assert_eq!(
        package["devDependencies"]["@ra2-map-editor/mission-wasm-build"],
        "^0.1.4"
    );
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        let path = project.join(kind.as_str());
        assert_eq!(project_kind(&path).unwrap(), kind);
        assert!(path.join("src/main.ts").is_file());
        assert!(!path.join("package.json").exists());
        assert!(!path.join("vendor").exists());
    }
    fs::write(project.join("shared/protocol.ts"), "user source").unwrap();
    assert!(create_project(&project).is_err());
    assert_eq!(
        fs::read_to_string(project.join("shared/protocol.ts")).unwrap(),
        "user source"
    );
}

#[test]
fn combined_build_publishes_both_validated_artifacts() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("联合项目 with spaces");
    create_project(&project).unwrap();
    let mut compiled = Vec::new();
    let built = build_modules_using(&project, |path, output| {
        let kind = project_kind(path)?;
        compiled.push(kind);
        fs::write(output, module(kind))?;
        Ok(())
    })
    .unwrap();
    assert_eq!(compiled, [ModuleKind::Rules, ModuleKind::Ui]);
    assert_eq!(built.len(), 2);
    for built in built {
        assert_eq!(fs::read(built.path).unwrap(), module(built.kind));
    }
    assert_eq!(fs::read_dir(project.join("dist")).unwrap().count(), 2);
}

#[test]
fn combined_build_failures_leave_both_previous_outputs_untouched() {
    for failure in [
        "compiler",
        "invalid",
        "wrong-abi",
        "root-config",
        "rules-config",
        "ui-config",
        "package.json",
        "tsconfig.json",
        "rules/asconfig.json",
        "ui/tsconfig.json",
    ] {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("extension");
        create_project(&project).unwrap();
        fs::create_dir(project.join("dist")).unwrap();
        for kind in [ModuleKind::Rules, ModuleKind::Ui] {
            fs::write(project.join("dist").join(kind.file_name()), kind.as_str()).unwrap();
        }
        let result = build_modules_using(&project, |path, output| {
            let kind = project_kind(path)?;
            fs::write(output, module(kind))?;
            if kind == ModuleKind::Ui {
                match failure {
                    "compiler" => anyhow::bail!("second compiler failed"),
                    "invalid" => fs::write(output, b"invalid")?,
                    "wrong-abi" => fs::write(output, module(ModuleKind::Rules))?,
                    "root-config" => fs::write(
                        project.join("package.json"),
                        br#"{"vera":{"kind":"invalid"}}"#,
                    )?,
                    "rules-config" => fs::write(
                        project.join("rules/vera.json"),
                        br#"{"kind":"rules","entry":"changed.ts"}"#,
                    )?,
                    "ui-config" => fs::write(
                        project.join("ui/vera.json"),
                        br#"{"kind":"ui","entry":"changed.ts"}"#,
                    )?,
                    name @ ("package.json"
                    | "tsconfig.json"
                    | "rules/asconfig.json"
                    | "ui/tsconfig.json") => fs::write(project.join(name), b"{}")?,
                    _ => unreachable!(),
                }
            }
            Ok(())
        });
        assert!(result.is_err(), "{failure}");
        for kind in [ModuleKind::Rules, ModuleKind::Ui] {
            assert_eq!(
                fs::read(project.join("dist").join(kind.file_name())).unwrap(),
                kind.as_str().as_bytes(),
                "{failure}"
            );
        }
        assert_eq!(fs::read_dir(project.join("dist")).unwrap().count(), 2);
    }
}

#[cfg(windows)]
#[test]
fn failed_second_publication_restores_both_previous_outputs() {
    use std::os::windows::fs::OpenOptionsExt;
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("extension");
    create_project(&project).unwrap();
    fs::create_dir(project.join("dist")).unwrap();
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        fs::write(project.join("dist").join(kind.file_name()), kind.as_str()).unwrap();
    }
    // Allow reading the old UI output for backup, but deny its replacement.
    let _locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(project.join("dist/ui.wasm"))
        .unwrap();
    let error = build_modules_using(&project, |path, output| {
        fs::write(output, module(project_kind(path)?))?;
        Ok(())
    })
    .unwrap_err();
    assert!(
        error.to_string().contains("Publish extension output"),
        "{error:#}"
    );
    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
        assert_eq!(
            fs::read(project.join("dist").join(kind.file_name())).unwrap(),
            kind.as_str().as_bytes()
        );
    }
    assert_eq!(fs::read_dir(project.join("dist")).unwrap().count(), 2);
}

#[test]
fn combined_project_rejects_missing_or_mismatched_modules_before_compiling() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("extension");
    create_project(&project).unwrap();
    write_kind(&project.join("ui"), "rules");
    assert!(project_type(&project).is_err());
    assert!(
        build_modules_using(&project, |_, _| panic!("must validate before compiling")).is_err()
    );
    fs::remove_file(project.join("ui/vera.json")).unwrap();
    assert!(project_type(&project).is_err());
}
