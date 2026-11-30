//! Scaffolds engine SDK projects and builds their configured Wasm module.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::wasm_mission::{self, ModuleKind};
use anyhow::{Context, Result, ensure};

mod compiler;
use compiler::compile_module;

macro_rules! template {
    ($file:literal) => {
        include_bytes!(concat!("../../create-vera-app/template/", $file))
    };
}

/// 一个扩展工程可以包含同步逻辑、本机界面，或同时包含两种模块。
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectKind {
    #[default]
    Extension,
    Rules,
    Ui,
}

impl ProjectKind {
    pub fn modules(self) -> &'static [ModuleKind] {
        match self {
            Self::Extension => &[ModuleKind::Rules, ModuleKind::Ui],
            Self::Rules => &[ModuleKind::Rules],
            Self::Ui => &[ModuleKind::Ui],
        }
    }
}

impl From<ModuleKind> for ProjectKind {
    fn from(kind: ModuleKind) -> Self {
        match kind {
            ModuleKind::Rules => Self::Rules,
            ModuleKind::Ui => Self::Ui,
        }
    }
}

/// 创建同时包含 rules、ui 和共享源码的 AssemblyScript 扩展工程。
/// 已有目录及用户文件保持原样。
pub fn create_project(target: &Path) -> Result<()> {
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
            fs::create_dir_all(path.parent().context("Missing template directory")?)?;
            fs::File::create_new(path)?.write_all(bytes)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(target);
    }
    result
}

#[derive(Debug, PartialEq, Eq)]
struct ProjectConfig {
    config_bytes: Vec<u8>,
    kind: ModuleKind,
}

impl ProjectConfig {
    fn read(project: &Path) -> Result<Self> {
        let config_bytes = fs::read(project.join("vera.json")).context("Missing vera.json")?;
        let config: serde_json::Value =
            serde_json::from_slice(&config_bytes).context("Invalid vera.json")?;
        let kind = match config["kind"].as_str() {
            Some("rules") => ModuleKind::Rules,
            Some("ui") => ModuleKind::Ui,
            _ => anyhow::bail!("vera.json kind must be rules or ui"),
        };
        Ok(Self { config_bytes, kind })
    }
}

#[derive(Debug, PartialEq, Eq)]
struct ExtensionConfig {
    modules: Vec<(PathBuf, ProjectConfig)>,
    build_configs: Vec<(PathBuf, Option<Vec<u8>>)>,
}

impl ExtensionConfig {
    fn read(project: &Path) -> Result<Self> {
        let package_path = project.join("package.json");
        let extension = match fs::read(&package_path) {
            Ok(bytes) => {
                let package: serde_json::Value =
                    serde_json::from_slice(&bytes).context("Invalid package.json")?;
                ensure!(package.is_object(), "package.json must be a JSON object");
                if let Some(config) = package.get("vera") {
                    ensure!(
                        config.is_object() && config["kind"] == "extension",
                        "package.json vera must be an object with kind extension"
                    );
                    true
                } else {
                    false
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error).context("Read package.json"),
        };
        let modules = if extension {
            ensure!(
                !project.join("vera.json").try_exists()?,
                "An extension root must not contain vera.json"
            );
            let mut modules = Vec::new();
            for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                let path = project.join(kind.as_str());
                let resolved = path
                    .canonicalize()
                    .context("Open extension module directory")?;
                ensure!(
                    resolved.starts_with(project),
                    "Extension module directory must stay inside the project"
                );
                ensure!(
                    !resolved.join("package.json").try_exists()?,
                    "Extension modules must use the root package.json"
                );
                let config = ProjectConfig::read(&resolved)?;
                ensure!(
                    config.kind == kind,
                    "Extension module kind does not match its directory"
                );
                modules.push((resolved, config));
            }
            modules
        } else {
            vec![(project.to_owned(), ProjectConfig::read(project)?)]
        };
        let mut build_configs = Vec::new();
        for directory in
            std::iter::once(project).chain(modules.iter().map(|(path, _)| path.as_path()))
        {
            for name in ["package.json", "tsconfig.json", "asconfig.json"] {
                let path = directory.join(name);
                let bytes = match fs::read(&path) {
                    Ok(bytes) => Some(bytes),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => return Err(error).with_context(|| path.display().to_string()),
                };
                build_configs.push((path, bytes));
            }
        }
        Ok(Self {
            modules,
            build_configs,
        })
    }

