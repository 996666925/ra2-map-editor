use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub use crate::resource_config::{
    AresMode, ExtensionMode, INI_ENTRIES, PathBase, ResolvedPaths, ResourcePath,
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct MapResources {
    pub directories: Vec<ResourcePath>,
    pub archives: Vec<ResourcePath>,
    pub high_priority: Vec<ResourcePath>,
    pub low_priority: Vec<ResourcePath>,
    pub ini: std::collections::BTreeMap<String, String>,
    /// Per-root opt-in for merging over the corresponding game INI.
    pub incremental_ini: std::collections::BTreeSet<String>,
    pub ares: AresMode,
    pub npatch: ExtensionMode,
    pub kratos: ExtensionMode,
    pub phobos: ExtensionMode,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct MapResourcesData {
    directories: Vec<ResourcePath>,
    archives: Vec<ResourcePath>,
    high_priority: Vec<ResourcePath>,
    low_priority: Vec<ResourcePath>,
    ini: std::collections::BTreeMap<String, String>,
    incremental_ini: Option<std::collections::BTreeSet<String>>,
    ares: AresMode,
    npatch: ExtensionMode,
    kratos: ExtensionMode,
    phobos: ExtensionMode,
}

impl<'de> Deserialize<'de> for MapResources {
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let data = MapResourcesData::deserialize(deserializer)?;
        let incremental_ini = data.incremental_ini.unwrap_or_else(|| {
            data.ini
                .keys()
                .any(|key| key.eq_ignore_ascii_case("art"))
                .then(|| "art".to_owned())
                .into_iter()
                .collect()
        });
        Ok(Self {
            directories: data.directories,
            archives: data.archives,
            high_priority: data.high_priority,
            low_priority: data.low_priority,
            ini: data.ini,
            incremental_ini,
            ares: data.ares,
            npatch: data.npatch,
            kratos: data.kratos,
            phobos: data.phobos,
        })
    }
}

impl MapResources {
    /// Launch overrides; Auto preserves each extension's rules/map detection.
    pub fn extension_modes(&self) -> [(&'static str, ExtensionMode); 3] {
        [
            ("NPatch", self.npatch),
            ("Kratos", self.kratos),
            ("Phobos", self.phobos),
        ]
    }

    pub fn is_incremental_ini(&self, key: &str) -> bool {
        self.incremental_ini
            .iter()
            .any(|name| name.eq_ignore_ascii_case(key))
    }

    pub fn for_map(&self, map: &Path) -> Result<Self> {
        self.clone().resolved(map)
    }
    pub fn sidecar(map: &Path) -> PathBuf {
        let mut path = map.as_os_str().to_os_string();
        path.push(".assets.json");
        path.into()
    }

    pub fn read(map: &Path) -> Result<Option<Self>> {
        let sidecar = Self::sidecar(map);
        let file = match File::open(&sidecar) {
            Ok(file) => file,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(|| sidecar.display().to_string()),
        };
        Self::load(file, map).map(Some).with_context(|| {
            tr!(
                assets.reading_map_resource_settings_path,
                path = sidecar.display()
            )
        })
    }

    /// Relative map paths are anchored to the imported configuration file.
    pub fn import(path: &Path) -> Result<Self> {
        Self::load(File::open(path)?, path).with_context(|| {
            tr!(
                assets.importing_resource_settings_path,
                path = path.display()
            )
        })
    }

    fn load(file: File, anchor: &Path) -> Result<Self> {
        let mut bytes = Vec::new();
        file.take(65537).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() <= 65536,
            tr!(assets.resource_settings_file_exceeds_64_ki)
        );
        serde_json::from_slice::<Self>(&bytes)?.resolved(anchor)
    }

    fn resolved(mut self, map: &Path) -> Result<Self> {
        self.resolve_lists(map)?;

        Ok(self)
    }

    pub fn write(&self, map: &Path) -> Result<()> {
        Self::write_stored(map, &self.stored_bytes(map)?)
    }
    /// Write frozen sidecar bytes without resolving mutable resource paths again.
    pub fn write_stored(map: &Path, bytes: &[u8]) -> Result<()> {
        Self::validate_stored(bytes)?;
        let sidecar = Self::sidecar(map);
        let parent = sidecar
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let save = || -> std::io::Result<()> {
            let mut file =
                tempfile::Builder::new().make_in(parent, |path| File::create_new(path))?;
            file.write_all(bytes)?;
            file.as_file().sync_all()?;
            file.persist(&sidecar).map_err(|e| e.error)?;
            Ok(())
        };
        save().with_context(|| {
            tr!(
                assets.saving_map_resource_settings_path,
                path = sidecar.display()
            )
        })
    }

    /// Exact portable sidecar representation, shared by GUI and prepared publication.
    pub fn stored_bytes(&self, map: &Path) -> Result<Vec<u8>> {
        let mut resources = self.clone().resolved(map)?;
        resources.relativize_lists(map)?;
        let bytes = serde_json::to_vec_pretty(&resources)?;
        ensure!(
            bytes.len() <= 65536,
            tr!(assets.resource_settings_file_exceeds_64_ki)
        );
        Ok(bytes)
    }
    /// Frozen publication uses a resolved destination which may not exist yet.
    pub fn stored_bytes_for_parent(&self, parent: &Path) -> Result<Vec<u8>> {
        let mut resources = self.clone();
        resources.validate()?;
        resources.relativize_lists_to(parent)?;
        let bytes = serde_json::to_vec_pretty(&resources)?;
        Self::validate_stored(&bytes)?;
        Ok(bytes)
    }
    pub fn validate_stored(bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() <= 65536,
            tr!(assets.resource_settings_file_exceeds_64_ki)
        );
        serde_json::from_slice::<Self>(bytes)?.validate()
    }
    /// Serialize one map-local directory before its file command creates it.
    /// Every other resource path retains normal existence and schema validation.
    pub fn stored_bytes_with_pending_directory(
        &self,
        map: &Path,
        directory: &Path,
    ) -> Result<Vec<u8>> {
        let parent = map.parent().context("Map has no parent")?.canonicalize()?;
        ensure!(
            directory.is_absolute()
                && directory.starts_with(&parent)
                && directory != parent
                && !directory
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir)),
            "Pending resource directory must remain inside map directory"
        );
        let mut resources = self.clone();
        resources.validate()?;
        for item in resources
            .high_priority
            .iter_mut()
            .chain(&mut resources.directories)
            .chain(&mut resources.archives)
            .chain(&mut resources.low_priority)
        {
            if item.base == PathBase::Map && item.path != directory {
                item.path = parent.join(&item.path).canonicalize().with_context(|| {
                    tr!(assets.map_asset_not_found_path, path = item.path.display())
                })?;
            }
        }
        resources.relativize_lists(map)?;
        let bytes = serde_json::to_vec_pretty(&resources)?;
        ensure!(
            bytes.len() <= 65536,
            tr!(assets.resource_settings_file_exceeds_64_ki)
        );
        Ok(bytes)
    }

    pub fn remove(map: &Path) -> Result<()> {
        let sidecar = Self::sidecar(map);
        match fs::remove_file(&sidecar) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            result => result.with_context(|| {
                tr!(
                    assets.removing_map_resource_settings_path,
                    path = sidecar.display()
                )
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_sidecar_publication_keeps_destination_and_cleans_up() {
        let root = tempfile::tempdir().unwrap();
        let map = root.path().join("mission.map");
        let sidecar = MapResources::sidecar(&map);
        fs::create_dir(&sidecar).unwrap();
        let error = MapResources::write_stored(&map, b"{}").unwrap_err();
        assert!(error.to_string().contains("mission.map.assets.json"));
        assert!(sidecar.is_dir());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }

    #[test]
    fn legacy_art_ini_configuration_keeps_incremental_behavior() {
        let legacy: MapResources =
            serde_json::from_str(r#"{"ini":{"art":"custom-art.ini"}}"#).unwrap();
        assert!(legacy.is_incremental_ini("ART"));

        let explicit_full_file: MapResources =
            serde_json::from_str(r#"{"ini":{"art":"custom-art.ini"},"incremental_ini":[]}"#)
                .unwrap();
        assert!(!explicit_full_file.is_incremental_ini("art"));
    }

    #[test]
    fn relative_assets_are_scoped_to_the_selected_map() {
        let fixture = crate::test_support::Fixture::new();
        let map = fixture.0.join("mission.yrm");
        let other = fixture.0.join("other.yrm");
        let assets = fixture.0.join("地图素材");
        fs::create_dir(&assets).unwrap();
        fs::write(assets.join("extra.ini"), b"[CUSTOM]\nFoundation=1x1").unwrap();

        let mut config = MapResources {
            directories: vec![ResourcePath::map(assets.canonicalize().unwrap())],
            ini: [("art".into(), "extra.ini".into())].into(),
            incremental_ini: ["art".into()].into(),
            ..Default::default()
        };
        config.write(&map).unwrap();
        let stored: MapResources =
            serde_json::from_slice(&fs::read(MapResources::sidecar(&map)).unwrap()).unwrap();
        assert_eq!(stored.directories[0].path, Path::new("地图素材"));
        assert_eq!(MapResources::read(&map).unwrap(), Some(config.clone()));
        assert_eq!(MapResources::read(&other).unwrap(), None);

        config.ini.clear();
        config.incremental_ini.clear();
        config.write(&map).unwrap();
        assert_eq!(MapResources::read(&map).unwrap(), Some(config));
        MapResources::remove(&map).unwrap();
        assert_eq!(MapResources::read(&map).unwrap(), None);
    }
}
