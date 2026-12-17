//! Bounded project input reports and frozen, verified build results.
use super::{ExtensionConfig, ProjectLanguage, build_modules};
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
fn source_files(root: &Path) -> Result<Value> {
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
    Ok(
        json!({"files":entries,"bytes":total,"sha256":hash,"scope":"project files excluding hidden entries except .vscode, node_modules/build/dist/bin/obj; external SDK and toolchain contents are not frozen"}),
    )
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
    let language = match config.language {
        ProjectLanguage::CSharp => "csharp",
        ProjectLanguage::TypeScript => "typescript",
    };
    let modules: Vec<_> = config
        .modules
        .iter()
        .map(|(path, kind)| json!({"kind":kind.kind.as_str(),"path":path}))
        .collect();
    let builder = project.join("node_modules/@ra2-map-editor/mission-wasm-build/package.json");
    let builder_status = if config.language == ProjectLanguage::TypeScript {
        match fs::read(&builder) {
            Ok(bytes) => {
                ensure!(
                    bytes.len() <= 1024 * 1024,
                    "Build package manifest exceeds 1 MiB"
                );
                json!({"path":builder,"installed":true,"sha256":sha256_hex(&bytes),"bytes":bytes.len()})
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                json!({"path":builder,"installed":false,"action":"Run npm install in the selected project"})
            }
            Err(error) => return Err(error).context("Inspect project build package"),
        }
    } else {
        json!({"runtime":"dotnet","required_sdk_major":10,"template":"Vera20k.Templates/vera-mod","validation":"actual availability is checked by the existing create/build command"})
    };
    Ok(
        json!({"project":project,"language":language,"kind":if modules.len()==2{"extension"}else{config.modules[0].1.kind.as_str()},"modules":modules,"inputs":source_files(&project)?,"builder":builder_status}),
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
        super::super::create_project_with_language(&project, ProjectLanguage::TypeScript).unwrap();
        let before = inspect_project(&project).unwrap();
        assert_eq!(before["language"], "typescript");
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
        fs::write(project.join("rules/src/main.ts"), b"changed input").unwrap();
        assert_ne!(
            before["inputs"]["sha256"],
            inspect_project(&project).unwrap()["inputs"]["sha256"]
        );
    }
}
