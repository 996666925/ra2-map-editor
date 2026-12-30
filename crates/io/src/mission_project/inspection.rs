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
    const MAX_DEPTH: usize = 24;
    let mut entries = Vec::new();
    let mut total = 0u64;
    let started = Instant::now();
    // Keep the bounded directory stack open so a wide parent is never
    // buffered in full between time and size checks.
    let mut walk = walkdir::WalkDir::new(root)
        .min_depth(1)
        .max_open(MAX_DEPTH + 2)
        .into_iter();
    while let Some(entry) = walk.next() {
        ensure!(
            started.elapsed() < Duration::from_secs(10),
            "Project input scan exceeded 10 seconds"
        );
        let entry = entry?;
        let name = entry.file_name().to_string_lossy();
        if (name.starts_with('.') && name != ".vscode")
            || matches!(
                name.as_ref(),
                "node_modules" | "build" | "dist" | "bin" | "obj"
            )
        {
            if entry.file_type().is_dir() {
                walk.skip_current_dir();
            }
            continue;
        }
        let path = entry.path();
        let metadata = fs::symlink_metadata(path)?;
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
        let relative = path.strip_prefix(root)?;
        if metadata.is_dir() {
            if generated_directory == Some(relative) {
                walk.skip_current_dir();
                continue;
            }
            ensure!(
                entry.depth() <= MAX_DEPTH,
                "Project source nesting exceeds 24 levels"
            );
        } else if metadata.is_file() {
            ensure!(
                entries.len() < 4096,
                "Project input scan exceeds 4096 files"
            );
            let mut bytes = Vec::new();
            fs::File::open(path)?
                .take(8 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)?;
            ensure!(
                bytes.len() <= 8 * 1024 * 1024,
                "Project input exceeds 8 MiB: {}",
                path.display()
            );
            total += bytes.len() as u64;
            ensure!(total <= 32 * 1024 * 1024, "Project inputs exceed 32 MiB");
            entries.push(json!({"path":relative.to_string_lossy().replace('\\',"/"),"bytes":bytes.len(),"sha256":sha256_hex(&bytes)}));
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
    fn source_scan_prunes_only_the_configured_generated_tree_and_sorts_paths() {
        let project = tempfile::tempdir().unwrap();
        for name in [
            "src/generated/skip.ts",
            "src/index.ts",
            "other/generated/keep.ts",
            ".vscode/settings.json",
            "other/.cache/skip.ts",
            "src/node_modules/skip.ts",
        ] {
            let path = project.path().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, name).unwrap();
        }
        let report = source_files(project.path(), Some(Path::new("src/generated"))).unwrap();
        let paths: Vec<_> = report["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["path"].as_str().unwrap())
            .collect();
        assert_eq!(
            paths,
            [
                ".vscode/settings.json",
                "other/generated/keep.ts",
                "src/index.ts"
            ]
        );
    }

    #[test]
    fn source_scan_accepts_files_under_24_directories_and_rejects_deeper_trees() {
        let project = tempfile::tempdir().unwrap();
        let last = project.path().join("a/".repeat(24));
        fs::create_dir_all(&last).unwrap();
        fs::write(last.join("input.ts"), b"test").unwrap();
        assert_eq!(source_files(project.path(), None).unwrap()["bytes"], 4);
        fs::create_dir(last.join("extra")).unwrap();
        let error = source_files(project.path(), None).unwrap_err();
        assert!(error.to_string().contains("24 levels"));
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn source_scan_rejects_directory_links_even_at_the_generated_path() {
        #[cfg(unix)]
        use std::os::unix::fs::symlink as symlink_dir;
        #[cfg(windows)]
        use std::os::windows::fs::symlink_dir;
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        if let Err(err) = symlink_dir(outside.path(), project.path().join("generated")) {
            if cfg!(windows) && err.raw_os_error() == Some(1314) {
                return;
            }
            panic!("{err}");
        }
        let error = source_files(project.path(), Some(Path::new("generated"))).unwrap_err();
        assert!(error.to_string().contains("source links"), "{error}");
    }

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
