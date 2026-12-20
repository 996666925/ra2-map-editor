use super::*;
use crate::mission_project::{ProjectKind, build_modules_with, project_type};
use std::ffi::OsStr;

fn wasm_module(kind: ModuleKind) -> &'static [u8] {
    match kind {
        ModuleKind::Rules => b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x02\x16\x01\x0cvera:sim@1.0\x05frame\0\0",
        ModuleKind::Ui => b"\0asm\x01\0\0\0\x01\x05\x01\x60\0\x01\x7f\x02\x20\x01\x0fvera:client@1.0\x0cclient_frame\0\0",
    }
}

fn output(code: u32, stdout: &str, stderr: &str) -> Output {
    #[cfg(unix)]
    use std::os::unix::process::ExitStatusExt;
    #[cfg(windows)]
    use std::os::windows::process::ExitStatusExt;
    #[cfg(windows)]
    let status = std::process::ExitStatus::from_raw(code);
    #[cfg(unix)]
    let status = std::process::ExitStatus::from_raw((code as i32) << 8);
    Output {
        status,
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

fn fixture(root: &Path) {
    for name in [
        "Mod.slnx",
        "vera.json",
        "Vera20k.Mod.props",
        "Vera20k.Project.props",
        "Vera20k.Project.targets",
        "Rules/Rules.csproj",
        "Ui/Ui.csproj",
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "test config").unwrap();
    }
}

#[test]
fn scaffolding_reuses_the_installed_template_without_network_access() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("中文 project & spaces");
    let mut calls = 0;
    create_using(&target, |command| {
        calls += 1;
        assert_eq!(command.get_program(), "dotnet");
        let expected = if calls == 1 {
            vec!["new", "vera-mod", "--output", ".", "--dry-run"]
        } else {
            assert_eq!(calls, 2);
            fixture(&target);
            vec!["new", "vera-mod", "--output", "."]
        };
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            expected.iter().map(OsStr::new).collect::<Vec<_>>()
        );
        assert_eq!(
            command.get_current_dir(),
            Some(command_path(&target.canonicalize().unwrap()).as_path())
        );
        Ok(output(0, "ready", ""))
    })
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(project_type(&target).unwrap(), ProjectKind::Extension);
    assert!(!target.join("package.json").exists());
    assert!(create_using(&target, |_| panic!("must not overwrite")).is_err());
    assert!(target.join("Rules/Rules.csproj").is_file());
}

#[test]
fn missing_template_is_installed_without_a_pinned_version_before_creation() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("自动安装 template");
    let mut calls = 0;
    create_using(&target, |command| {
        calls += 1;
        let args = command.get_args().collect::<Vec<_>>();
        assert_eq!(
            command.get_current_dir(),
            Some(command_path(&target.canonicalize().unwrap()).as_path())
        );
        match calls {
            1 => {
                assert_eq!(
                    args,
                    ["new", "vera-mod", "--output", ".", "--dry-run"].map(OsStr::new)
                );
                Ok(output(103, "No templates found", ""))
            }
            2 => {
                assert_eq!(
                    args,
                    ["new", "install", "Vera20k.Templates", "--prerelease"].map(OsStr::new)
                );
                assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
                Ok(output(0, "installed", ""))
            }
            3 => {
                assert_eq!(args, ["new", "vera-mod", "--output", "."].map(OsStr::new));
                fixture(&target);
                Ok(output(0, "created", ""))
            }
            _ => panic!("unexpected command"),
        }
    })
    .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(project_type(&target).unwrap(), ProjectKind::Extension);
}

#[test]
fn failed_scaffolding_cleans_up_and_reports_the_failed_step() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    for failure in ["missing-dotnet", "install", "create", "incomplete"] {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("project");
        let mut calls = 0;
        let error = create_using(&target, |command| {
            calls += 1;
            if failure == "missing-dotnet" {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            let args = command.get_args().collect::<Vec<_>>();
            if args.contains(&OsStr::new("--dry-run")) {
                return Ok(output(if failure == "install" { 103 } else { 0 }, "", ""));
            }
            fs::write(target.join("partial"), "partial template")?;
            if failure == "install" {
                assert!(args.contains(&OsStr::new("install")));
                Ok(output(1, "NuGet unavailable", "network diagnostics"))
            } else if failure == "create" {
                Ok(output(1, "creation failed", "template diagnostics"))
            } else {
                Ok(output(0, "", ""))
            }
        })
        .unwrap_err();
        let message = format!("{error:#}");
        assert!(!target.exists());
        assert!(!message.contains("run: dotnet"));
        if failure == "missing-dotnet" {
            assert_eq!(calls, 1);
            assert!(message.contains("Install .NET SDK"));
        } else {
            assert_eq!(calls, 2);
        }
        if failure == "install" {
            assert!(message.contains("Automatically install"));
            assert!(message.contains("NuGet unavailable"));
            assert!(message.contains("network diagnostics"));
        }
        if failure == "create" {
            assert!(message.contains("creation failed"));
            assert!(message.contains("template diagnostics"));
        }
    }
}

