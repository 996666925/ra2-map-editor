//! Explicit same-folder imports. The map's parent is never a resource mount.
use crate::{
    editor_io::Stamp, file_output::StagedFile, prepared_resources::PreparedResourceConfig,
};
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{
    assets::Install,
    map_asset_discovery::{AssetKind, Candidate, discover},
    map_resources::{AresMode, MapResources, ResourcePath},
    profile::Revision,
};
use ra2_map_document::document::Snapshot;
use ra2_map_i18n::tr;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    hash::{DefaultHasher, Hasher},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Clone, Debug)]
pub struct ImportFile {
    pub candidate: Candidate,
    /// Standard INI entry key and whether to merge over the installed entry.
    pub ini: Option<(String, bool)>,
}

/// Run on an IO worker. A successful return commits the resource sidecar, never
/// the map itself. The caller then refreshes the document's full resource view.
pub fn import(
    map: &Path,
    game: &Path,
    expected: Option<&MapResources>,
    files: &[ImportFile],
    ares: Option<AresMode>,
    snapshot: &Snapshot,
) -> Result<MapResources> {
    ensure!(!files.is_empty(), tr!(files.map_asset_import_invalid));
    // Discovery must see the original path to detect symlinks and junctions.
    let available = discover(map, game, expected, &|| false)?
        .candidates
        .into_iter()
        .map(|asset| (asset.path.clone(), asset))
        .collect::<BTreeMap<_, _>>();
    ensure!(!available.is_empty(), tr!(files.map_asset_import_changed));
    let map = map
        .canonicalize()
        .context(tr!(files.map_file_unavailable))?;
    ensure!(
        fs::metadata(&map)?.len() <= ra2_map_document::source::MAX_SOURCE_BYTES as u64,
        tr!(map.map_exceeds_32_mib)
    );
    let sidecar = MapResources::sidecar(&map);
    let stamp = Stamp::file(&map)?.context(tr!(files.map_file_unavailable))?;
    check_config(&map, expected)?;
    let original = Stamp::file(&sidecar)?;
    let mut config = expected.cloned().unwrap_or_default();
    if let Some(mode) = ares {
        config.ares = mode;
    }
    let mut names = BTreeSet::new();
    let mut loose = Vec::new();
    for file in files {
        let asset = &file.candidate;
        ensure!(
            available.get(&asset.path) == Some(asset) && asset.matches_source(),
            tr!(files.map_asset_import_changed)
        );
        let name = asset
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .context(tr!(files.map_asset_import_invalid))?;
        ensure!(
            names.insert(name.to_ascii_lowercase()),
            tr!(files.map_asset_import_invalid)
        );
        match (&asset.kind, &file.ini) {
            (AssetKind::Mix, None) => {
                config.archives.push(ResourcePath::map(&asset.path));
                continue;
            }
            (AssetKind::Loose, None) => {}
            (AssetKind::Ini(entry), Some((key, incremental)))
                if key.eq_ignore_ascii_case(entry) =>
            {
                config.ini.retain(|k, _| !k.eq_ignore_ascii_case(entry));
                config.ini.insert((*entry).to_owned(), name.to_owned());
                config
                    .incremental_ini
                    .retain(|k| !k.eq_ignore_ascii_case(entry));
                if *incremental {
                    config.incremental_ini.insert((*entry).to_owned());
                }
            }
            _ => anyhow::bail!(tr!(files.map_asset_import_invalid)),
        }
        loose.push(asset);
    }
    let mut copies = Copies::default();
    if !loose.is_empty() {
        copies.attach(&map, game, &mut config, &loose)?;
    }
    let prepared = PreparedResourceConfig::prepare(&map, game, config)?;
    ensure!(
        Stamp::file(&map)? == Some(stamp) && Stamp::file(&sidecar)? == original,
        tr!(files.map_asset_import_changed)
    );
    let config = prepared
        .resources
        .as_ref()
        .context(tr!(files.map_asset_import_invalid))?;
    // Copying under Game/Maps can change the base revision too. Build from
    // scratch, including the current unsaved map and its actual theater.
    let mut install = Install::open_with_resources(game, Some(config.clone()), &|| false)?;
    let scene = ra2_map_scene::map::load_scene_bytes_interactive_controlled(
        &mut install,
        &map.to_string_lossy(),
        map.display().to_string(),
        snapshot.bytes()?,
        Instant::now(),
        Default::default(),
        &|| false,
    )?;
    ensure!(
        scene.resolved_terrain().is_some(),
        tr!(model.resolved_terrain_unavailable)
    );
    ensure!(
        scene.source.reads_ares == snapshot.base.reads_ares,
        tr!(files.map_asset_import_ares)
    );
    ensure!(
        Revision::scan_with_resources(game, Some(config), &|| false)? == *scene.revision,
        tr!(files.resources_changed_refresh_map_try_again)
    );
    let config = config.clone();
    drop(scene);
    drop(install);
    check_config(&map, expected)?;
    copies.verify()?;
    ensure!(
        files.iter().all(|f| f.candidate.matches_source()),
        tr!(files.map_asset_import_changed)
    );
    prepared.apply()?;
    copies.committed = true;
    Ok(config)
}

