//! Invoke the project's npm build package through the system Node.js runtime.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use anyhow::{Context, Result, ensure};

const BUILDER: &str = "@ra2-map-editor/mission-wasm-build";

pub(super) fn compile_module(project: &Path, wasm: &Path) -> Result<()> {
    compile_using(project, wasm, |command| command.output())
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
        "Node.js 22.15 or newer is required (found {}). Install a supported version and restart the editor.",
        version.trim()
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
                    .with_context(|| format!("Invalid {}", manifest.display()))?;
                ensure!(package.is_object(), "package.json must be a JSON object");
                if let Some(marker) = package.get("vera") {
                    ensure!(
                        marker.is_object() && marker["kind"] == "extension",
                        "package.json vera must be an object with kind extension"
                    );
                    return Ok(parent.to_owned());
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).context("Read extension package.json"),
        }
    }
    Ok(project.to_owned())
}

fn builder_script(root: &Path) -> Result<PathBuf> {
    let package = root.join("node_modules").join(BUILDER);
    let install = format!("Run npm install in {}", node_path(root).display());
    let bytes = fs::read(package.join("package.json"))
        .with_context(|| format!("Project build dependencies are missing. {install}"))?;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes)
        .with_context(|| format!("Invalid {BUILDER} package.json. {install}"))?;
    ensure!(
        manifest["name"] == BUILDER,
        "Invalid build package. {install}"
    );
    let entry = manifest["bin"]["ra2-mission-project"]
        .as_str()
        .context("The installed build package has no ra2-mission-project entry")?;
    let package = package
        .canonicalize()
        .context("Open project build package")?;
    let script = package
        .join(entry)
        .canonicalize()
        .with_context(|| format!("The project build command is missing. {install}"))?;
    ensure!(
        script.starts_with(&package) && script.is_file(),
        "Invalid project build command. {install}"
    );
    Ok(script)
}

// Node's module resolver rejects Windows verbatim prefixes even when Rust can
// open the path. Normalize only process arguments; keep Rust filesystem paths
// canonical, and preserve non-Unicode path components.
fn node_path(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        let mut components = path.components();
        if let Some(Component::Prefix(prefix)) = components.next() {
            let mut result = match prefix.kind() {
                Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:", char::from(drive))),
                Prefix::VerbatimUNC(server, share) => {
                    let mut result = PathBuf::from(r"\\");
                    result.push(server);
                    result.push(share);
                    result
                }
                _ => return path.to_owned(),
            };
            result.extend(components);
            return result;
        }
    }
    path.to_owned()
}

fn compile_using(
    project: &Path,
    wasm: &Path,
    mut run: impl FnMut(&mut Command) -> io::Result<Output>,
) -> Result<()> {
    let mut version_command = node_command();
    version_command.arg("--version");
    let version = run(&mut version_command).context(
        "Cannot start Node.js. Install Node.js 22.15 or newer, ensure node is on PATH, and restart the editor",
    )?;
    ensure!(
        version.status.success(),
        "Cannot check Node.js version: {}",
        String::from_utf8_lossy(&version.stderr).trim()
    );
    check_node_version(&String::from_utf8_lossy(&version.stdout))?;

    let root = dependency_root(project)?;
    let script = builder_script(&root)?;
    let mut command = node_command();
    command
        .current_dir(node_path(&root))
        .arg(node_path(&script))
        .arg(node_path(project))
        .arg(node_path(wasm));
    let output = run(&mut command).context("Start the project extension compiler")?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        anyhow::bail!(
            "Extension build failed ({}):\n{}",
            output.status,
            if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            }
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests;
