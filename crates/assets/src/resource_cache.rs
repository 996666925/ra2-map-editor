//! Disposable editor-owned resource views. Check every payload's file stamp and
//! rehash it when it changed or its digest is not warm in this process.
use super::*;
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::sync::{
    Mutex, OnceLock,
    atomic::{AtomicU64, Ordering},
};

#[derive(Serialize, Deserialize)]
struct Entry {
    path: PathBuf,
    size: u64,
    hash: u64,
    stamp: crate::profile::FileStamp,
}
static BUILD: Mutex<()> = Mutex::new(());
static NEXT: AtomicU64 = AtomicU64::new(0);

// Bump when editor-side resource assembly changes its generated output. This
// version and the engine source affect only disposable caches, not compatibility.
// v14: include scenario files from explicitly mounted resource directories.
const RESOURCE_VIEW_VERSION: u32 = 14;

// Cargo generates this format. Ignore unrelated packages and keep the resolved
// engine commit so an engine upgrade cannot reuse old generated INI/TMP output.
fn parse_engine_source(lockfile: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Lockfile {
        package: Vec<Package>,
    }
    #[derive(Deserialize)]
    struct Package {
        name: String,
        #[serde(default)]
        version: String,
        source: Option<String>,
        #[serde(default)]
        dependencies: Vec<String>,
    }

    let lock: Lockfile = toml::from_str(lockfile).ok()?;
    const CORE: &str = "vera20k-core";
    // Cargo qualifies dependency names with a version and, when needed,
    // a source URL without the resolved commit.
    let dependency = lock
        .package
        .iter()
        .find(|pkg| pkg.name == env!("CARGO_PKG_NAME") && pkg.source.is_none())
        .and_then(|assets| {
            assets
                .dependencies
                .iter()
                .find(|dep| dep.split_whitespace().next() == Some(CORE))
        });
    let mut sources = lock
        .package
        .iter()
        .filter(|pkg| pkg.name == CORE)
        .filter_map(|pkg| {
            let source = pkg.source.as_deref()?;
            let (url, rev) = source.rsplit_once('#')?;
            if !url.starts_with("git+") || rev.is_empty() {
                return None;
            }
            if let Some(dep) = dependency
                && dep != CORE
                && dep != &format!("{CORE} {}", pkg.version)
                && dep != &format!("{CORE} {} ({url})", pkg.version)
            {
                return None;
            }
            Some(source)
        });
    let source = sources.next()?;
    sources.next().is_none().then(|| source.to_owned())
}

fn engine_source() -> &'static str {
    static SOURCE: OnceLock<String> = OnceLock::new();
    SOURCE.get_or_init(|| {
        parse_engine_source(include_str!("../../../Cargo.lock"))
            .expect("Cargo.lock must pin vera20k-core to a Git source")
    })
}