fn check_config(map: &Path, expected: Option<&MapResources>) -> Result<()> {
    let sidecar = MapResources::sidecar(map);
    if sidecar.try_exists()? || sidecar.is_symlink() {
        ensure!(regular(&sidecar)?, tr!(files.import_path_regular_file));
    }
    ensure!(
        MapResources::read(map)?.as_ref() == expected,
        tr!(files.resource_sidecar_changed_after_preparation)
    );
    Ok(())
}

fn regular(path: &Path) -> Result<bool> {
    let metadata = fs::symlink_metadata(path)?;
    Ok(metadata.is_file() && !linked(&metadata))
}

fn linked(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
    }
    #[cfg(not(windows))]
    metadata.is_symlink()
}

/// Only files created by this import and still carrying our bytes are removed
/// on failure. Never roll back by deleting a directory tree.
#[derive(Default)]
struct Copies {
    folders: Vec<(PathBuf, bool)>,
    files: BTreeMap<PathBuf, CopyRecord>,
    mounting: bool,
    committed: bool,
}

struct CopyRecord {
    created: bool,
    size: u64,
    digest: u64,
}
impl CopyRecord {
    fn matches(&self, path: &Path) -> Result<bool> {
        Ok(regular(path)? && transfer(path, self.size, io::sink())? == self.digest)
    }
}

// Read fresh bytes even when the file metadata matches a cached resource.
// The rollback guard must fingerprint exactly what was written to staging.
fn transfer(path: &Path, size: u64, mut out: impl Write) -> Result<u64> {
    let mut input = fs::File::open(path)?;
    let mut hash = DefaultHasher::new();
    let mut buffer = [0; 65536];
    let mut remaining = size;
    while remaining > 0 {
        let count = remaining.min(buffer.len() as u64) as usize;
        input.read_exact(&mut buffer[..count])?;
        out.write_all(&buffer[..count])?;
        hash.write(&buffer[..count]);
        remaining -= count as u64;
    }
    ensure!(
        input.read(&mut buffer[..1])? == 0,
        tr!(files.map_asset_import_changed)
    );
    Ok(hash.finish())
}

