//! Invoke the project's npm build package through the system Node.js runtime.

use ra2_map_i18n::tr;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use super::super::process::command_path;
use anyhow::{Context, Result, ensure};

const BUILDER: &str = "@ra2-map-editor/mission-wasm-build";

pub(super) fn compile_module(project: &Path, wasm: &Path) -> Result<()> {
    compile_using(project, wasm, super::super::process::output)
}

fn node_command() -> Command {
    let mut command = Command::new("node");
    command.env_remove("NODE_OPTIONS").env_remove("NODE_PATH");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}

fn check_node_version(version: &str) -> Result<()> {
    let parts: Vec<_> = version
        .trim()
        .strip_prefix('v')
        .unwrap_or_default()
        .split('.')
        .map(str::parse::<u32>)
        .collect::<std::result::Result<_, _>>()
        .unwrap_or_default();
    ensure!(
        parts.len() == 3 && (parts[0], parts[1]) >= (22, 15),
        tr!(
            scripting.node_js_22_15_newer_required,
            version = version.trim()
        )
    );
    Ok(())
}

/// A joint child resolves its dependencies from the extension root, never from
/// the editor checkout, a global npm installation, or an unrelated ancestor.
fn dependency_root(project: &Path) -> Result<PathBuf> {
    if matches!(
        project.file_name().and_then(|name| name.to_str()),
        Some("rules" | "ui")
    ) && let Some(parent) = project.parent()
    {
        let manifest = parent.join("package.json");
        match fs::read(&manifest) {
            Ok(bytes) => {
                let package: serde_json::Value = serde_json::from_slice(&bytes)
                    .with_context(|| tr!(scripting.invalid_path, path = manifest.display()))?;
                ensure!(package.is_object(), tr!(scripting.package_json_json_object));
                if let Some(marker) = package.get("vera") {
                    ensure!(
                        marker.is_object() && marker["kind"] == "extension",
                        tr!(scripting.package_json_vera_object_kind_extension)
                    );
                    return Ok(parent.to_owned());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context(tr!(scripting.read_extension_package_json)),
        }
    }
    Ok(project.to_owned())
}

fn builder_script(root: &Path) -> Result<PathBuf> {
    let package = root.join("node_modules").join(BUILDER);
    let install = tr!(
        scripting.run_npm_install_path,
        path = command_path(root).display()
    );
    let bytes = fs::read(package.join("package.json")).with_context(|| {
        tr!(
            scripting.project_build_dependencies_missing_install,
            install = install
        )
    })?;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes).with_context(|| {
        tr!(
            scripting.invalid_builder_package_json_install,
            builder = BUILDER,
            install = install
        )
    })?;
    ensure!(
        manifest["name"] == BUILDER,
        tr!(scripting.invalid_build_package_install, install = install)
    );
    let entry = manifest["bin"]["ra2-mission-project"]
        .as_str()
        .context(tr!(scripting.installed_build_package_no_ra2_mission))?;
    let package = package
        .canonicalize()
        .context(tr!(scripting.open_project_build_package))?;
    let script = package.join(entry).canonicalize().with_context(|| {
        tr!(
            scripting.project_build_command_missing_install,
            install = install
        )
    })?;
    ensure!(
        script.starts_with(&package) && script.is_file(),
        tr!(
            scripting.invalid_project_build_command_install,
            install = install
        )
    );
    Ok(script)
}

fn compile_using(
    project: &Path,
    wasm: &Path,
    mut run: impl FnMut(&mut Command) -> io::Result<Output>,
) -> Result<()> {
    let mut version_command = node_command();
    version_command.arg("--version");
    let version =
        run(&mut version_command).context(tr!(scripting.cannot_start_node_js_install_node))?;
    ensure!(
        version.status.success(),
        tr!(
            scripting.cannot_check_node_js_version_error,
            error = String::from_utf8_lossy(&version.stderr).trim()
        )
    );
    check_node_version(&String::from_utf8_lossy(&version.stdout))?;

    let root = dependency_root(project)?;
    let script = builder_script(&root)?;
    let mut command = node_command();
    command
        .current_dir(command_path(&root))
        .arg(command_path(&script))
        .arg(command_path(project))
        .arg(command_path(wasm));
    let output = run(&mut command).context(tr!(scripting.start_project_extension_compiler))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        anyhow::bail!(tr!(
            scripting.extension_build_failed_status_output,
            status = output.status,
            output = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            }
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
