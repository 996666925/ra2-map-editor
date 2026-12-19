//! Explicit resource/schema identity. All file IO belongs on resource/IO workers.
use anyhow::{Context, Result, ensure};
use fnv::FnvHasher;
use lru::LruCache;
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::{
    hash::Hasher,
    io::Read,
    num::NonZeroUsize,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, MutexGuard},
};

/// Files whose size and filesystem change stamp are unchanged keep their content
/// digest between resource refreshes. Large MIX archives otherwise get read in
/// full on every refresh even when the user only changed a map-local source.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub(super) struct FileStamp {
    pub(super) size: u64,
    modified: u64,
    changed: u64,
    identity: u64,
}

impl FileStamp {
    pub(super) fn read(path: &Path) -> Result<Self> {
        let metadata = std::fs::metadata(path)?;
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt as _;
            Ok(Self {
                size: metadata.len(),
                modified: metadata.last_write_time(),
                changed: metadata.creation_time(),
                identity: u64::from(metadata.file_attributes()),
            })
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            Ok(Self {
                size: metadata.len(),
                modified: (metadata.mtime() as u64).rotate_left(17) ^ metadata.mtime_nsec() as u64,
                // Linking an immutable archive into a resource view changes
                // ctime on Unix without changing the bytes. Keep the stamp
                // stable across that operation and use the inode as identity.
                changed: 0,
                identity: metadata.dev().rotate_left(23) ^ metadata.ino(),
            })
        }
        #[cfg(not(any(windows, unix)))]
        {
            let modified = metadata
                .modified()?
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default();
            let created = metadata
                .created()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .unwrap_or_default();
            Ok(Self {
                size: metadata.len(),
                modified: modified.as_nanos() as u64,
                changed: created.as_nanos() as u64,
                identity: 0,
            })
        }
    }
}

#[derive(Clone, Copy)]
struct CachedHash {
    stamp: FileStamp,
    hash: u64,
}

const MAX_CACHED_FILES: usize = 100_000;

struct FileHashCache {
    entries: LruCache<PathBuf, CachedHash>,
}

impl FileHashCache {
    fn new(capacity: usize) -> Self {
        Self {
            entries: LruCache::sparse(NonZeroUsize::new(capacity).unwrap()),
        }
    }

    fn lookup(&mut self, path: &Path, stamp: FileStamp) -> Option<u64> {
        let entry = self.entries.get(path)?;
        if entry.stamp != stamp {
            self.entries.pop(path);
            return None;
        }
        Some(entry.hash)
    }

    fn remember(&mut self, path: &Path, entry: CachedHash) {
        // Quick same-size INI edits can share a timestamp. Always reread these files.
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("ini"))
        {
            return;
        }
        self.entries.put(path.to_owned(), entry);
    }

    fn remember_link(&mut self, source: &Path, target: &Path) {
        if let Some(entry) = self.entries.get(source).copied() {
            self.remember(target, entry);
        }
    }

    fn relocate(&mut self, from: &Path, to: &Path) {
        let mut moved = Vec::new();
        self.entries.retain(|path, entry| {
            let Ok(relative) = path.strip_prefix(from) else {
                return true;
            };
            moved.push((to.join(relative), *entry));
            false
        });
        // retain visits the most recent entry first. Publish it last to keep it hot.
        for (path, entry) in moved.into_iter().rev() {
            self.entries.put(path, entry);
        }
    }
}

fn file_hash_cache() -> MutexGuard<'static, FileHashCache> {
    static FILE_HASHES: LazyLock<Mutex<FileHashCache>> =
        LazyLock::new(|| Mutex::new(FileHashCache::new(MAX_CACHED_FILES)));
    FILE_HASHES
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}

pub(super) fn cached_file_hash(path: &Path, stamp: FileStamp) -> Option<u64> {
    file_hash_cache().lookup(path, stamp)
}

fn remember_file_hash(path: &Path, stamp: FileStamp, hash: u64) {
    file_hash_cache().remember(path, CachedHash { stamp, hash });
}

pub(super) fn remember_staged_file(source: &Path, target: &Path) -> Result<()> {
    let hash = file_hash_controlled(source, &|| false)?;
    remember_file_hash(target, FileStamp::read(target)?, hash);
    Ok(())
}

pub(super) fn remember_linked_staged_file(source: &Path, target: &Path) {
    file_hash_cache().remember_link(source, target);
}

pub(super) fn relocate_staged_hashes(from: &Path, to: &Path) {
    file_hash_cache().relocate(from, to);
}

