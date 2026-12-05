//! User templates live outside map files; filenames never come from display names.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
const LIMIT: u64 = 16 * 1024 * 1024;
#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub id: String,
    pub name: String,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    name: String,
    package: Vec<u8>,
}
#[derive(Clone)]
pub(super) struct Store {
    pub root: PathBuf,
}
impl Default for Store {
    fn default() -> Self {
        Self {
            root: crate::editor_io::data_root().join("trigger-templates"),
        }
    }
}
impl Store {
    fn path(&self, id: &str) -> Result<PathBuf> {
        ensure!(
            !id.is_empty()
                && id.len() <= 100
                && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'),
            "Invalid template identifier"
        );
        Ok(self.root.join(format!("{id}.json")))
    }
    pub fn save(&self, name: &str, package: &[u8]) -> Result<Entry> {
        ensure!(
            !name.trim().is_empty()
                && name.chars().count() <= 120
                && !name.chars().any(char::is_control),
            "Template name must contain 1 to 120 printable characters"
        );
        ensure!(
            !package.is_empty() && package.len() <= 4 * 1024 * 1024,
            "Invalid package size"
        );
        fs::create_dir_all(&self.root)?;
        let id = format!(
            "{:x}-{:x}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        );
        let path = self.path(&id)?;
        let temp = path.with_extension("tmp");
        let bytes = serde_json::to_vec(&Saved {
            version: 1,
            name: name.trim().into(),
            package: package.to_vec(),
        })?;
        ensure!(bytes.len() as u64 <= LIMIT, "Template too large");
        let result = (|| -> Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp, &path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result?;
        Ok(Entry {
            id,
            name: name.trim().into(),
        })
    }
    fn load(&self, id: &str) -> Result<Saved> {
        let bytes = read_limited(&self.path(id)?)?;
        let saved: Saved = serde_json::from_slice(&bytes)?;
        ensure!(saved.version == 1, "Unsupported template version");
        ensure!(
            !saved.name.trim().is_empty()
                && saved.name.chars().count() <= 120
                && !saved.name.chars().any(char::is_control),
            "Invalid template name"
        );
        ensure!(
            !saved.package.is_empty() && saved.package.len() <= 4 * 1024 * 1024,
            "Invalid template package"
        );
        Ok(saved)
    }
    pub fn list(&self) -> Result<(Vec<Entry>, usize)> {
        if !self.root.exists() {
            return Ok((Vec::new(), 0));
        }
        let mut entries = Vec::new();
        let mut invalid = 0;
        for file in fs::read_dir(&self.root)? {
            let file = file?;
            let path = file.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                invalid += 1;
                continue;
            };
            match self.load(id) {
                Ok(saved) => entries.push(Entry {
                    id: id.into(),
                    name: saved.name,
                }),
                Err(_) => invalid += 1,
            }
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok((entries, invalid))
    }
    pub fn read(&self, id: &str) -> Result<Vec<u8>> {
        Ok(self.load(id)?.package)
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        fs::remove_file(self.path(id)?)?;
        Ok(())
    }
}
pub(super) fn read_limited(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path).with_context(|| format!("Cannot read {}", path.display()))?;
    ensure!(file.metadata()?.len() <= LIMIT, "File too large");
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, "File too large");
    Ok(bytes)
}
/// Export never truncates an existing package if writing the replacement fails.
pub(super) fn export_file(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= 4 * 1024 * 1024,
        "Invalid package size"
    );
    if path.exists() {
        ensure!(path.is_file(), "Export destination is not a file");
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let temp = parent.join(format!(".trigger-{stamp:x}.tmp"));
    let backup = parent.join(format!(".trigger-{stamp:x}.bak"));
    let result = (|| -> Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        let replacing = path.exists();
        if replacing {
            fs::rename(path, &backup)?;
        }
        if let Err(error) = fs::rename(&temp, path) {
            if replacing {
                let _ = fs::rename(&backup, path);
            }
            return Err(error.into());
        }
        if replacing {
            let _ = fs::remove_file(&backup);
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn templates_survive_reopen_and_identical_names_do_not_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            root: dir.path().into(),
        };
        let first = store.save("North reinforcements", b"first").unwrap();
        let second = store.save("North reinforcements", b"second").unwrap();
        assert_ne!(first.id, second.id);
        let reopened = Store {
            root: dir.path().into(),
        };
        assert_eq!(reopened.list().unwrap().0.len(), 2);
        assert_eq!(reopened.read(&first.id).unwrap(), b"first");
        reopened.remove(&second.id).unwrap();
        assert_eq!(reopened.list().unwrap().0.len(), 1);
    }
    #[test]
    fn export_replaces_files_but_never_moves_directories_or_truncates_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("logic.r2logic");
        export_file(&target, b"first").unwrap();
        export_file(&target, b"replacement").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"replacement");
        assert!(export_file(&target, b"").is_err());
        assert_eq!(fs::read(&target).unwrap(), b"replacement");
        let folder = dir.path().join("folder.r2logic");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("keep"), b"keep").unwrap();
        assert!(export_file(&folder, b"no").is_err());
        assert_eq!(fs::read(folder.join("keep")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn corrupt_templates_and_path_traversal_never_escape_store() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            root: dir.path().into(),
        };
        assert!(store.read("../outside").is_err());
        assert!(store.remove("../outside").is_err());
        assert!(store.save("\n", b"data").is_err());
        fs::write(dir.path().join("deadbeef.json"), b"bad json").unwrap();
        let (entries, bad) = store.list().unwrap();
        assert!(entries.is_empty());
        assert_eq!(bad, 1);
    }
}
