//! Bounded project input reports and frozen, verified build results.
use super::{ExtensionConfig, build_modules};
use crate::wasm_mission::{self, ModuleKind};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use vera20k_core::util::sha256::sha256_hex;

pub struct FrozenModule {
    pub kind: ModuleKind,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}
pub struct BuiltSnapshot {
    pub report: Value,
    pub modules: Vec<FrozenModule>,
}
fn source_files(root: &Path, generated_directory: Option<&Path>) -> Result<Value> {
    let mut pending = vec![root.to_owned()];
    let mut entries = Vec::new();
    let mut total = 0u64;
    let started = Instant::now();
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            ensure!(
                started.elapsed() < Duration::from_secs(10),
                "Project input scan exceeded 10 seconds"
            );
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if (name.starts_with('.') && name != ".vscode")
                || matches!(
                    name.as_ref(),
                    "node_modules" | "build" | "dist" | "bin" | "obj"
                )
            {
                continue;
            }
            let path = entry.path();
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(
                !metadata.file_type().is_symlink(),
                "Project source links are not included: {}",
                path.display()
            );
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                ensure!(
                    metadata.file_attributes() & 0x400 == 0,
                    "Project source links are not included: {}",
                    path.display()
                );
            }
            if metadata.is_dir() {
                if generated_directory.is_some_and(|generated| {
                    path.strip_prefix(root)
                        .is_ok_and(|relative| relative == generated)
                }) {
                    continue;
                }
                ensure!(
                    path.strip_prefix(root)?.components().count() <= 24,
                    "Project source nesting exceeds 24 levels"
                );
                pending.push(path);
            } else if metadata.is_file() {
                ensure!(
                    entries.len() < 4096,
                    "Project input scan exceeds 4096 files"
                );
                let mut bytes = Vec::new();
                fs::File::open(&path)?
                    .take(8 * 1024 * 1024 + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(
                    bytes.len() <= 8 * 1024 * 1024,
                    "Project input exceeds 8 MiB: {}",
                    path.display()
                );
                total += bytes.len() as u64;
                ensure!(total <= 32 * 1024 * 1024, "Project inputs exceed 32 MiB");
                entries.push(json!({"path":path.strip_prefix(root)?.to_string_lossy().replace('\\',"/"),"bytes":bytes.len(),"sha256":sha256_hex(&bytes)}));
            }
        }
    }
    entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
    let hash = sha256_hex(&serde_json::to_vec(&entries)?);
    let scope = if generated_directory.is_some() {
        "project files excluding hidden entries except .vscode, the SDK-generated source directory, node_modules/build/dist/bin/obj; external SDK and toolchain contents are not frozen"
    } else {
        "project files excluding hidden entries except .vscode and node_modules/build/dist/bin/obj; external SDK and toolchain contents are not frozen"
    };
    Ok(json!({"files":entries,"bytes":total,"sha256":hash,"scope":scope}))
}
pub fn inspect_project(project: &Path) -> Result<Value> {
    ensure!(
        project.is_absolute(),
        "Use an absolute extension project directory"
    );
    let project = project
        .canonicalize()
        .context("Open the extension project directory")?;
    let config = ExtensionConfig::read(&project)?;
    let generated_directory = match config.language {
        super::ProjectLanguage::CSharp => None,
        super::ProjectLanguage::TypeScript => {
            Some(super::typescript::generated_directory(&project)?)
        }
    };
    let language = match config.language {
        super::ProjectLanguage::CSharp => "csharp",
        super::ProjectLanguage::TypeScript => "typescript",
    };
    let modules: Vec<_> = config
        .modules
        .iter()
        .map(|(path, kind)| json!({"kind":kind.kind.as_str(),"path":path}))
        .collect();
    let builder_status = match config.language {
        super::ProjectLanguage::CSharp => {
            json!({"runtime":"dotnet","required_sdk_major":10,"template":"Vera20k.Templates/vera-mod","validation":"actual availability is checked by the existing create/build command"})
        }
        super::ProjectLanguage::TypeScript => {
            json!({"runtime":"node","template":"create-vera20k","builder":"@vera20k/sdk","command":"node node_modules/@vera20k/sdk/bin/vera20k.js build"})
        }
    };
    Ok(
        json!({"project":project,"language":language,"kind":if modules.len()==2{"extension"}else{config.modules[0].1.kind.as_str()},"modules":modules,"inputs":source_files(&project, generated_directory.as_deref())?,"builder":builder_status}),
    )
}
pub fn build_snapshot(project: &Path) -> Result<BuiltSnapshot> {
    super::process::check()?;
    let before = inspect_project(project)?;
    let built = build_modules(project)?;
    super::process::check()?;
    let after = inspect_project(project)?;
    ensure!(
        before["inputs"] == after["inputs"] && before["modules"] == after["modules"],
        "Project inputs changed while building; inspect produced files and build again before embedding"
    );
    let mut modules = Vec::new();
    let mut outputs = Vec::new();
    for built in built {
        let bytes = wasm_mission::read_module(&built.path)?;
        wasm_mission::verify_kind(built.kind, &bytes)?;
        outputs.push(json!({"kind":built.kind.as_str(),"path":built.path,"bytes":bytes.len(),"sha256":sha256_hex(&bytes)}));
        modules.push(FrozenModule {
            kind: built.kind,
            path: built.path,
            bytes,
        });
    }
    Ok(BuiltSnapshot {
        report: json!({"project":before,"outputs":outputs,"all_modules_verified":true}),
        modules,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn project_reports_are_content_bound_and_exclude_outputs_dependencies_and_hidden_files() {
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("中文 extension");
        fs::create_dir_all(project.join("Rules")).unwrap();
        fs::create_dir_all(project.join("Ui")).unwrap();
        fs::write(project.join("Mod.slnx"), "fixture").unwrap();
        let before = inspect_project(&project).unwrap();
        assert_eq!(before["language"], "csharp");
        assert_eq!(before["modules"].as_array().unwrap().len(), 2);
        for name in ["dist/generated.wasm", "node_modules/package.json", ".env"] {
            let file = project.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"excluded").unwrap();
        }
        assert_eq!(
            before["inputs"],
            inspect_project(&project).unwrap()["inputs"]
        );
        fs::write(project.join("Rules/Rules.csproj"), b"changed input").unwrap();
        assert_ne!(
            before["inputs"]["sha256"],
            inspect_project(&project).unwrap()["inputs"]["sha256"]
        );
    }
}