pub const SCHEMA: &str = "vera20k-pinned-yr-v1";

pub fn hash(bytes: &[u8]) -> u64 {
    hash_parts([bytes])
}

/// Hash the concatenated bytes without adding lengths or separators.
pub fn hash_parts<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> u64 {
    let mut hash = FnvHasher::default();
    for part in parts {
        hash.write(part);
    }
    hash.finish()
}

pub fn file_hash(path: &Path) -> Result<u64> {
    file_hash_controlled(path, &|| false)
}
pub(crate) fn file_hash_controlled(path: &Path, cancelled: &dyn Fn() -> bool) -> Result<u64> {
    file_hash_with_stamp_controlled(path, cancelled).map(|(_, hash)| hash)
}

pub(super) fn file_hash_with_stamp_controlled(
    path: &Path,
    cancelled: &dyn Fn() -> bool,
) -> Result<(FileStamp, u64)> {
    let stamp = FileStamp::read(path)?;
    if let Some(hash) = cached_file_hash(path, stamp) {
        return Ok((stamp, hash));
    }
    let mut file = std::fs::File::open(path)?;
    ensure!(
        FileStamp::read(path)? == stamp,
        tr!(assets.asset_changed_being_read_path, path = path.display())
    );
    let mut buffer = [0; 65536];
    let mut hasher = FnvHasher::default();
    loop {
        ensure!(!cancelled(), "resource scan cancelled");
        let n = file.read(&mut buffer)?;
        if n == 0 {
            let hash = hasher.finish();
            if FileStamp::read(path)? == stamp {
                remember_file_hash(path, stamp, hash);
            }
            return Ok((stamp, hash));
        }
        hasher.write(&buffer[..n]);
    }
}

#[cfg(test)]
pub(super) fn file_hash_with_cache_status(path: &Path) -> Result<(u64, bool)> {
    let stamp = FileStamp::read(path)?;
    if let Some(hash) = cached_file_hash(path, stamp) {
        return Ok((hash, true));
    }
    Ok((file_hash_controlled(path, &|| false)?, false))
}
// Resource profile names (SCHEMA above) describe configuration, not compatibility.
// Bump this ID only when map/resource interpretation becomes incompatible with
// existing recovery data or region clipboards. Source edits and engine updates
// alone must not change it; generated resource caches are versioned separately.
const SCHEMA_COMPATIBILITY_ID: &str = "vera20k-editor-schema-v1";

