//! Creates C# or TypeScript projects and inspects or builds configured Wasm modules.

use ra2_map_i18n::tr;
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::wasm_mission::{self, ModuleKind};
use anyhow::{Context, Result, ensure};

mod csharp;
mod inspection;
mod process;
mod typescript;
pub use inspection::{BuiltSnapshot, FrozenModule, build_snapshot, inspect_project};
pub use process::TaskControl;

/// 新建扩展的源码语言。
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectLanguage {
    #[default]
    CSharp,
    TypeScript,
}

/// 使用所选语言创建工程，不覆盖现有目录。
pub fn create_project_with_language(target: &Path, language: ProjectLanguage) -> Result<()> {
    match language {
        ProjectLanguage::CSharp => csharp::create_project(target),
        ProjectLanguage::TypeScript => typescript::create_project(target),
    }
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

/// 使用默认的 C# 语言创建扩展工程。
pub fn create_project(target: &Path) -> Result<()> {
    create_project_with_language(target, ProjectLanguage::CSharp)
}

#[derive(Debug)]
struct ProjectConfig {
    kind: ModuleKind,
}

#[derive(Debug)]
struct ExtensionConfig {
    language: ProjectLanguage,
    modules: Vec<(PathBuf, ProjectConfig)>,
}

impl ExtensionConfig {
    fn read(project: &Path) -> Result<Self> {
        if csharp::is_project(project) {
            csharp::read_config(project)
        } else {
            typescript::read_config(project)
        }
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
        .context(tr!(scripting.open_extension_project_directory))?;
    Ok(ExtensionConfig::read(&project)?.kind())
}

/// 构建结果保留启动时捕获的模块类型，供调用方选择正确的地图区块。
#[derive(Debug)]
pub struct BuiltModule {
    pub kind: ModuleKind,
    pub path: PathBuf,
}

/// 在同一构建中校验全部模块，全部成功后才更新最终产物。
pub fn build_modules(project: &Path) -> Result<Vec<BuiltModule>> {
    build_modules_with(project, csharp::compile, typescript::compile)
}

fn build_modules_with(
    project: &Path,
    compile_csharp: impl FnOnce(&Path, &Path) -> Result<()>,
    compile_typescript: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<Vec<BuiltModule>> {
    process::check()?;
    let project = project
        .canonicalize()
        .context(tr!(scripting.open_extension_project_directory))?;
    let config = ExtensionConfig::read(&project)?;
    let directory = project.join(match config.language {
        ProjectLanguage::CSharp => csharp::OUTPUT_DIRECTORY,
        ProjectLanguage::TypeScript => typescript::OUTPUT_DIRECTORY,
    });
    fs::create_dir_all(&directory)?;
    let workspace = tempfile::tempdir_in(&directory)?;
    match config.language {
        ProjectLanguage::CSharp => compile_csharp(&project, workspace.path())?,
        ProjectLanguage::TypeScript => compile_typescript(&project, workspace.path())?,
    }
    let mut modules = Vec::new();
    for (_, module_config) in &config.modules {
        process::check()?;
        let wasm = workspace.path().join(module_config.kind.file_name());
        wasm_mission::verify_kind(module_config.kind, &wasm_mission::read_module(&wasm)?)?;
        modules.push(BuiltModule {
            kind: module_config.kind,
            path: directory.join(module_config.kind.file_name()),
        });
    }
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
                    tr!(
                        scripting.extension_output_regular_file_path,
                        path = module.path.display()
                    )
                );
                fs::copy(&module.path, &backup).context(tr!(scripting.back_up_extension_output))?;
                true
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
            Err(error) => return Err(error).context(tr!(scripting.read_previous_extension_output)),
        };
        previous.push(existed.then_some(backup));
    }
    for (index, module) in modules.iter().enumerate() {
        if let Err(error) = process::check()
            .and_then(|()| fs::rename(workspace.path().join(module.kind.file_name()), &module.path))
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
                return Err(error).context(tr!(
                    scripting.publish_failed_rollback_failed_errors,
                    errors = failures.join("; "),
                    path = recovery.display()
                ));
            }
            return Err(error).context(tr!(scripting.publish_extension_output));
        }
    }
    Ok(modules)
}