    fn kind(&self) -> ProjectKind {
        if self.modules.len() == 2 {
            ProjectKind::Extension
        } else {
            self.modules[0].1.kind.into()
        }
    }
}

/// 读取联合或单模块项目类型。
pub fn project_type(project: &Path) -> Result<ProjectKind> {
    let project = project
        .canonicalize()
        .context("Open the extension project directory")?;
    Ok(ExtensionConfig::read(&project)?.kind())
}

/// 从引擎 SDK 配置读取并验证模块类型。
pub fn project_kind(project: &Path) -> Result<ModuleKind> {
    Ok(ProjectConfig::read(project)?.kind)
}

/// 构建结果保留启动时捕获的模块类型，供调用方选择正确的地图区块。
#[derive(Debug)]
pub struct BuiltModule {
    pub kind: ModuleKind,
    pub path: PathBuf,
}

/// 使用系统 Node.js 和项目中安装的构建器编译模块。
pub fn build_project(project: &Path) -> Result<BuiltModule> {
    build_project_using(project, compile_module)
}

/// 在同一构建中校验全部模块，全部成功后才更新最终产物。
pub fn build_modules(project: &Path) -> Result<Vec<BuiltModule>> {
    build_modules_using(project, compile_module)
}

fn build_project_using(
    project: &Path,
    compile: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<BuiltModule> {
    let mut compile = Some(compile);
    ensure!(
        project_type(project)? != ProjectKind::Extension,
        "Use build_modules for a combined extension project"
    );
    Ok(build_modules_using(project, |project, wasm| {
        compile.take().context("Unexpected second module")?(project, wasm)
    })?
    .remove(0))
}

fn build_modules_using(
    project: &Path,
    mut compile: impl FnMut(&Path, &Path) -> Result<()>,
) -> Result<Vec<BuiltModule>> {
    let project = project
        .canonicalize()
        .context("Open the extension project directory")?;
    let config = ExtensionConfig::read(&project)?;
    let directory = project.join("dist");
    fs::create_dir_all(&directory)?;
    let workspace = tempfile::tempdir_in(&directory)?;
    let mut modules = Vec::new();
    for (path, config) in &config.modules {
        let wasm = workspace.path().join(config.kind.file_name());
        compile(path, &wasm)?;
        wasm_mission::verify_kind(config.kind, &wasm_mission::read_module(&wasm)?)?;
        modules.push(BuiltModule {
            kind: config.kind,
            path: directory.join(config.kind.file_name()),
        });
    }
    ensure!(
        ExtensionConfig::read(&project)? == config,
        "Extension project configuration changed during build; build again"
    );
    // Keep previous outputs for rollback if publishing a later file fails.
    let mut previous = Vec::new();
    for module in &modules {
        let backup = workspace
            .path()
            .join(format!("{}.previous", module.kind.as_str()));
        let existed = match fs::symlink_metadata(&module.path) {
            Ok(metadata) => {
                ensure!(
                    metadata.is_file(),
                    "Extension output must be a regular file: {}",
                    module.path.display()
                );
                fs::copy(&module.path, &backup).context("Back up extension output")?;
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error).context("Read previous extension output"),
        };
        previous.push(existed.then_some(backup));
    }
    for (index, module) in modules.iter().enumerate() {
        if let Err(error) = fs::rename(workspace.path().join(module.kind.file_name()), &module.path)
        {
            let mut failures = Vec::new();
            for (module, backup) in modules[..index].iter().zip(&previous).rev() {
                let restored = if let Some(backup) = backup {
                    fs::rename(backup, &module.path)
                } else {
                    fs::remove_file(&module.path)
                };
                if let Err(error) = restored {
                    failures.push(format!("{}: {error}", module.path.display()));
                }
            }
            if !failures.is_empty() {
                let recovery = workspace.keep();
                return Err(error).context(format!(
                    "Publish failed; rollback failed: {}. Backups retained in {}",
                    failures.join("; "),
                    recovery.display()
                ));
            }
            return Err(error).context("Publish extension output");
        }
    }
    Ok(modules)
}

#[cfg(test)]
mod tests;