#[test]
fn compilation_runs_the_solution_once_with_an_isolated_output_directory() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("临时 output & spaces");
    compile_using(root.path(), &output_dir, |command| {
        assert_eq!(command.get_program(), "dotnet");
        assert_eq!(
            command.get_current_dir(),
            Some(command_path(root.path()).as_path())
        );
        let expected = format!(
            "-p:VeraOutputDirectory={}",
            command_path(&output_dir).display()
        );
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["build", "Mod.slnx", "--configuration", "Release", &expected].map(OsStr::new)
        );
        Ok(output(0, "built", ""))
    })
    .unwrap();
    let error = compile_using(root.path(), &output_dir, |_| {
        Ok(output(1, "CS1002", "compiler error"))
    })
    .unwrap_err();
    assert!(format!("{error:#}").contains("CS1002"));
}

#[test]
fn semicolon_paths_are_tried_and_only_explained_after_build_failure() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("project;name");
    create_using(&target, |command| {
        if !command.get_args().any(|arg| arg == "--dry-run") {
            fixture(&target);
        }
        Ok(output(0, "", ""))
    })
    .unwrap();
    compile_using(&target, root.path(), |_| Ok(output(0, "", ""))).unwrap();
    let error = compile_using(&target, root.path(), |_| {
        Ok(output(1, "original build error", ""))
    })
    .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("without semicolons"));
    assert!(message.contains("original build error"));
}

#[test]
fn template_probe_errors_do_not_trigger_installation() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("project");
    let mut calls = 0;
    let error = create_using(&target, |_| {
        calls += 1;
        Ok(output(1, "SDK configuration error", "probe diagnostics"))
    })
    .unwrap_err();
    assert_eq!(calls, 1);
    assert!(!target.exists());
    let message = format!("{error:#}");
    assert!(message.contains("SDK configuration error"));
    assert!(message.contains("probe diagnostics"));
}

#[test]
fn dotnet_permission_errors_do_not_suggest_installing_the_sdk() {
    let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("project");
    let error = create_using(&target, |_| {
        Err(io::Error::from(io::ErrorKind::PermissionDenied))
    })
    .unwrap_err();
    let message = format!("{error:#}");
    assert!(message.contains("Could not start dotnet"));
    assert!(!message.contains("Install .NET SDK"));
    assert!(!target.exists());
}

#[test]
fn compilation_escapes_msbuild_property_separators_and_literal_percent() {
    let root = tempfile::tempdir().unwrap();
    let output_dir = root.path().join("path;with,spaces%3B");
    compile_using(root.path(), &output_dir, |command| {
        let property = command.get_args().last().unwrap().to_string_lossy();
        assert!(
            property.ends_with("path%3Bwith%2Cspaces%253B"),
            "{property}"
        );
        assert!(!property.contains(';'));
        assert!(!property.contains(','));
        Ok(output(0, "", ""))
    })
    .unwrap();
}

#[test]
fn csharp_build_validates_both_modules_before_publishing() {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let built = build_modules_with(
        root.path(),
        |_, output| {
            for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                fs::write(output.join(kind.file_name()), wasm_module(kind))?;
            }
            Ok(())
        },
        |_, _| anyhow::bail!("unexpected TypeScript compiler"),
    )
    .unwrap();
    assert_eq!(built.len(), 2);
    for module in built {
        assert_eq!(module.path.parent().unwrap().file_name().unwrap(), "build");
        assert_eq!(fs::read(module.path).unwrap(), wasm_module(module.kind));
    }
}

