//! Uses the external create-vera20k and @vera20k/sdk packages.

use super::{ExtensionConfig, ModuleKind, ProjectConfig, ProjectLanguage, process::command_path};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

pub(super) const OUTPUT_DIRECTORY: &str = "build";

fn npm_command() -> Command {
    #[cfg(windows)]
    let command = {
        use std::os::windows::process::CommandExt as _;
        let mut command = Command::new("npm.cmd");
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW for npm.cmd's command processor
        command
    };
    #[cfg(not(windows))]
    let command = Command::new("npm");
    command
}

fn run(command: &mut Command) -> Result<Output> {
    super::process::output(command).context(tr!(scripting.could_not_start_npm))
}

fn node_command() -> Command {
    let mut command = Command::new("node");
    command.env_remove("NODE_OPTIONS").env_remove("NODE_PATH");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(0x0800_0000);
    }
    command
}

pub(super) fn create_project(target: &Path) -> Result<()> {
    let parent = target.parent().context(tr!(scripting.project_location))?;
    let name = target.file_name().context(tr!(scripting.project_name))?;
    fs::create_dir(target).with_context(|| target.display().to_string())?;
    let name = name.to_string_lossy();
    let mut command = npm_command();
    command.current_dir(command_path(parent));
    command
        .args(["create", "vera20k@latest"])
        .arg(name.as_ref())
        .args(["--", "--kind", "rules"]);
    let result = (|| {
        let output = run(&mut command)?;
        let output_text = if output.stderr.is_empty() {
            String::from_utf8_lossy(&output.stdout).into_owned()
        } else {
            String::from_utf8_lossy(&output.stderr).into_owned()
        };
        ensure!(
            output.status.success(),
            tr!(
                scripting.npm_failed_status_output,
                status = output.status,
                output = output_text.trim()
            )
        );
        read_config(target).context(tr!(scripting.create_ts_extension))?;
        Ok(())
    })();
    if result.is_err()
        && let Ok(metadata) = fs::symlink_metadata(target)
        && metadata.is_dir()
        && !metadata.file_type().is_symlink()
    {
        let _ = fs::remove_dir_all(target);
    }
    result
}

pub(super) fn read_config(project: &Path) -> Result<ExtensionConfig> {
    let root = project
        .canonicalize()
        .context(tr!(scripting.open_extension_project_directory))?;
    let config_path = root.join("vera.json");
    let config_metadata = fs::symlink_metadata(&config_path)?;
    ensure!(
        config_metadata.is_file() && !config_metadata.file_type().is_symlink(),
        "vera.json must be a regular project file"
    );
    let bytes = fs::read(config_path).context(tr!(scripting.missing_vera_json))?;
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).context(tr!(scripting.invalid_vera_json))?;
    let kind = match value["kind"].as_str() {
        Some("rules") => ModuleKind::Rules,
        Some("ui") => ModuleKind::Ui,
        _ => anyhow::bail!(tr!(scripting.vera_json_kind_rules_ui)),
    };
    let package_path = root.join("package.json");
    let package_metadata = fs::symlink_metadata(&package_path)?;
    ensure!(
        package_metadata.is_file() && !package_metadata.file_type().is_symlink(),
        "package.json must be a regular project file"
    );
    let bytes = fs::read(package_path).context(tr!(scripting.read_package_json))?;
    let package: serde_json::Value =
        serde_json::from_slice(&bytes).context(tr!(scripting.invalid_package_json))?;
    ensure!(package.is_object(), tr!(scripting.package_json_json_object));
    ensure!(
        package["devDependencies"]["@vera20k/sdk"].is_string()
            || package["dependencies"]["@vera20k/sdk"].is_string(),
        "package.json does not declare @vera20k/sdk"
    );
    Ok(ExtensionConfig {
        language: ProjectLanguage::TypeScript,
        modules: vec![(root, ProjectConfig { kind })],
    })
}

pub(super) fn compile(project: &Path, output: &Path) -> Result<()> {
    let config = read_config(project)?;
    let sdk = project.join("node_modules/@vera20k/sdk");
    let manifest_path = sdk.join("package.json");
    let manifest: serde_json::Value = serde_json::from_slice(
        &fs::read(&manifest_path).context(tr!(scripting.project_build_dependencies_missing))?,
    )
    .context(tr!(scripting.invalid_package_json))?;
    ensure!(
        manifest["name"] == "@vera20k/sdk",
        "Installed SDK package name is invalid"
    );
    let cli = sdk.join("bin/vera20k.js");
    ensure!(cli.is_file(), "Installed SDK CLI is missing");
    let mut command = node_command();
    command.current_dir(command_path(project));
    let target = output.join(config.modules[0].1.kind.file_name());
    command
        .arg(command_path(&cli))
        .args(["build", ".", "--out"])
        .arg(command_path(&target));
    let output =
        super::process::output(&mut command).context(tr!(scripting.could_not_start_node))?;
    let output_text = if output.stderr.is_empty() {
        String::from_utf8_lossy(&output.stdout).into_owned()
    } else {
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    ensure!(
        output.status.success(),
        tr!(
            scripting.npm_failed_status_output,
            status = output.status,
            output = output_text.trim()
        )
    );
    Ok(())
}

pub(super) fn generated_directory(project: &Path) -> Result<PathBuf> {
    let value: serde_json::Value = serde_json::from_slice(
        &fs::read(project.join("vera.json")).context(tr!(scripting.missing_vera_json))?,
    )
    .context(tr!(scripting.invalid_vera_json))?;
    let entry = value["entry"].as_str().unwrap_or("src/index.ts");
    let entry = Path::new(entry);
    ensure!(
        !entry.is_absolute()
            && entry
                .components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
        "vera.json entry must stay inside the project"
    );
    Ok(entry.parent().unwrap_or(Path::new("")).join("generated"))
}