/// Stable compatibility ID stored in resource revisions, recovery data and clips.
pub fn schema_id() -> String {
    SCHEMA_COMPATIBILITY_ID.to_owned()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Revision {
    pub schema: String,
    pub resources: String,
    pub files: usize,
    pub bytes: u64,
}
impl Revision {
    pub fn id(&self) -> String {
        format!("{}:{}", self.schema, self.resources)
    }
    /// Hash effective root resource inputs, including archives. Map outputs,
    /// logs, settings and exe files are deliberately separate from resources.
    pub fn scan(directory: &Path) -> Result<Self> {
        Self::scan_controlled(directory, &|| false)
    }
    pub fn scan_controlled(directory: &Path, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        let mut files = std::collections::BTreeMap::new();
        crate::resource_view::collect_tree(
            directory,
            Path::new(""),
            &mut files,
            true,
            &mut Vec::new(),
            cancelled,
        )?;
        Self::from_files(&files, cancelled)
    }

    fn from_files(
        files: &std::collections::BTreeMap<String, PathBuf>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let mut manifest = Vec::new();
        let mut bytes = 0;
        for (name, path) in files {
            let (stamp, digest) = file_hash_with_stamp_controlled(path, cancelled)?;
            bytes += stamp.size;
            manifest.extend_from_slice(name.as_bytes());
            manifest.push(0);
            manifest.extend_from_slice(&stamp.size.to_le_bytes());
            manifest.extend_from_slice(&digest.to_le_bytes());
        }
        Ok(Self {
            schema: schema_id(),
            resources: format!("{:016x}", hash(&manifest)),
            files: files.len(),
            bytes,
        })
    }
    pub fn scan_with_resources(
        directory: &Path,
        resources: Option<&crate::map_resources::MapResources>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let revision = Self::scan_controlled(directory, cancelled)?;
        Self::scan_resources_from_base(directory, resources, revision, cancelled)
    }

    /// Reuse a verified installation revision when only the map resource
    /// configuration changed. The base installation is still represented by
    /// `revision`; only newly selected directories and archives are scanned.
    pub fn scan_with_resources_from_base(
        directory: &Path,
        resources: Option<&crate::map_resources::MapResources>,
        revision: Self,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::scan_resources_from_base(directory, resources, revision, cancelled)
    }

    fn scan_resources_from_base(
        directory: &Path,
        resources: Option<&crate::map_resources::MapResources>,
        mut revision: Self,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let default = crate::map_resources::MapResources::default();
        let resources = resources.unwrap_or(&default);
        let paths = resources.paths(directory)?;
        if paths.needs_view()
            || !resources.ini.is_empty()
            || !resources.incremental_ini.is_empty()
            || resources.ares != crate::map_resources::AresMode::Auto
            || resources
                .extension_modes()
                .iter()
                .any(|(_, mode)| *mode != crate::map_resources::ExtensionMode::Auto)
        {
            let mut manifest = format!("resources-v1:{}:", revision.resources).into_bytes();
            manifest.extend(serde_json::to_vec(&(
                &resources.ini,
                &resources.incremental_ini,
                resources.ares,
            ))?);
            if resources
                .extension_modes()
                .iter()
                .any(|(_, mode)| *mode != crate::map_resources::ExtensionMode::Auto)
            {
                manifest.extend(serde_json::to_vec(&resources.extension_modes())?);
            }
            for (role, path) in paths.directories() {
                let mut files = std::collections::BTreeMap::new();
                crate::resource_view::collect_mounted_tree(
                    path,
                    Path::new(""),
                    &mut files,
                    true,
                    &mut Vec::new(),
                    cancelled,
                )?;
                let extra = Self::from_files(&files, cancelled)?;
                manifest.extend_from_slice(format!("{role}:{};", extra.resources).as_bytes());
                revision.files += extra.files;
                revision.bytes += extra.bytes;
            }
            for path in &paths.mixes {
                manifest.extend_from_slice(
                    format!("mix:{:016x};", file_hash_controlled(path, cancelled)?).as_bytes(),
                );
                revision.files += 1;
                revision.bytes += std::fs::metadata(path)?.len();
            }
            revision.resources = format!("{:016x}", hash(&manifest));
        }
        Ok(revision)
    }
    pub fn check(&self, expected: Option<&str>) -> Result<()> {
        ensure!(
            expected.is_none_or(|id| id == self.id()),
            tr!(assets.resources_schema_changed_refresh_resources)
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub version: u32,
    pub name: String,
    pub schema: String,
    pub game_dir: PathBuf,
    pub playtest_exe: Option<PathBuf>,
}
impl Profile {
    pub fn read(path: &Path) -> Result<Self> {
        Self::read_with_digest(path).map(|(profile, _)| profile)
    }
    /// Freeze the bounded bytes once for inspection and later candidate validation.
    pub fn read_with_digest(path: &Path) -> Result<(Self, String)> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)?
            .take(65537)
            .read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= 65536, tr!(assets.profile_file_too_large));
        let digest = format!("{:016x}:{}", hash(&bytes), bytes.len());
        Ok((Self::from_bytes(path, &bytes)?, digest))
    }
    /// Parse the exact bytes already captured by a file preparation command.
    pub fn from_bytes(path: &Path, bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= 65536, tr!(assets.profile_file_too_large));
        let mut p: Self = serde_json::from_slice(bytes)?;
        ensure!(
            p.version == 1 && matches!(p.schema.as_str(), SCHEMA | "vera20k-pinned-ares-v1"),
            tr!(assets.unsupported_profile_schema_unknown_engine)
        );
        ensure!(!p.name.trim().is_empty(), tr!(assets.profile_name_empty));
        let parent = path
            .parent()
            .context(tr!(assets.profile_path_no_parent_directory))?;
        if p.game_dir.is_relative() {
            p.game_dir = parent.join(&p.game_dir);
        }
        if let Some(exe) = &mut p.playtest_exe
            && exe.is_relative()
        {
            *exe = parent.join(&*exe);
        }
        ensure!(
            p.game_dir.is_dir(),
            tr!(assets.profile_asset_directory_does_not_exist)
        );
        Ok(p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_profile_resolves_relative_paths_and_tracks_exact_source_bytes() {
        let root = std::env::temp_dir().join(format!(
            "profile-中文 空格-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("game")).unwrap();
        let path = root.join("mod.json");
        let value = serde_json::json!({"version":1,"name":"Mod","schema":SCHEMA,"game_dir":"game","playtest_exe":"engine.exe"});
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        let (profile, digest) = Profile::read_with_digest(&path).unwrap();
        assert_eq!(profile.game_dir, root.join("game"));
        assert_eq!(profile.playtest_exe, Some(root.join("engine.exe")));
        assert_eq!(Profile::read_with_digest(&path).unwrap().1, digest);
        std::fs::write(&path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        assert_ne!(Profile::read_with_digest(&path).unwrap().1, digest);
        for (field, invalid) in [
            ("version", serde_json::json!(2)),
            ("schema", serde_json::json!("unknown")),
            ("name", serde_json::json!(" ")),
            ("extra", serde_json::json!(true)),
            ("game_dir", serde_json::json!("missing")),
        ] {
            let mut invalid_profile = value.clone();
            invalid_profile[field] = invalid;
            std::fs::write(&path, serde_json::to_vec(&invalid_profile).unwrap()).unwrap();
            assert!(Profile::read(&path).is_err());
        }
        std::fs::write(&path, vec![b' '; 65537]).unwrap();
        assert!(
            Profile::read(&path)
                .unwrap_err()
                .to_string()
                .contains("文件过大")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn schema_compatibility_is_explicit_and_survives_revision_roundtrip() {
        assert_eq!(schema_id(), "vera20k-editor-schema-v1");
        let revision = Revision {
            schema: schema_id(),
            resources: "same-resource-content".into(),
            ..Default::default()
        };
        let restored: Revision =
            serde_json::from_str(&serde_json::to_string(&revision).unwrap()).unwrap();
        restored.check(Some(&revision.id())).unwrap();

        let incompatible = Revision {
            schema: "vera20k-editor-schema-v2".into(),
            ..revision.clone()
        };
        assert!(incompatible.check(Some(&restored.id())).is_err());
        let different_resources = Revision {
            resources: "different-resource-content".into(),
            ..revision
        };
        assert!(different_resources.check(Some(&restored.id())).is_err());
    }

    #[test]
    fn fnv1a_hashes_match_saved_values_across_read_boundaries() {
        assert_eq!(hash(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash(b"foobar"), 0x8594_4171_f739_67e8);
        let bytes = vec![0x37; 131_073];
        let expected = 0xc31f_871c_a94f_9796;
        assert_eq!(hash(&bytes), expected);
        assert_eq!(hash_parts(bytes.chunks(8191)), expected);
        let fixture = crate::test_support::Fixture::new();
        let path = fixture.0.join("hash-boundary.mix");
        std::fs::write(&path, bytes).unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            file_hash_controlled(&path, &|| {
                calls.set(calls.get() + 1);
                calls.get() == 2
            })
            .is_err()
        );
        assert_eq!(
            file_hash_with_cache_status(&path).unwrap(),
            (expected, false)
        );
        assert_eq!(
            file_hash_with_cache_status(&path).unwrap(),
            (expected, true)
        );
    }

    const STAMP: FileStamp = FileStamp {
        size: 10,
        modified: 1,
        changed: 2,
        identity: 3,
    };

    fn digest(hash: u64) -> CachedHash {
        CachedHash { stamp: STAMP, hash }
    }

    #[test]
    fn file_hash_cache_evicts_only_the_least_recently_used_path() {
        let mut cache = FileHashCache::new(2);
        let hot = Path::new("hot.mix");
        let cold = Path::new("cold.mix");
        let new = Path::new("new.mix");
        cache.remember(hot, digest(1));
        cache.remember(cold, digest(2));
        cache.remember(cold, digest(3));
        assert_eq!(cache.lookup(cold, STAMP), Some(3));
        assert_eq!(cache.lookup(hot, STAMP), Some(1));
        cache.remember(new, digest(4));
        assert_eq!(cache.lookup(cold, STAMP), None);
        assert_eq!(cache.lookup(hot, STAMP), Some(1));
        assert_eq!(cache.lookup(new, STAMP), Some(4));
    }

    #[test]
    fn linked_hashes_share_capacity_and_keep_the_source_hot() {
        let mut cache = FileHashCache::new(2);
        let source = Path::new("source.mix");
        let cold = Path::new("cold.mix");
        let link = Path::new("stage/source.mix");
        cache.remember(source, digest(1));
        cache.remember(cold, digest(2));
        cache.remember_link(Path::new("missing.mix"), link);
        assert_eq!(cache.lookup(link, STAMP), None);
        cache.remember_link(source, link);
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.lookup(cold, STAMP), None);
        assert_eq!(cache.lookup(link, STAMP), Some(1));
        assert_eq!(cache.lookup(source, STAMP), Some(1));
        cache.remember(cold, digest(2));
        assert_eq!(cache.lookup(link, STAMP), None);
        assert_eq!(cache.lookup(source, STAMP), Some(1));
    }

    #[test]
    fn publishing_staged_hashes_replaces_old_targets_and_preserves_relative_recency() {
        let mut cache = FileHashCache::new(4);
        let cold = Path::new("ready/cold.mix");
        let hot = Path::new("ready/sub/hot.mix");
        let other = Path::new("stage2/other.mix");
        cache.remember(hot, digest(0));
        cache.remember(other, digest(1));
        cache.remember(Path::new("stage/cold.mix"), digest(2));
        cache.remember(Path::new("stage/sub/hot.mix"), digest(3));
        cache.relocate(Path::new("stage"), Path::new("ready"));
        assert_eq!(cache.entries.len(), 3);
        assert_eq!(cache.lookup(Path::new("stage/cold.mix"), STAMP), None);
        assert_eq!(cache.lookup(Path::new("stage/sub/hot.mix"), STAMP), None);
        assert_eq!(cache.lookup(other, STAMP), Some(1));
        cache.remember(Path::new("a.mix"), digest(4));
        cache.remember(Path::new("b.mix"), digest(5));
        assert_eq!(cache.lookup(cold, STAMP), None);
        assert_eq!(cache.lookup(hot, STAMP), Some(3));
    }

    #[test]
    fn ini_files_do_not_displace_archives_and_changed_stamps_miss() {
        let mut cache = FileHashCache::new(1);
        let archive = Path::new("large.mix");
        let ini = Path::new("rulesmd.InI");
        cache.remember(archive, digest(1));
        cache.remember(ini, digest(2));
        assert_eq!(cache.lookup(ini, STAMP), None);
        assert_eq!(cache.lookup(archive, STAMP), Some(1));
        let changed = FileStamp {
            modified: 2,
            ..STAMP
        };
        assert_eq!(cache.lookup(archive, changed), None);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn unchanged_content_hashes_are_reused_and_same_size_edits_invalidate_them() {
        let root = std::env::temp_dir().join(format!(
            "yr-hash-cache-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("large.mix");
        std::fs::write(&path, vec![0x31; 1024 * 1024]).unwrap();
        let (first, hit) = file_hash_with_cache_status(&path).unwrap();
        assert!(!hit);
        assert_eq!(file_hash_with_cache_status(&path).unwrap(), (first, true));

        std::fs::write(&path, vec![0x72; 1024 * 1024]).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3)),
        )
        .unwrap();
        let (changed, hit) = file_hash_with_cache_status(&path).unwrap();
        assert!(!hit);
        assert_ne!(first, changed);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn same_theater_modifications_change_identity_and_unknown_schema_is_rejected() {
        let root = std::env::temp_dir().join(format!("yr-profile-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let rules = root.join("rulesmd.ini");
        std::fs::write(&rules, b"[General]\nX=1").unwrap();
        let a = Revision::scan(&root).unwrap();
        std::fs::write(&rules, b"[General]\nX=2").unwrap();
        let b = Revision::scan(&root).unwrap();
        assert_ne!(a.id(), b.id());
        assert!(b.check(Some(&a.id())).is_err());
        std::fs::write(root.join("out.map"), b"irrelevant").unwrap();
        assert_eq!(b, Revision::scan(&root).unwrap());
        std::fs::write(
            root.join("profile.json"),
            br#"{"version":1,"name":"unknown","schema":"phobos","game_dir":"."}"#,
        )
        .unwrap();
        assert!(Profile::read(&root.join("profile.json")).is_err());
        std::fs::remove_file(root.join("out.map")).unwrap();
        std::fs::remove_file(root.join("profile.json")).unwrap();
        std::fs::remove_file(rules).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn hard_link_staging_keeps_large_source_hashes_warm() {
        let root = std::env::temp_dir().join(format!(
            "yr-hash-link-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let source = root.join("source.mix");
        let target = root.join("target.mix");
        std::fs::write(&source, vec![0x5a; 1024 * 1024]).unwrap();
        file_hash_controlled(&source, &|| false).unwrap();
        std::fs::hard_link(&source, &target).unwrap();
        assert!(file_hash_with_cache_status(&source).unwrap().1);
        remember_linked_staged_file(&source, &target);
        assert!(file_hash_with_cache_status(&target).unwrap().1);
        std::fs::remove_dir_all(root).unwrap();
    }
}