#[test]
fn csharp_build_failures_preserve_both_previous_outputs() {
    for failure in ["compiler", "missing-ui", "invalid-ui", "wrong-abi"] {
        let root = tempfile::tempdir().unwrap();
        fixture(root.path());
        let build = root.path().join("build");
        fs::create_dir(&build).unwrap();
        for kind in [ModuleKind::Rules, ModuleKind::Ui] {
            fs::write(build.join(kind.file_name()), kind.as_str()).unwrap();
        }
        let result = build_modules_with(
            root.path(),
            |_, output| {
                fs::write(output.join("rules.wasm"), wasm_module(ModuleKind::Rules))?;
                if failure == "compiler" {
                    anyhow::bail!("build failed");
                }
                if failure != "missing-ui" {
                    fs::write(
                        output.join("ui.wasm"),
                        match failure {
                            "invalid-ui" => b"invalid".as_slice(),
                            "wrong-abi" => wasm_module(ModuleKind::Rules),
                            _ => wasm_module(ModuleKind::Ui),
                        },
                    )?;
                }
                Ok(())
            },
            |_, _| anyhow::bail!("unexpected TypeScript compiler"),
        );
        assert!(result.is_err(), "{failure}");
        for kind in [ModuleKind::Rules, ModuleKind::Ui] {
            assert_eq!(
                fs::read(build.join(kind.file_name())).unwrap(),
                kind.as_str().as_bytes(),
                "{failure}"
            );
        }
        assert_eq!(fs::read_dir(build).unwrap().count(), 2);
    }
}

#[test]
fn csharp_project_leaves_build_file_validation_to_dotnet() {
    for missing in [
        "Rules/Rules.csproj",
        "Ui/Ui.csproj",
        "vera.json",
        "Vera20k.Mod.props",
        "Vera20k.Project.props",
        "Vera20k.Project.targets",
    ] {
        let root = tempfile::tempdir().unwrap();
        fixture(root.path());
        fs::remove_file(root.path().join(missing)).unwrap();
        assert_eq!(
            project_type(root.path()).unwrap(),
            ProjectKind::Extension,
            "{missing}"
        );
    }
}

#[test]
#[ignore = "requires .NET SDK, NuGet and Binaryen"]
fn installed_csharp_template_creates_and_builds_valid_modules() {
    let root = tempfile::tempdir().unwrap();
    let target = root.path().join("CSharp 扩展,with spaces");
    create_project(&target).unwrap();
    assert_eq!(project_type(&target).unwrap(), ProjectKind::Extension);
    let built = crate::mission_project::build_modules(&target).unwrap();
    assert_eq!(built.len(), 2);
    for module in built {
        crate::wasm_mission::verify_kind(module.kind, &fs::read(module.path).unwrap()).unwrap();
    }
}

#[test]
#[ignore = "requires .NET SDK and NuGet; installs into an isolated template hive"]
fn fresh_template_hive_is_bootstrapped_without_manual_commands() {
    let root = tempfile::tempdir().unwrap();
    let hive = root.path().join("template-hive");
    let target = root.path().join("自动安装 CSharp project");
    let mut installed = false;
    create_using(&target, |command| {
        if command.get_args().any(|arg| arg == "install") {
            installed = true;
        }
        command.arg("--debug:custom-hive").arg(&hive).output()
    })
    .unwrap();
    assert!(installed);
    assert_eq!(project_type(&target).unwrap(), ProjectKind::Extension);
    // A second project uses the installed template and does not reinstall it.
    create_using(&root.path().join("second project"), |command| {
        assert!(!command.get_args().any(|arg| arg == "install"));
        command.arg("--debug:custom-hive").arg(&hive).output()
    })
    .unwrap();
}

#[test]
fn csharp_configuration_changes_during_build_do_not_block_publishing() {
    let root = tempfile::tempdir().unwrap();
    fixture(root.path());
    let built = build_modules_with(
        root.path(),
        |project, output| {
            for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                fs::write(output.join(kind.file_name()), wasm_module(kind))?;
            }
            fs::remove_file(project.join("Vera20k.Mod.props"))?;
            fs::write(project.join("Ui/Ui.csproj"), "changed config")?;
            fs::write(project.join("Directory.Build.props"), "new config")?;
            Ok(())
        },
        |_, _| anyhow::bail!("unexpected TypeScript compiler"),
    )
    .unwrap();
    assert_eq!(built.len(), 2);
    for built in built {
        assert_eq!(fs::read(built.path).unwrap(), wasm_module(built.kind));
    }
}
