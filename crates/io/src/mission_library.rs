//! User templates live outside map files; filenames never come from display names.
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
const LIMIT: u64 = 16 * 1024 * 1024;
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub file_sha256: String,
    pub package_sha256: String,
    pub byte_length: usize,
}
#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    name: String,
    package: Vec<u8>,
}
#[derive(Clone)]
pub struct Store {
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
            tr!(scripting.invalid_template_identifier)
        );
        Ok(self.root.join(format!("{id}.json")))
    }
    pub fn prepare_save(&self, name: &str, package: &[u8]) -> Result<PreparedSave> {
        ensure!(
            !name.trim().is_empty()
                && name.chars().count() <= 120
                && !name.chars().any(char::is_control),
            tr!(scripting.template_name_contain_1_120_printable)
        );
        ensure!(
            !package.is_empty() && package.len() <= 4 * 1024 * 1024,
            tr!(scripting.invalid_package_size)
        );
        let id = format!(
            "{:x}-{:x}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
        );
        let bytes = serde_json::to_vec(&Saved {
            version: 1,
            name: name.trim().into(),
            package: package.to_vec(),
        })?;
        ensure!(
            bytes.len() as u64 <= LIMIT,
            tr!(scripting.template_too_large)
        );
        Ok(PreparedSave {
            path: self.path(&id)?,
            entry: entry(id, name.trim().into(), &bytes, package),
            bytes,
        })
    }
    pub fn save(&self, name: &str, package: &[u8]) -> Result<Entry> {
        self.prepare_save(name, package)?.apply()
    }
    fn load(&self, id: &str) -> Result<(Saved, Entry)> {
        let bytes = read_limited(&self.path(id)?)?;
        self.decode(id, &bytes)
    }
    fn decode(&self, id: &str, bytes: &[u8]) -> Result<(Saved, Entry)> {
        self.path(id)?;
        let saved: Saved = serde_json::from_slice(bytes)?;
        ensure!(
            saved.version == 1,
            tr!(scripting.unsupported_template_version)
        );
        ensure!(
            !saved.name.trim().is_empty()
                && saved.name.chars().count() <= 120
                && !saved.name.chars().any(char::is_control),
            tr!(scripting.invalid_template_name)
        );
        ensure!(
            !saved.package.is_empty() && saved.package.len() <= 4 * 1024 * 1024,
            tr!(scripting.invalid_template_package)
        );
        let metadata = entry(id.into(), saved.name.clone(), bytes, &saved.package);
        Ok((saved, metadata))
    }
    /// A file hash covers the stored name, format and package, not just its display label.
    pub fn read_checked(&self, id: &str, expected_package_sha256: &str) -> Result<Vec<u8>> {
        let (saved, entry) = self.load(id)?;
        ensure!(
            entry.package_sha256 == expected_package_sha256,
            tr!(scripting.template_package_changed_read_library_again)
        );
        Ok(saved.package)
    }
    pub fn describe(&self, id: &str) -> Result<Entry> {
        Ok(self.load(id)?.1)
    }
    pub fn remove_checked(&self, id: &str, expected_file_sha256: &str) -> Result<()> {
        let (_, entry) = self.load(id)?;
        ensure!(
            entry.file_sha256 == expected_file_sha256,
            tr!(scripting.template_file_changed_read_library_again)
        );
        fs::remove_file(self.path(id)?)?;
        Ok(())
    }
    pub fn list(&self) -> Result<(Vec<Entry>, usize)> {
        let scan = self.scan()?;
        Ok((scan.entries, scan.invalid))
    }
    pub fn scan(&self) -> Result<Scan> {
        if !self.root.exists() {
            return Ok(Scan {
                entries: Vec::new(),
                invalid: 0,
                snapshot_sha256: vera20k_core::util::sha256::sha256_hex(b"[]"),
            });
        }
        let mut entries = Vec::new();
        let mut invalid = 0;
        let mut files = Vec::new();
        let mut scanned = 0usize;
        let mut bytes_seen = 0u64;
        for file in fs::read_dir(&self.root)? {
            scanned += 1;
            ensure!(
                scanned <= 4096,
                tr!(scripting.template_library_exceeds_4096_files_scan)
            );
            let file = file?;
            let path = file.path();
            if path.extension().and_then(|s| s.to_str()) != Some("json") {
                continue;
            }
            let metadata = fs::symlink_metadata(&path)?;
            ensure!(
                metadata.is_file() && !metadata.file_type().is_symlink(),
                tr!(scripting.template_scan_requires_regular_files_scan)
            );
            // Budget against the bytes actually captured, even if another writer grows a file.
            ensure!(
                metadata.len() <= LIMIT,
                tr!(scripting.template_file_exceeds_16mi_b_scan)
            );
            ensure!(
                bytes_seen.saturating_add(metadata.len()) <= 64 * 1024 * 1024,
                tr!(scripting.template_library_exceeds_64mi_b_scan)
            );
            let raw = read_limited(&path)?;
            bytes_seen = bytes_seen.saturating_add(raw.len() as u64);
            ensure!(
                bytes_seen <= 64 * 1024 * 1024,
                tr!(scripting.template_library_exceeds_64mi_b_scan)
            );
            files.push((
                file.file_name().as_encoded_bytes().to_vec(),
                vera20k_core::util::sha256::sha256_hex(&raw),
            ));
            let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
                invalid += 1;
                continue;
            };
            match self.decode(id, &raw) {
                Ok((_, entry)) => entries.push(entry),
                Err(_) => invalid += 1,
            }
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        files.sort();
        Ok(Scan {
            entries,
            invalid,
            snapshot_sha256: vera20k_core::util::sha256::sha256_hex(&serde_json::to_vec(&files)?),
        })
    }
    pub fn read(&self, id: &str) -> Result<Vec<u8>> {
        Ok(self.load(id)?.0.package)
    }
    pub fn remove(&self, id: &str) -> Result<()> {
        let expected = self.describe(id)?.file_sha256;
        self.remove_checked(id, &expected)
    }
}
#[derive(Debug)]
pub struct Scan {
    pub entries: Vec<Entry>,
    pub invalid: usize,
    pub snapshot_sha256: String,
}
fn entry(id: String, name: String, file: &[u8], package: &[u8]) -> Entry {
    Entry {
        id,
        name,
        file_sha256: vera20k_core::util::sha256::sha256_hex(file),
        package_sha256: vera20k_core::util::sha256::sha256_hex(package),
        byte_length: package.len(),
    }
}
/// Frozen format-v1 bytes with a stable target identity; preparation never writes.
pub struct PreparedSave {
    path: PathBuf,
    pub entry: Entry,
    bytes: Vec<u8>,
}
impl PreparedSave {
    pub fn apply(self) -> Result<Entry> {
        let parent = self
            .path
            .parent()
            .context(tr!(scripting.missing_template_directory))?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&self.bytes)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&self.path)
            .map_err(|e| e.error)
            .context(tr!(scripting.publish_template_without_replacing_existing))?;
        Ok(self.entry)
    }
}
pub fn read_limited(path: &Path) -> Result<Vec<u8>> {
    let file = fs::File::open(path)
        .with_context(|| tr!(scripting.cannot_read_path, path = path.display()))?;
    ensure!(
        file.metadata()?.len() <= LIMIT,
        tr!(scripting.file_too_large)
    );
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= LIMIT, tr!(scripting.file_too_large));
    Ok(bytes)
}
/// Export never truncates an existing package if writing the replacement fails.
pub fn export_file(path: &Path, bytes: &[u8]) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= 4 * 1024 * 1024,
        tr!(scripting.invalid_package_size)
    );
    if path.exists() {
        ensure!(path.is_file(), tr!(scripting.export_destination_not_file));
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
    fn scan_fingerprints_corrupt_files_and_rejects_incomplete_or_nonregular_inputs() {
        let root = tempfile::tempdir().unwrap();
        let store = Store {
            root: root.path().join("templates"),
        };
        let empty = store.scan().unwrap().snapshot_sha256;
        fs::create_dir_all(&store.root).unwrap();
        assert_eq!(store.scan().unwrap().snapshot_sha256, empty);
        fs::write(store.root.join("deadbeef.json"), b"bad json").unwrap();
        let first = store.scan().unwrap();
        assert_eq!(first.invalid, 1);
        fs::write(store.root.join("deadbeef.json"), b"different corrupt json").unwrap();
        assert_ne!(first.snapshot_sha256, store.scan().unwrap().snapshot_sha256);
        let too_large = store.root.join("abcdef.json");
        fs::File::create(&too_large)
            .unwrap()
            .set_len(LIMIT + 1)
            .unwrap();
        assert!(store.scan().unwrap_err().to_string().contains("16MiB"));
        fs::remove_file(&too_large).unwrap();
        fs::create_dir(&too_large).unwrap();
        assert!(store.scan().is_err());
    }
    #[test]
    fn prepared_bytes_have_no_writes_and_never_replace_a_conflicting_id() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("templates");
        let store = Store { root: root.clone() };
        let prepared = store.prepare_save("中文模板", b"frozen package").unwrap();
        assert!(!root.exists());
        assert_eq!(
            prepared.entry.package_sha256,
            vera20k_core::util::sha256::sha256_hex(b"frozen package")
        );
        let path = prepared.path.clone();
        fs::create_dir_all(&root).unwrap();
        fs::write(&path, b"external file").unwrap();
        assert!(prepared.apply().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"external file");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
    }
    #[test]
    fn checks_bind_complete_file_and_exact_package_before_read_or_delete() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store {
            root: dir.path().into(),
        };
        let first = store.save("A", b"one").unwrap();
        assert_eq!(
            store
                .read_checked(&first.id, &first.package_sha256)
                .unwrap(),
            b"one"
        );
        assert!(store.remove_checked(&first.id, "old").is_err());
        let path = store.path(&first.id).unwrap();
        let renamed = serde_json::to_vec(&Saved {
            version: 1,
            name: "B".into(),
            package: b"one".to_vec(),
        })
        .unwrap();
        fs::write(&path, &renamed).unwrap();
        assert!(store.remove_checked(&first.id, &first.file_sha256).is_err());
        assert_eq!(fs::read(&path).unwrap(), renamed);
        assert_eq!(
            store
                .read_checked(&first.id, &first.package_sha256)
                .unwrap(),
            b"one"
        );
        fs::write(
            &path,
            serde_json::to_vec(&Saved {
                version: 1,
                name: "B".into(),
                package: b"two".to_vec(),
            })
            .unwrap(),
        )
        .unwrap();
        assert!(
            store
                .read_checked(&first.id, &first.package_sha256)
                .is_err()
        );
        let current = store.describe(&first.id).unwrap();
        assert_ne!(current.file_sha256, first.file_sha256);
        assert_ne!(current.package_sha256, first.package_sha256);
        store
            .remove_checked(&first.id, &current.file_sha256)
            .unwrap();
        assert!(!path.exists());
    }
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