fn cache_key(view: &ResourceView, theater: &str, engine: &str, version: u32) -> String {
    let identity = format!(
        "editor-view-v{version}:{engine}:{}:{:?}:{:?}:{:?}:{theater}",
        view.revision.id(),
        view.directory,
        view.paths,
        view.ares
    );
    format!("{:016x}", crate::profile::hash(identity.as_bytes()))
}
pub(super) fn materialize(
    view: &ResourceView,
    theater: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<PathBuf> {
    let _lock = BUILD.lock().unwrap_or_else(|e| e.into_inner());
    ensure!(!cancelled(), "resource load cancelled");
    // An isolated preview's parent owns and cleans this directory after killing
    // and reaping the child. Never fall back to a shared/source cache on failure:
    // forced termination must not leave partially built resources there.
    if let Some(cache) = std::env::var_os("RA2_EDITOR_PREVIEW_WORKER_CACHE") {
        let cache = private_worker_cache(view, &PathBuf::from(cache))?;
        return materialize_in(view, theater, cancelled, cache);
    }
    let cache = cache_directory(view);
    if fs::create_dir_all(&cache).is_err() {
        let fallback = std::env::temp_dir().join("ra2-map-editor-resource-views-v8");
        fs::create_dir_all(&fallback)?;
        return materialize_in(view, theater, cancelled, fallback);
    }
    materialize_in(view, theater, cancelled, cache)
}

fn private_worker_cache(view: &ResourceView, cache: &Path) -> Result<PathBuf> {
    ensure!(cache.is_absolute(), "Preview worker cache must be absolute");
    let cache = cache
        .canonicalize()
        .context("Resolve private preview cache")?;
    ensure!(cache.is_dir(), "Preview worker cache is not a directory");
    ensure!(
        !cache.starts_with(&view.directory)
            && view
                .paths
                .directories()
                .all(|(_, path)| !cache.starts_with(path)),
        "Preview worker cache cannot be inside source resources"
    );
    Ok(cache)
}

fn materialize_in(
    view: &ResourceView,
    theater: &str,
    cancelled: &dyn Fn() -> bool,
    cache: PathBuf,
) -> Result<PathBuf> {
    let root = cache.join(cache_key(
        view,
        theater,
        engine_source(),
        RESOURCE_VIEW_VERSION,
    ));
    if valid(&root, cancelled)? {
        return Ok(root);
    }
    let tag = format!(
        "{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let staging = cache.join(format!(".building-{tag}"));
    fs::create_dir(&staging)?;
    let result = (|| -> Result<PathBuf> {
        view.build(&staging, theater, cancelled)?;
        ensure!(
            Revision::scan_with_resources_from_base(
                &view.directory,
                Some(&view.config),
                view.base_revision.clone(),
                cancelled,
            )? == view.revision,
            tr!(assets.resources_changed_during_assembly_refresh)
        );
        fs::write(
            staging.join(".complete"),
            serde_json::to_vec(&manifest(&staging, cancelled)?)?,
        )?;
        if root.exists() {
            if valid(&root, cancelled)? {
                fs::remove_dir_all(&staging)?;
                return Ok(root.clone());
            }
            let retired = cache.join(format!(".retired-{tag}"));
            match fs::rename(&root, &retired) {
                Ok(()) => {
                    let _ = fs::remove_dir_all(retired);
                }
                // Another live engine may retain an invalidated view on Windows.
                // Publish this complete independent view rather than deleting its files.
                Err(_) => {
                    let ready = cache.join(format!(".ready-{tag}"));
                    fs::rename(&staging, &ready)?;
                    crate::profile::relocate_staged_hashes(&staging, &ready);
                    return Ok(ready);
                }
            }
        }
        match fs::rename(&staging, &root) {
            Ok(()) => {
                crate::profile::relocate_staged_hashes(&staging, &root);
                Ok(root.clone())
            }
            Err(_) if valid(&root, cancelled)? => {
                fs::remove_dir_all(&staging)?;
                Ok(root.clone())
            }
            Err(e) => Err(e.into()),
        }
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    if let Ok(current) = &result {
        prune(&cache, current);
    }
    result
}

fn cache_directory(view: &ResourceView) -> PathBuf {
    let excluded = view
        .paths
        .directories()
        .map(|(_, path)| path.as_path())
        .chain(std::iter::once(view.directory.as_path()))
        .collect::<Vec<_>>();
    let sources = view
        .paths
        .directories()
        .map(|(_, path)| path.as_path())
        .chain(view.paths.mixes.iter().map(PathBuf::as_path));
    for source in sources {
        let mut parent = source.parent();
        while let Some(path) = parent {
            let candidate = path.join(".ra2-map-editor-resource-views-v8");
            if excluded.iter().all(|root| !candidate.starts_with(root)) {
                return candidate;
            }
            parent = path.parent();
        }
    }
    std::env::temp_dir().join("ra2-map-editor-resource-views-v8")
}
fn manifest(root: &Path, cancelled: &dyn Fn() -> bool) -> Result<Vec<Entry>> {
    let mut files = BTreeMap::new();
    collect_mounted_tree(
        root,
        Path::new(""),
        &mut files,
        true,
        &mut Vec::new(),
        cancelled,
    )?;
    files
        .into_iter()
        .map(|(name, path)| {
            ensure!(!cancelled(), "resource load cancelled");
            let (stamp, hash) = crate::profile::file_hash_with_stamp_controlled(&path, cancelled)?;
            Ok(Entry {
                path: name.into(),
                size: stamp.size,
                hash,
                stamp,
            })
        })
        .collect()
}
fn valid(root: &Path, cancelled: &dyn Fn() -> bool) -> Result<bool> {
    let check = || -> Result<bool> {
        let records: Vec<Entry> = serde_json::from_slice(&fs::read(root.join(".complete"))?)?;
        let mut files = BTreeMap::new();
        collect_mounted_tree(
            root,
            Path::new(""),
            &mut files,
            true,
            &mut Vec::new(),
            cancelled,
        )?;
        if files.len() != records.len() {
            return Ok(false);
        }
        for record in records {
            ensure!(!cancelled(), "resource load cancelled");
            if record.path.is_absolute()
                || record
                    .path
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
            {
                return Ok(false);
            }
            let Some(path) = files.get(&record.path.to_string_lossy().to_ascii_lowercase()) else {
                return Ok(false);
            };
            ensure!(!cancelled(), "resource load cancelled");
            let stamp = crate::profile::FileStamp::read(path)?;
            if stamp.size != record.size || stamp != record.stamp {
                return Ok(false);
            }
            let hash = crate::profile::cached_file_hash(path, stamp)
                .map(Ok)
                .unwrap_or_else(|| crate::profile::file_hash_controlled(path, cancelled));
            if hash? != record.hash {
                return Ok(false);
            }
        }
        Ok(true)
    };
    match check() {
        Ok(value) => Ok(value),
        Err(_) if cancelled() => anyhow::bail!("resource load cancelled"),
        Err(_) => Ok(false),
    }
}
fn prune(cache: &Path, current: &Path) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    let mut old = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let metadata = e.metadata().ok()?;
            if !metadata.is_dir()
                || e.path() == current
                || e.file_name().to_string_lossy().starts_with(".building")
            {
                return None;
            }
            Some((metadata.modified().ok()?, e.path()))
        })
        .collect::<Vec<_>>();
    old.sort_by_key(|entry| std::cmp::Reverse(entry.0));
    for (_, path) in old.into_iter().skip(24) {
        let Ok(file) = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(path.join(".lease"))
        else {
            continue;
        };
        if file.try_lock().is_ok() {
            // Keep the lock through removal so other processes cannot retire a live view.
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_worker_cache_is_existing_absolute_and_outside_sources() {
        let fixture = crate::test_support::Fixture::new();
        let outside = crate::test_support::Fixture::new();
        let view = ResourceView::open(&fixture.0, None, &|| false).unwrap();
        assert_eq!(
            private_worker_cache(&view, &outside.0).unwrap(),
            outside.0.canonicalize().unwrap()
        );
        assert!(private_worker_cache(&view, Path::new("relative-worker-cache")).is_err());
        assert!(private_worker_cache(&view, &outside.0.join("missing")).is_err());
        assert!(private_worker_cache(&view, &fixture.0).is_err());
        let nested = fixture.0.join("not-a-worker-cache");
        fs::create_dir(&nested).unwrap();
        assert!(private_worker_cache(&view, &nested).is_err());
        let file = outside.0.join("not-a-directory");
        fs::write(&file, b"file").unwrap();
        assert!(private_worker_cache(&view, &file).is_err());
    }

    #[test]
    fn engine_source_ignores_unrelated_packages_and_accepts_crlf() {
        let lock = "[[package]]\nname = \"other\"\nsource = \"registry+example\"\n\n[[package]]\nname = \"vera20k-core\"\nsource = \"git+engine?rev=abc#abc\"\n";
        assert_eq!(
            parse_engine_source(lock).as_deref(),
            Some("git+engine?rev=abc#abc")
        );
        assert_eq!(
            parse_engine_source(&lock.replace('\n', "\r\n")),
            parse_engine_source(lock)
        );
        assert_eq!(
            parse_engine_source(&lock.replace("other", "unrelated")),
            parse_engine_source(lock)
        );
        assert!(parse_engine_source("[[package]]\nname = \"vera20k-core\"\n").is_none());
        assert!(
            parse_engine_source(&lock.replace("git+engine?rev=abc#abc", "registry+example"))
                .is_none()
        );
        assert_eq!(
            Some(engine_source()),
            parse_engine_source(include_str!("../../../Cargo.lock")).as_deref()
        );
    }

    #[test]
    fn engine_source_uses_the_resolved_git_package_not_comments_or_other_tables() {
        let lock = r#"
            # [[package]]
            # name = "vera20k-core"
            [[package]]
            name = "other"
            [package.metadata]
            name = "vera20k-core"
            source = "git+unrelated#bad"
            [[package]]
            name = "vera20k-core"
            source = "registry+example"
            [[package]] # actual engine
            source='git+engine?branch=main#def' # resolved revision
            name = 'vera20k-core'
        "#;
        assert_eq!(
            parse_engine_source(lock).as_deref(),
            Some("git+engine?branch=main#def")
        );
        assert!(parse_engine_source(&lock.replace("#def", "")).is_none());
        assert!(parse_engine_source("[[package]").is_none());
    }

    #[test]
    fn engine_source_follows_the_assets_dependency_with_multiple_git_sources() {
        let lock = r#"
            [[package]]
            name = "vera20k-core"
            version = "0.5.0"
            source = "git+https://example.org/other#abc"
            [[package]]
            name = "vera20k-core"
            version = "0.5.0"
            source = "git+https://example.org/engine?branch=main#def"
            [[package]]
            name = "ra2-map-assets"
            dependencies = ["vera20k-core 0.5.0 (git+https://example.org/engine?branch=main)"]
        "#;
        assert_eq!(
            parse_engine_source(lock).as_deref(),
            Some("git+https://example.org/engine?branch=main#def")
        );
        let unqualified = lock.replace(" 0.5.0 (git+https://example.org/engine?branch=main)", "");
        assert!(parse_engine_source(&unqualified).is_none());
        let versioned = unqualified.replacen("0.5.0", "0.4.0", 1).replace(
            "dependencies = [\"vera20k-core\"]",
            "dependencies = [\"vera20k-core 0.5.0\"]",
        );
        assert_eq!(parse_engine_source(&versioned), parse_engine_source(lock));
    }

    #[test]
    fn processor_updates_invalidate_cache_without_invalidating_saved_revisions() {
        let fixture = crate::test_support::Fixture::new();
        let view = ResourceView::open(&fixture.0, None, &|| false).unwrap();
        let saved = serde_json::to_string(&view.revision).unwrap();
        let first = cache_key(
            &view,
            "TEMPERATE",
            "git+engine?rev=abc#abc",
            RESOURCE_VIEW_VERSION,
        );
        assert_ne!(
            first,
            cache_key(
                &view,
                "TEMPERATE",
                "git+engine?rev=def#def",
                RESOURCE_VIEW_VERSION
            )
        );
        assert_ne!(
            first,
            cache_key(
                &view,
                "TEMPERATE",
                "git+engine?rev=abc#abc",
                RESOURCE_VIEW_VERSION + 1
            )
        );
        assert_ne!(
            first,
            cache_key(
                &view,
                "SNOW",
                "git+engine?rev=abc#abc",
                RESOURCE_VIEW_VERSION
            )
        );

        let refreshed = Revision::scan(&fixture.0).unwrap();
        let restored: Revision = serde_json::from_str(&saved).unwrap();
        refreshed.check(Some(&restored.id())).unwrap();
        assert_eq!(
            first,
            cache_key(
                &view,
                "TEMPERATE",
                "git+engine?rev=abc#abc",
                RESOURCE_VIEW_VERSION
            )
        );
    }
}
