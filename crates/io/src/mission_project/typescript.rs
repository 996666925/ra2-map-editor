//! AssemblyScript project scaffolding, configuration and compilation.

use super::{ExtensionConfig, ModuleKind, ProjectConfig, ProjectLanguage};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::{fs, io::Write, path::Path};

mod compiler;

pub(super) const OUTPUT_DIRECTORY: &str = "dist";

pub(super) fn compile(project: &Path, output: &Path) -> Result<()> {
    compiler::compile_module(project, output)
}

macro_rules! template {
    ($file:literal) => {
        include_bytes!(concat!("../../../create-vera-app/template/", $file))
    };
}

pub(super) fn create_project(target: &Path) -> Result<()> {
    let files: &[(&str, &[u8])] = &[
        (".gitignore", template!("_gitignore")),
        (
            ".vscode/settings.json",
            template!("extension/.vscode/settings.json"),
        ),
        ("README.md", template!("README.md")),
        ("package.json", template!("extension/_package.json")),
        ("tsconfig.json", template!("extension/tsconfig.json")),
        ("rules/vera.json", template!("extension/rules/vera.json")),
        (
            "rules/src/main.ts",
            template!("extension/rules/src/main.ts"),
        ),
        ("ui/vera.json", template!("extension/ui/vera.json")),
        ("ui/src/main.ts", template!("extension/ui/src/main.ts")),
        (
            "shared/protocol.ts",
            template!("extension/shared/protocol.ts"),
        ),
    ];
    // The root is created exclusively; cleanup can never remove an existing project.
    fs::create_dir(target).with_context(|| target.display().to_string())?;
    let result = (|| {
        for (name, bytes) in files {
            let path = target.join(name);
            fs::create_dir_all(
                path.parent()
                    .context(tr!(scripting.missing_template_directory))?,
            )?;
            fs::File::create_new(path)?.write_all(bytes)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(target);
    }
    result
}

pub(super) fn read_module_config(project: &Path) -> Result<ProjectConfig> {
    let config_bytes =
        fs::read(project.join("vera.json")).context(tr!(scripting.missing_vera_json))?;
    let config: serde_json::Value =
        serde_json::from_slice(&config_bytes).context(tr!(scripting.invalid_vera_json))?;
    let kind = match config["kind"].as_str() {
        Some("rules") => ModuleKind::Rules,
        Some("ui") => ModuleKind::Ui,
        _ => anyhow::bail!(tr!(scripting.vera_json_kind_rules_ui)),
    };
    Ok(ProjectConfig { kind })
}

pub(super) fn read_config(project: &Path) -> Result<ExtensionConfig> {
    let package_path = project.join("package.json");
    let extension = match fs::read(&package_path) {
        Ok(bytes) => {
            let package: serde_json::Value =
                serde_json::from_slice(&bytes).context(tr!(scripting.invalid_package_json))?;
            ensure!(package.is_object(), tr!(scripting.package_json_json_object));
            if let Some(config) = package.get("vera") {
                ensure!(
                    config.is_object() && config["kind"] == "extension",
                    tr!(scripting.package_json_vera_object_kind_extension)
                );
                true
            } else {
                false
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error).context(tr!(scripting.read_package_json)),
    };
    let modules = if extension {
        ensure!(
            !project.join("vera.json").try_exists()?,
            tr!(scripting.extension_root_not_contain_vera_json)
        );
        let mut modules = Vec::new();
        for kind in [ModuleKind::Rules, ModuleKind::Ui] {
            let path = project.join(kind.as_str());
            let resolved = path
                .canonicalize()
                .context(tr!(scripting.open_extension_module_directory))?;
            ensure!(
                resolved.starts_with(project),
                tr!(scripting.extension_module_directory_stay_inside)
            );
            ensure!(
                !resolved.join("package.json").try_exists()?,
                tr!(scripting.extension_modules_use_root_package_json)
            );
            let config = read_module_config(&resolved)?;
            ensure!(
                config.kind == kind,
                tr!(scripting.extension_module_kind_does_not_match)
            );
            modules.push((resolved, config));
        }
        modules
    } else {
        vec![(project.to_owned(), read_module_config(project)?)]
    };
    Ok(ExtensionConfig {
        language: ProjectLanguage::TypeScript,
        modules,
    })
}
