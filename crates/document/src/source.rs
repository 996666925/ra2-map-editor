//! Original map bytes and metadata, independent of rendering and game resources.
use anyhow::{Context, Result, ensure};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use vera20k_core::map::map_file::{self, MapFile, MapHeader};

pub const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;

/// Explicit reload identity. Display names never determine where map bytes live.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum MapInput {
    Disk { path: PathBuf },
    Archive { name: String },
    Bundled { name: String },
}
impl MapInput {
    pub fn name(&self) -> String {
        match self {
            Self::Disk { path } => path.display().to_string(),
            Self::Archive { name } | Self::Bundled { name } => name.clone(),
        }
    }
    pub fn disk_path(&self) -> Option<&Path> {
        match self {
            Self::Disk { path } => Some(path),
            _ => None,
        }
    }
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::Disk { path } => ensure!(!path.as_os_str().is_empty(), "Map path is empty"),
            Self::Archive { name } | Self::Bundled { name } => {
                ensure!(
                    !name.is_empty()
                        && name != "."
                        && name != ".."
                        && !name.contains(['/', '\\', ':', '\0']),
                    "Archive or bundled map requires a single member name"
                );
            }
        }
        Ok(())
    }
}

/// Same launch default as the engine's INI reader; explicit resource loads
/// pass their manager's mode instead of depending on another worker's launch.
pub fn game_reads_ares() -> bool {
    vera20k_core::util::ares_launch::game_ships_ares()
}

#[derive(Clone)]
pub struct SourceMap {
    bytes: Arc<[u8]>,
    pub name: String,
    pub origin: String,
    pub input: Option<MapInput>,
    pub header: MapHeader,
    pub title: String,
    pub reads_ares: bool,
    pub bundled_ice: bool,
    pub edit_base: Result<Arc<crate::document::Baseline>, String>,
}
impl SourceMap {
    pub fn parse(name: String, origin: String, bytes: Vec<u8>) -> Result<(Self, MapFile)> {
        Self::parse_with_ares(name, origin, bytes, game_reads_ares())
    }
    pub fn parse_with_ares(
        name: String,
        origin: String,
        bytes: Vec<u8>,
        ares: bool,
    ) -> Result<(Self, MapFile)> {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(ares);
        ensure!(bytes.len() <= MAX_SOURCE_BYTES, "地图原文超过 32 MiB 上限");
        let map = map_file::load_from_bytes(bytes.clone()).context("地图解析失败")?;
        Self::from_parsed_map(name, origin, bytes, ares, map)
    }

    /// Parse a map with the engine's INI include/inheritance traversal while
    /// retaining the root file's physical bytes as the editable document.
    /// Included values affect the effective map view; physical records and
    /// packed map data still have to live in the root file to be editable.
    pub fn parse_with_assets(
        name: String,
        origin: String,
        bytes: Vec<u8>,
        ares: bool,
        assets: &vera20k_core::assets::asset_manager::AssetManager,
    ) -> Result<(Self, MapFile)> {
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(ares);
        ensure!(bytes.len() <= MAX_SOURCE_BYTES, "地图原文超过 32 MiB 上限");
        let physical = map_file::load_from_bytes(bytes.clone()).context("地图解析失败")?;
        let (expanded, _) = vera20k_core::rules::retail_sources::expand_ini_with_assets(
            assets,
            physical.ini,
            &name,
            vera20k_core::rules::ini_parser::directives::DirectiveOptions {
                strict: false,
                ..vera20k_core::rules::ini_parser::directives::DirectiveOptions::production()
            },
        )
        .map_err(anyhow::Error::msg)
        .context("地图 INI 指令展开失败")?;
        let map = MapFile::from_ini(expanded.ini).context("解析展开后的地图失败")?;
        Self::from_parsed_map(name, origin, bytes, ares, map)
    }

    fn from_parsed_map(
        name: String,
        origin: String,
        bytes: Vec<u8>,
        ares: bool,
        map: MapFile,
    ) -> Result<(Self, MapFile)> {
        let bytes: Arc<[u8]> = bytes.into();
        let edit_base = crate::document::Baseline::parse_with_ares(bytes.clone(), &map, ares)
            .map_err(|error| format!("{error:#}"));
        // New editor-authored names are UTF-8; keep legacy byte names on the
        // core's existing path when the original value is not valid UTF-8.
        let title = edit_base
            .as_ref()
            .ok()
            .and_then(|base| {
                let mut names = base.raw.lines.iter().enumerate().filter(|(_, line)| {
                    line.section == "Basic" && line.key.as_deref() == Some("Name")
                });
                let selected = if base.reads_ares {
                    names.next_back()
                } else {
                    names.next()
                };
                selected.and_then(|(i, _)| std::str::from_utf8(base.raw.value(i)).ok())
            })
            .map(|name| name.split(';').next().unwrap_or_default().trim().to_owned())
            .unwrap_or_else(|| map.basic.name.clone().unwrap_or_default());
        let source = Self {
            header: map.header.clone(),
            title,
            bytes,
            name,
            origin,
            input: None,
            reads_ares: ares,
            bundled_ice: vera20k_core::map::theater::map_requests_bundled_ice(
                &map.header.theater,
                &map.ini,
            ),
            edit_base,
        };
        Ok((source, map))
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
    pub fn shared_bytes(&self) -> Arc<[u8]> {
        self.bytes.clone()
    }
    /// P1 has no mutations; preserve encoding, comments, unknown sections and wrappers.
    /// create_new prevents accidental overwrite; the original is never truncated.
    pub fn export_new(&self, path: &Path) -> Result<()> {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .with_context(|| format!("无法创建副本（目标必须不存在）：{}", path.display()))?;
        file.write_all(&self.bytes)?;
        file.sync_all()?;
        Ok(())
    }
}
