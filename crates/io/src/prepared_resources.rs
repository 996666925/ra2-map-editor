//! Exact resource sidecar command shared by GUI settings and Agent candidates.
use crate::editor_io::Stamp;
use anyhow::{Context, Result, ensure};
use ra2_map_assets::map_resources::MapResources;
use ra2_map_i18n::tr;
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone)]
pub struct PreparedResourceConfig {
    pub map: PathBuf,
    pub sidecar: PathBuf,
    pub resources: Option<MapResources>,
    pub bytes: Option<Vec<u8>>,
    map_stamp: Stamp,
    sidecar_stamp: Option<Stamp>,
    imported: Option<(PathBuf, Stamp)>,
}
impl PreparedResourceConfig {
    pub fn prepare(map: &Path, game: &Path, config: MapResources) -> Result<Self> {
        let map = map
            .canonicalize()
            .context(tr!(files.save_map_local_file_before_changing))?;
        let map_stamp = Stamp::file(&map)?.context(tr!(files.map_file_unavailable))?;
        let sidecar = MapResources::sidecar(&map);
        let sidecar_stamp = config_stamp(&sidecar)?;
        let config = config.for_map(&map)?;
        config.paths(game)?;
        let resources = (!config.is_empty()).then_some(config);
        let bytes = resources
            .as_ref()
            .map(|c| c.stored_bytes(&map))
            .transpose()?;
        let prepared = Self {
            map,
            sidecar,
            resources,
            bytes,
            map_stamp,
            sidecar_stamp,
            imported: None,
        };
        prepared.check()?;
        Ok(prepared)
    }
    pub fn import(map: &Path, game: &Path, source: &Path) -> Result<Self> {
        let source = source.canonicalize()?;
        let stamp =
            config_stamp(&source)?.context(tr!(files.imported_configuration_disappeared))?;
        let config = MapResources::import(&source)?;
        let mut prepared = Self::prepare(map, game, config)?;
        prepared.imported = Some((source, stamp));
        prepared.check()?;
        Ok(prepared)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            Stamp::file(&self.map)? == Some(self.map_stamp),
            tr!(files.map_file_changed_after_resource_preparation)
        );
        ensure!(
            config_stamp(&self.sidecar)? == self.sidecar_stamp,
            tr!(files.resource_sidecar_changed_after_preparation)
        );
        if let Some((path, stamp)) = &self.imported {
            ensure!(
                config_stamp(path)? == Some(*stamp),
                tr!(files.imported_resource_configuration_changed)
            );
        }
        Ok(())
    }
    /// Call after the exact scene and resource revision have been validated.
    pub fn apply(self) -> Result<Option<Stamp>> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        self.check()?;
        let Some(bytes) = &self.bytes else {
            if self.sidecar_stamp.is_some() {
                fs::remove_file(&self.sidecar)?;
            }
            return Ok(None);
        };
        let temp = self.sidecar.with_extension(format!(
            "resources-{}-{}.tmp",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        let result = (|| -> Result<Option<Stamp>> {
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            self.check()?;
            fs::rename(&temp, &self.sidecar)?;
            Ok(Some(Stamp::bytes(bytes)))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result.with_context(|| {
            tr!(
                files.publish_resource_configuration_path,
                path = self.sidecar.display()
            )
        })
    }
}
fn config_stamp(path: &Path) -> Result<Option<Stamp>> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 65536,
        tr!(files.resource_configuration_exceeds_64_kib)
    );
    Ok(Some(Stamp::bytes(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepared_sidecar_preserves_map_and_rejects_external_sidecar_map_and_import_changes() {
        let root = std::env::temp_dir().join(format!(
            "resource-command-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&root).unwrap();
        let map = root.join("test.map");
        fs::write(&map, b"map bytes stay exact").unwrap();
        let config = MapResources {
            phobos: ra2_map_assets::map_resources::ExtensionMode::Off,
            ..Default::default()
        };
        let prepared = PreparedResourceConfig::prepare(&map, &root, config.clone()).unwrap();
        assert!(!prepared.sidecar.exists());
        let exact = prepared.bytes.clone().unwrap();
        prepared.apply().unwrap();
        assert_eq!(fs::read(MapResources::sidecar(&map)).unwrap(), exact);
        assert_eq!(fs::read(&map).unwrap(), b"map bytes stay exact");
        let prepared = PreparedResourceConfig::prepare(&map, &root, Default::default()).unwrap();
        fs::write(MapResources::sidecar(&map), b"external sidecar").unwrap();
        assert!(prepared.apply().is_err());
        assert_eq!(
            fs::read(MapResources::sidecar(&map)).unwrap(),
            b"external sidecar"
        );
        let prepared = PreparedResourceConfig::prepare(&map, &root, config.clone()).unwrap();
        fs::write(&map, b"external map").unwrap();
        assert!(prepared.apply().is_err());
        let imported = root.join("import.json");
        config.write(&root.join("import")).unwrap();
        fs::rename(root.join("import.assets.json"), &imported).unwrap();
        let prepared = PreparedResourceConfig::import(&map, &root, &imported).unwrap();
        fs::write(&imported, b"{}").unwrap();
        assert!(prepared.apply().is_err());
        PreparedResourceConfig::prepare(&map, &root, Default::default())
            .unwrap()
            .apply()
            .unwrap();
        assert!(!MapResources::sidecar(&map).exists());
        fs::remove_dir_all(root).unwrap();
    }
}