impl Copies {
    fn attach(
        &mut self,
        map: &Path,
        game: &Path,
        config: &mut MapResources,
        loose: &[&Candidate],
    ) -> Result<()> {
        let mut name = map.as_os_str().to_owned();
        name.push(".assets");
        let assets = PathBuf::from(name);
        let local = assets.join("local");
        for folder in [&assets, &local] {
            let created = match fs::create_dir(folder) {
                Ok(()) => true,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => false,
                Err(e) => return Err(e.into()),
            };
            self.folders.push((folder.clone(), created));
            self.check_folders()?;
        }
        let local = local.canonicalize()?;
        let paths = config.paths(game)?;
        let selected = loose
            .iter()
            .map(|candidate| {
                candidate
                    .path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .to_ascii_lowercase()
            })
            .collect::<BTreeSet<_>>();
        // No silent priority changes. Earlier mounts would hide the selected
        // loose file, including a same-name INI chosen as an entry point.
        let mut mounted = false;
        for dir in paths.high.iter().chain(&paths.extra) {
            if dir == &local {
                mounted = true;
                break;
            }
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                ensure!(
                    !selected.contains(&entry.file_name().to_string_lossy().to_ascii_lowercase()),
                    tr!(
                        files.map_asset_import_conflict,
                        path = entry.path().display()
                    )
                );
            }
        }
        ensure!(
            !paths.low.contains(&local),
            tr!(files.map_asset_import_conflict, path = local.display())
        );
        self.mounting = !mounted;
        for asset in loose {
            self.check_folders()?;
            ensure!(asset.matches_source(), tr!(files.map_asset_import_changed));
            let target = local.join(asset.path.file_name().unwrap());
            let mut record = CopyRecord {
                size: asset.size,
                created: false,
                digest: 0,
            };
            if target.try_exists()? {
                record.digest = transfer(&asset.path, asset.size, io::sink())?;
                ensure!(
                    fs::symlink_metadata(&target)?.len() == asset.size
                        && record.matches(&target)?,
                    tr!(files.map_asset_import_conflict, path = target.display())
                );
                self.files.insert(target, record);
                continue;
            }
            let staged = StagedFile::write_with(&target, |out| {
                record.digest = transfer(&asset.path, asset.size, out)?;
                Ok(())
            })
            .with_context(|| tr!(files.map_asset_import_path, path = asset.path.display()))?;
            self.check_folders()?;
            staged.publish(false)?;
            record.created = true;
            self.files.insert(target, record);
        }
        self.verify()?;
        if !mounted {
            config.directories.push(ResourcePath::map(local));
        }
        Ok(())
    }
    fn check_folders(&self) -> Result<()> {
        for (dir, _) in &self.folders {
            let meta = fs::symlink_metadata(dir)?;
            ensure!(
                meta.is_dir() && !linked(&meta),
                tr!(files.map_assets_directory_escapes_map_directory)
            );
        }
        Ok(())
    }
    fn verify(&self) -> Result<()> {
        self.check_folders()?;
        // Re-attaching an unconfigured directory must not admit old files
        // that the user never selected for the current map.
        if let Some((local, _)) = self.folders.last() {
            for entry in fs::read_dir(local)? {
                let path = entry?.path();
                ensure!(
                    regular(&path)? && (!self.mounting || self.files.contains_key(&path)),
                    tr!(files.map_asset_import_local, path = path.display())
                );
            }
        }
        for (file, record) in &self.files {
            ensure!(record.matches(file)?, tr!(files.map_asset_import_changed));
        }
        Ok(())
    }
}
impl Drop for Copies {
    fn drop(&mut self) {
        if self.committed || self.check_folders().is_err() {
            return;
        }
        for (file, record) in &self.files {
            if record.created && record.matches(file).unwrap_or(false) {
                let _ = fs::remove_file(file);
            }
        }
        for (folder, created) in self.folders.iter().rev() {
            if *created {
                let _ = fs::remove_dir(folder);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_assets::test_support::Fixture;
    use ra2_map_document::{
        document::{Baseline, MapDocument},
        new_map::NewMapOptions,
    };

    fn save_map(root: &Path) -> (PathBuf, Snapshot) {
        let path = root.join("测试.yrm");
        let bytes = NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        fs::write(&path, &bytes).unwrap();
        let map = crate::editor_io::validate(&bytes).unwrap();
        let document =
            MapDocument::new(Baseline::parse_with_ares(bytes.into(), &map, false).unwrap());
        (path, document.snapshot())
    }
    fn select(map: &Path, game: &Path, names: &[&str]) -> Vec<ImportFile> {
        let config = MapResources::read(map).unwrap();
        let scan = discover(map, game, config.as_ref(), &|| false).unwrap();
        names
            .iter()
            .map(|name| {
                let candidate = scan
                    .candidates
                    .iter()
                    .find(|item| item.path.ends_with(name))
                    .unwrap()
                    .clone();
                let ini = match candidate.kind {
                    AssetKind::Ini(key) => Some((key.to_owned(), key == "art")),
                    _ => None,
                };
                ImportFile { candidate, ini }
            })
            .collect()
    }

    #[test]
    fn selected_files_only_keep_existing_sources_and_survive_reopening() {
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (map, snapshot) = save_map(dir);
        let before = fs::read(&map).unwrap();
        fs::create_dir(dir.join("previous")).unwrap();
        fs::write(game.0.join("artmd.ini"), b"[ORIGINAL]\nVoxel=yes\n").unwrap();
        fs::write(dir.join("ARTMD.INI"), b"[NEW]\nVoxel=no\n").unwrap();
        fs::write(dir.join("soundmd.ini"), b"[SoundList]\n").unwrap();
        fs::write(dir.join("unit.hva"), b"sample").unwrap();
        fs::write(dir.join("other.shp"), b"other map").unwrap();
        let mix = dir.join("extra.mix");
        fs::write(
            &mix,
            vera20k_core::assets::asset_manager::test_support::make_new_format_mix_bytes(
                "frommix.shp",
                b"extra",
            ),
        )
        .unwrap();
        let initial = MapResources {
            high_priority: vec![ResourcePath::map("previous")],
            kratos: AresMode::Off,
            ..Default::default()
        };
        initial.write(&map).unwrap();
        let expected = MapResources::read(&map).unwrap().unwrap();
        let files = select(
            &map,
            &game.0,
            &["unit.hva", "ARTMD.INI", "soundmd.ini", "extra.mix"],
        );
        let applied = import(
            &map,
            &game.0,
            Some(&expected),
            &files,
            Some(AresMode::Off),
            &snapshot,
        )
        .unwrap();
        assert_eq!(applied.high_priority, expected.high_priority);
        assert_eq!(applied.kratos, AresMode::Off);
        assert_eq!(applied.ares, AresMode::Off);
        assert_eq!(applied.ini["art"], "ARTMD.INI");
        assert!(applied.is_incremental_ini("art"));
        assert_eq!(applied.ini["sound"], "soundmd.ini");
        assert!(!applied.is_incremental_ini("sound"));
        assert_eq!(
            applied.archives,
            [ResourcePath::map(mix.canonicalize().unwrap())]
        );
        let local = dir.join("测试.yrm.assets/local");
        assert_eq!(
            applied.directories,
            [ResourcePath::map(local.canonicalize().unwrap())]
        );
        assert_eq!(fs::read_dir(&local).unwrap().count(), 3);
        assert_eq!(fs::read(&map).unwrap(), before);
        assert_eq!(MapResources::read(&map).unwrap().as_ref(), Some(&applied));
        let installed =
            Install::open_with_resources(&game.0, Some(applied.clone()), &|| false).unwrap();
        assert_eq!(installed.manager.get_ref("unit.hva"), Some(&b"sample"[..]));
        assert_eq!(
            installed.manager.get_ref("frommix.shp"),
            Some(&b"extra"[..])
        );
        assert_eq!(installed.manager.get_ref("other.shp"), None);
        let art = std::str::from_utf8(installed.manager.get_ref("artmd.ini").unwrap()).unwrap();
        assert!(art.contains("[ORIGINAL]") && art.contains("[NEW]"));
        fs::write(dir.join("other.shp"), b"unrelated edit").unwrap();
        fs::write(&map, b"changed map").unwrap();
        assert_eq!(
            *installed.revision,
            Revision::scan_with_resources(&game.0, Some(&applied), &|| false).unwrap()
        );
    }

    #[test]
    fn failures_roll_back_only_new_files_and_keep_the_sidecar() {
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (map, snapshot) = save_map(dir);
        fs::write(dir.join("first.shp"), b"first").unwrap();
        let files = select(&map, &game.0, &["first.shp"]);
        let installed = import(&map, &game.0, None, &files, None, &snapshot).unwrap();
        let saved = fs::read(MapResources::sidecar(&map)).unwrap();
        let local = dir.join("测试.yrm.assets/local");
        fs::write(dir.join("second.shp"), b"second").unwrap();
        fs::write(dir.join("broken.mix"), b"x").unwrap();
        let more = select(&map, &game.0, &["second.shp", "broken.mix"]);
        assert!(import(&map, &game.0, Some(&installed), &more, None, &snapshot).is_err());
        assert_eq!(fs::read(local.join("first.shp")).unwrap(), b"first");
        assert!(!local.join("second.shp").exists());
        fs::write(local.join("first.shp"), b"locally edited").unwrap();
        assert!(import(&map, &game.0, Some(&installed), &files, None, &snapshot).is_err());
        assert_eq!(
            fs::read(local.join("first.shp")).unwrap(),
            b"locally edited"
        );
        assert_eq!(fs::read(MapResources::sidecar(&map)).unwrap(), saved);
        let files = select(&map, &game.0, &["second.shp"]);
        let applied = import(&map, &game.0, Some(&installed), &files, None, &snapshot).unwrap();
        assert_eq!(applied, installed);
        assert_eq!(fs::read(local.join("second.shp")).unwrap(), b"second");
        assert_eq!(MapResources::read(&map).unwrap().as_ref(), Some(&applied));
    }

    #[test]
    fn changed_or_unselected_files_never_become_a_mount() {
        let game = Fixture::with_startup_archives();
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let (map, snapshot) = save_map(dir);
        fs::write(dir.join("unit.shp"), b"original").unwrap();
        let stale = select(&map, &game.0, &["unit.shp"]);
        fs::write(dir.join("unit.shp"), b"new").unwrap();
        assert!(import(&map, &game.0, None, &stale, None, &snapshot).is_err());
        assert!(!dir.join("测试.yrm.assets").exists());
        let files = select(&map, &game.0, &["unit.shp"]);
        fs::write(game.0.join("ares.mix"), [0; 10]).unwrap();
        assert!(import(&map, &game.0, None, &files, None, &snapshot).is_err());
        assert!(!dir.join("测试.yrm.assets").exists());
        let local = dir.join("测试.yrm.assets/local");
        fs::create_dir_all(&local).unwrap();
        fs::write(local.join("unrelated.txt"), b"private").unwrap();
        assert!(import(&map, &game.0, None, &files, Some(AresMode::Off), &snapshot).is_err());
        assert_eq!(fs::read_dir(&local).unwrap().count(), 1);
        assert!(!MapResources::sidecar(&map).exists());
    }

    #[test]
    fn mix_only_uses_a_relative_reference_and_does_not_make_a_folder() {
        let game = Fixture::with_startup_archives();
        let dir = game.0.join("Maps");
        fs::create_dir(&dir).unwrap();
        let (map, snapshot) = save_map(&dir);
        fs::write(dir.join("custom.mix"), [0; 10]).unwrap();
        let files = select(&map, &game.0, &["custom.mix"]);
        let config = import(&map, &game.0, None, &files, None, &snapshot).unwrap();
        assert!(config.directories.is_empty());
        assert!(!dir.join("测试.yrm.assets").exists());
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(MapResources::sidecar(&map)).unwrap()).unwrap();
        assert_eq!(json["archives"][0]["path"], "custom.mix");
        assert_eq!(json["archives"][0]["base"], "map");
    }

    #[test]
    fn under_game_maps_existing_content_is_never_overwritten() {
        let game = Fixture::with_startup_archives();
        let dir = game.0.join("Maps");
        fs::create_dir(&dir).unwrap();
        let (map, snapshot) = save_map(&dir);
        let local = dir.join("测试.yrm.assets/local");
        fs::create_dir_all(&local).unwrap();
        fs::write(dir.join("unit.shp"), b"source").unwrap();
        fs::write(local.join("unit.shp"), b"edited").unwrap();
        let files = select(&map, &game.0, &["unit.shp"]);
        assert!(import(&map, &game.0, None, &files, None, &snapshot).is_err());
        assert_eq!(fs::read(local.join("unit.shp")).unwrap(), b"edited");
        assert!(!MapResources::sidecar(&map).exists());
        fs::write(local.join("unit.shp"), b"source").unwrap();
        let applied = import(&map, &game.0, None, &files, None, &snapshot).unwrap();
        assert_eq!(MapResources::read(&map).unwrap().as_ref(), Some(&applied));
        assert_eq!(fs::read(local.join("unit.shp")).unwrap(), b"source");
    }
}
