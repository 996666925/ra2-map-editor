//! Read-only P0 adapter. Format parsing and palette semantics belong to core.
use ra2_map_i18n::tr;

use crate::map_resources::MapResources;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use anyhow::{Context, Result, bail, ensure};

use serde::{Deserialize, Serialize};
use vera20k_core::assets::{asset_manager::AssetManager, shp_file::ShpFile, tmp_file::TmpFile};
use vera20k_core::map::theater::{self, TheaterData};
use vera20k_core::rules::ini_parser::IniFile;

pub fn open_manager(directory: &Path, resources: Option<&MapResources>) -> Result<AssetManager> {
    crate::resource_view::ResourceView::open(directory, resources, &|| false)?.manager()
}

/// Read through the engine's selected INI dialect and include traversal.
pub fn read_ini(
    manager: &AssetManager,
    name: &str,
) -> Result<vera20k_core::rules::ini_parser::IniFile> {
    use vera20k_core::rules::ini_parser::{
        IniFile,
        directives::{DirectiveOptions, process_directives},
    };
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(manager.ships_ares());
    let bytes = manager
        .get_ref(name)
        .with_context(|| tr!(assets.missing_name, name = name))?;
    let ini = IniFile::from_bytes(bytes)?;
    if manager.ships_ares() {
        let expanded = process_directives(
            ini,
            name,
            |file| Ok(manager.get_ref(file).map(<[u8]>::to_vec)),
            DirectiveOptions {
                strict: true,
                ..DirectiveOptions::production()
            },
        )
        .map_err(|error| anyhow::anyhow!("{}", error.message))?;
        Ok(expanded.ini)
    } else {
        Ok(ini)
    }
}

/// Read the selected ART root. Opted-in patches have already been composed
/// by the editor's resource view, like every other INI family.
pub fn read_art_ini(manager: &AssetManager) -> Result<vera20k_core::rules::ini_parser::IniFile> {
    read_ini(manager, manager.ini_roots().art())
}

/// Match the game's ART binding before any catalog or scenario consumes it.
/// The engine owns SHP/theater lookup and explicit Picture precedence.
pub(crate) fn art_registry(
    manager: &AssetManager,
    art: &vera20k_core::rules::ini_parser::IniFile,
    theater_ext: &str,
    theater_name: &str,
) -> vera20k_core::rules::art_data::ArtRegistry {
    let mut registry = vera20k_core::rules::art_data::ArtRegistry::from_ini(art);
    adopt_game_folder_pictures(manager, &mut registry, theater_ext, theater_name);
    registry
}

/// Flattened playtest resources must keep a separate base when ART adopts
/// game-folder pictures. Ask the same binding used by static previews.
pub fn needs_game_folder_picture_fallback(manager: &AssetManager, theater: &str) -> bool {
    let art =
        read_art_ini(manager).unwrap_or_else(|_| vera20k_core::rules::ini_parser::IniFile::empty());
    let mut registry = vera20k_core::rules::art_data::ArtRegistry::from_ini(&art);
    adopt_game_folder_pictures(
        manager,
        &mut registry,
        theater::theater_extension(theater).unwrap_or("tem"),
        theater,
    )
}

fn adopt_game_folder_pictures(
    manager: &AssetManager,
    registry: &mut vera20k_core::rules::art_data::ArtRegistry,
    theater_ext: &str,
    theater_name: &str,
) -> bool {
    use vera20k_core::rules::ini_parser::IniFile;
    if !uses_game_folder_pictures(manager) {
        return false;
    }
    let root = manager.ini_roots().art();
    let mut names = vec![root];
    if !root.eq_ignore_ascii_case("artmd.ini") {
        names.push("artmd.ini");
    }
    let mut adopted = false;
    for name in names {
        // Same first-candidate selection and 64 MiB bound as game loading.
        let Some((bytes, source)) = manager.base_asset_candidates(name, 64 << 20).next() else {
            continue;
        };
        match IniFile::from_bytes(bytes) {
            Ok(folder_art) => {
                adopted |= !registry
                    .adopt_game_folder_pictures(&folder_art, theater_ext, theater_name, |file| {
                        manager.contains(file)
                    })
                    .is_empty();
            }
            Err(error) => log::warn!("Game folder {name} from {source} does not read ({error})"),
        }
    }
    adopted
}

fn uses_game_folder_pictures(manager: &AssetManager) -> bool {
    manager.mod_selected() || !manager.ini_roots().art().eq_ignore_ascii_case("artmd.ini")
}

/// Apply the selected patch without following its Ares include directives.
/// Composition must also work when Ares is off, and an include of the standard
/// name may point back to the patch itself in the overlaid resource manager.
pub(crate) fn merge_ini_patch(
    base: &mut vera20k_core::rules::ini_parser::IniFile,
    manager: &AssetManager,
    source: &str,
) -> Result<()> {
    use vera20k_core::rules::ini_parser::IniFile;
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(manager.ships_ares());
    let bytes = manager
        .get_ref(source)
        .with_context(|| tr!(assets.missing_name, name = source))?;
    let patch = IniFile::from_bytes(bytes)?;
    let patch = IniFile::from_sections(
        patch
            .section_names()
            .into_iter()
            .filter(|name| !name.eq_ignore_ascii_case("#include"))
            .filter_map(|name| patch.section(name).cloned()),
    );
    base.merge(&patch);
    Ok(())
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetSelection {
    pub directory: PathBuf,
    pub tmp_name: String,
    pub sub_tile: usize,
    pub shp_name: String,
    pub frame: usize,
}

impl Default for AssetSelection {
    fn default() -> Self {
        Self {
            directory: PathBuf::new(),
            tmp_name: "clear01.tem".into(),
            sub_tile: 0,
            shp_name: "gi.shp".into(),
            frame: 0,
        }
    }
}

#[derive(Clone, Serialize)]
pub struct AssetInfo {
    pub name: String,
    pub source: String,
    pub palette: String,
    pub palette_source: String,
    pub index: usize,
    pub count: usize,
    pub offset: [i32; 2],
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
pub struct DecodedImage {
    /// Original palette indices; retained for exact 16..31 house remap.
    pub indices: Vec<u8>,
    /// Per-pixel encoded-color gain for GLB remap. GLB RGBA already has
    /// this gain baked in. Apply it to the replacement ramp color too.
    pub model_remap_gain: Option<Vec<f32>>,
    pub info: AssetInfo,
    pub rgba: Vec<u8>,
}

impl DecodedImage {
    pub fn remapped_rgba(&self, ramp: &[vera20k_core::assets::pal_file::Color; 16]) -> Vec<u8> {
        let mut rgba = self.rgba.clone();
        for (pixel, (rgba, &index)) in rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(&self.indices)
            .enumerate()
        {
            if (16..32).contains(&index) {
                let color = ramp[usize::from(index - 16)];
                let gain = self
                    .model_remap_gain
                    .as_ref()
                    .and_then(|values| values.get(pixel))
                    .copied()
                    .unwrap_or(1.);
                rgba[..3].copy_from_slice(
                    &[color.r, color.g, color.b]
                        .map(|c| (f32::from(c) * gain).clamp(0., 255.).round() as u8),
                );
            }
        }
        rgba
    }
}

pub struct PreviewAssets {
    pub tile: DecodedImage,
    pub sprite: DecodedImage,
    pub archive_count: usize,
    pub tileset_slots: usize,
}

pub struct Install {
    pub revision: std::sync::Arc<crate::profile::Revision>,
    base_revision: crate::profile::Revision,
    directory: PathBuf,
    resources: Option<MapResources>,
    pub(crate) view: Option<std::sync::Arc<crate::resource_view::ResourceView>>,
    pub manager: AssetManager,
    pub theater: TheaterData,
    pub theater_name: String,
    pub catalog: std::sync::Arc<crate::catalog::Catalog>,
    palette: std::sync::OnceLock<std::sync::Arc<crate::catalog::TerrainPalette>>,
    sprites: std::sync::Mutex<
        Option<(
            std::sync::Arc<crate::catalog::Catalog>,
            std::sync::Arc<crate::sprites::SpritePalette>,
        )>,
    >,
    scenario: std::sync::Mutex<Option<crate::scenario_cache::CachedScenario>>,
    mission_resources:
        std::sync::OnceLock<std::sync::Arc<crate::mission_resources::MissionResources>>,
    fixed_teams: std::sync::OnceLock<
        Result<std::sync::Arc<vera20k_core::rules::team_ai_ini::TeamAiIniRegistry>, String>,
    >,
}

impl Install {
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn from_probe_root(directory: &Path) -> Result<Self> {
        let mut manager = AssetManager::from_ini_probe_root(directory)
            .context(tr!(assets.cannot_open_combined_asset_directory))?;
        let theater = theater::load_theater(&mut manager, "TEMPERATE")
            .context(tr!(assets.combined_directory_missing_temperate_assets))?;
        let revision = crate::profile::Revision::scan(directory)?;
        Ok(Self {
            revision: std::sync::Arc::new(revision.clone()),
            base_revision: revision,
            directory: directory.to_owned(),
            resources: None,
            view: None,
            manager,
            theater,
            theater_name: "TEMPERATE".into(),
            catalog: Default::default(),
            palette: Default::default(),
            sprites: Default::default(),
            scenario: Default::default(),
            mission_resources: Default::default(),
            fixed_teams: Default::default(),
        })
    }

    pub fn open(directory: &Path) -> Result<Self> {
        Self::open_controlled(directory, &|| false)
    }
    pub fn open_controlled(directory: &Path, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        Self::open_with_resources(directory, None, cancelled)
    }
    pub fn open_with_resources(
        directory: &Path,
        resources: Option<MapResources>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::open_with_resource_view(directory, resources, None, None, cancelled)
    }

    /// Rebuild a map-specific resource view while reusing the already verified
    /// installation fingerprint. This is used when the map sidecar changes;
    /// it avoids rereading every stock archive before the new view is built.
    pub fn open_with_resources_from_revision(
        directory: &Path,
        resources: Option<MapResources>,
        base_revision: crate::profile::Revision,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::open_with_resource_view(directory, resources, Some(base_revision), None, cancelled)
    }

    fn open_with_resource_view(
        directory: &Path,
        resources: Option<MapResources>,
        base_revision: Option<crate::profile::Revision>,
        reuse: Option<&Self>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        ensure!(!cancelled(), "resource load cancelled");
        ensure!(
            directory.is_dir(),
            tr!(
                assets.game_directory_does_not_exist_path,
                path = directory.display()
            )
        );
        let view = std::sync::Arc::new(if let Some(base_revision) = base_revision {
            crate::resource_view::ResourceView::with_base_revision(
                directory,
                resources.as_ref(),
                base_revision,
                cancelled,
            )?
        } else {
            crate::resource_view::ResourceView::open(directory, resources.as_ref(), cancelled)?
        });
        let (manager, theater) = view.manager_and_theater("TEMPERATE").map_err(|error| {
            error.context(tr!(assets.cannot_load_temperate_check_temperatmd_ini))
        })?;
        ensure!(!cancelled(), "resource load cancelled");
        let reusable =
            reuse.filter(|old| catalog_inputs_equal(&old.manager, &manager, &old.theater_name));
        let catalog = if let Some(old) = reusable {
            old.catalog.clone()
        } else {
            crate::catalog::Catalog::load_with_art(&manager, &theater, None)?
        };
        Ok(Self {
            revision: std::sync::Arc::new(view.revision.clone()),
            base_revision: view.base_revision.clone(),
            directory: directory.to_owned(),
            resources,
            view: Some(view),
            manager,
            theater,
            theater_name: "TEMPERATE".into(),
            catalog,
            palette: Default::default(),
            sprites: Default::default(),
            scenario: Default::default(),
            mission_resources: Default::default(),
            fixed_teams: Default::default(),
        })
    }
    pub fn map_resources(&self) -> Option<&MapResources> {
        self.resources.as_ref()
    }
    pub fn base_revision(&self) -> &crate::profile::Revision {
        &self.base_revision
    }
    pub fn reconfigure_map_resources(
        &self,
        resources: Option<MapResources>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let base_revision = crate::profile::Revision::scan_controlled(&self.directory, cancelled)?;
        Self::open_with_resource_view(
            &self.directory,
            resources,
            Some(base_revision),
            Some(self),
            cancelled,
        )
    }
    /// Reconfigure only the map-local source selection. The caller already
    /// owns the current installation revision, so avoid rescanning the game
    /// directory; a full resource refresh remains available above when the
    /// installation itself may have changed.
    pub fn reconfigure_map_resources_reusing_base_revision(
        &self,
        resources: Option<MapResources>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::open_with_resource_view(
            &self.directory,
            resources,
            Some(self.base_revision.clone()),
            Some(self),
            cancelled,
        )
    }
    pub fn mission_resources(&self) -> std::sync::Arc<crate::mission_resources::MissionResources> {
        self.mission_resources
            .get_or_init(|| std::sync::Arc::new(crate::mission_resources::load(&self.manager)))
            .clone()
    }
    pub fn fixed_team_definitions(
        &self,
    ) -> Result<std::sync::Arc<vera20k_core::rules::team_ai_ini::TeamAiIniRegistry>, String> {
        self.fixed_teams
            .get_or_init(|| {
                vera20k_core::rules::team_ai_ini::TeamAiIniRegistry::load_retail(
                    &self.manager,
                    &vera20k_core::rules::ini_parser::IniFile::empty(),
                    vera20k_core::rules::rule_policy::RulePolicy::stock_campaign(),
                )
                .map(std::sync::Arc::new)
            })
            .clone()
    }
    pub fn terrain_palette(&self) -> std::sync::Arc<crate::catalog::TerrainPalette> {
        self.palette
            .get_or_init(|| {
                std::sync::Arc::new(self.catalog.terrain_palette(&self.manager, &self.theater))
            })
            .clone()
    }
    pub fn activate_theater(&mut self, name: &str) -> Result<()> {
        self.activate_map_theater(name, false)
    }
    pub fn activate_scenario_theater(
        &mut self,
        map: &vera20k_core::map::map_file::MapFile,
    ) -> Result<()> {
        let name = &map.header.theater;
        self.activate_map_theater(name, theater::map_requests_bundled_ice(name, &map.ini))
    }
    fn activate_map_theater(&mut self, name: &str, bundled_ice: bool) -> Result<()> {
        if self.theater_name.eq_ignore_ascii_case(name)
            && self.theater.uses_bundled_ice() == bundled_ice
        {
            return Ok(());
        }
        let (manager, theater) = if let Some(view) = &self.view {
            view.manager_and_map_theater(name, bundled_ice)?
        } else {
            let mut manager = open_manager(&self.directory, self.resources.as_ref())?;
            let theater =
                theater::load_theater_with_bundled_ice(&mut manager, name, bundled_ice, false)?
                    .with_context(|| tr!(assets.cannot_load_theater, theater = name))?;
            (manager, theater)
        };
        self.catalog = crate::catalog::Catalog::load_with_art(&manager, &theater, None)?;
        self.manager = manager;
        self.fixed_teams = Default::default();
        self.mission_resources.take();
        self.theater = theater;
        self.theater_name = name.to_ascii_uppercase();
        self.palette.take();
        self.sprites = Default::default();
        self.scenario = Default::default();
        Ok(())
    }
    pub fn sprite_palette(
        &self,
        catalog: &std::sync::Arc<crate::catalog::Catalog>,
    ) -> std::sync::Arc<crate::sprites::SpritePalette> {
        self.sprite_palette_controlled(catalog, &|| false)
            .expect("uncancelled sprite preparation")
    }

    pub fn sprite_palette_controlled(
        &self,
        catalog: &std::sync::Arc<crate::catalog::Catalog>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<std::sync::Arc<crate::sprites::SpritePalette>> {
        self.prepare_sprite_palette(catalog, None, cancelled)
    }

    /// Finish a map palette without decoding its already prepared art again.
    /// A palette from another scenario/resource view is never used as a seed.
    pub fn complete_sprite_palette_controlled(
        &self,
        catalog: &std::sync::Arc<crate::catalog::Catalog>,
        previous: &crate::sprites::SpritePalette,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<std::sync::Arc<crate::sprites::SpritePalette>> {
        let previous = previous.context.as_ref().and_then(|(base, scenario)| {
            (*base == std::sync::Arc::as_ptr(&self.catalog) as usize
                && *scenario == std::sync::Arc::as_ptr(catalog) as usize)
                .then_some(previous)
        });
        self.prepare_sprite_palette(catalog, previous, cancelled)
    }

    fn prepare_sprite_palette(
        &self,
        catalog: &std::sync::Arc<crate::catalog::Catalog>,
        previous: Option<&crate::sprites::SpritePalette>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<std::sync::Arc<crate::sprites::SpritePalette>> {
        ensure!(!cancelled(), "operation cancelled");
        if let Some((_key, sprites)) = self
            .sprites
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(key, _)| std::sync::Arc::ptr_eq(key, catalog))
        {
            return Ok(sprites.clone());
        }
        let mut sprites = if let Some(previous) = previous {
            crate::sprites::SpritePalette::complete_controlled(self, catalog, previous, cancelled)?
        } else {
            crate::sprites::SpritePalette::load_controlled(self, catalog, cancelled)?
        };
        sprites.context = Some((
            std::sync::Arc::as_ptr(&self.catalog) as usize,
            std::sync::Arc::as_ptr(catalog) as usize,
        ));
        let sprites = std::sync::Arc::new(sprites);
        ensure!(!cancelled(), "operation cancelled");
        *self.sprites.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((catalog.clone(), sprites.clone()));
        Ok(sprites)
    }

    pub fn map_sprite_palette_controlled(
        &self,
        catalog: &std::sync::Arc<crate::catalog::Catalog>,
        plan: &crate::sprites::SpritePlan,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<std::sync::Arc<crate::sprites::SpritePalette>> {
        self.map_sprite_palette_seeded_controlled(catalog, plan, None, cancelled)
    }

    pub fn map_sprite_palette_seeded_controlled(
        &self,
        catalog: &std::sync::Arc<crate::catalog::Catalog>,
        plan: &crate::sprites::SpritePlan,
        previous: Option<&std::sync::Arc<crate::sprites::SpritePalette>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<std::sync::Arc<crate::sprites::SpritePalette>> {
        ensure!(!cancelled(), "operation cancelled");
        let previous = previous.filter(|previous| {
            previous.context.is_some_and(|(base, scenario)| {
                base == std::sync::Arc::as_ptr(&self.catalog) as usize
                    && scenario == std::sync::Arc::as_ptr(catalog) as usize
            })
        });
        if let Some(previous) = previous.filter(|previous| previous.complete) {
            return Ok(previous.clone());
        }
        if let Some((_key, sprites)) = self
            .sprites
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .filter(|(key, _)| std::sync::Arc::ptr_eq(key, catalog))
        {
            return Ok(sprites.clone());
        }
        let mut sprites = crate::sprites::SpritePalette::load_for_map_controlled(
            self,
            catalog,
            plan,
            previous.map(std::sync::Arc::as_ref),
            cancelled,
        )?;
        sprites.context = Some((
            std::sync::Arc::as_ptr(&self.catalog) as usize,
            std::sync::Arc::as_ptr(catalog) as usize,
        ));
        Ok(std::sync::Arc::new(sprites))
    }

    pub fn scenario_catalog_controlled(
        &self,
        name: &str,
        ini: &IniFile,
        cancelled: &dyn Fn() -> bool,
        build: impl FnOnce() -> Result<crate::scenario_cache::ScenarioCatalog>,
    ) -> Result<(crate::scenario_cache::ScenarioCatalog, bool)> {
        ensure!(!cancelled(), "operation cancelled");
        if let Some(cached) = self
            .scenario
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            && cached.matches(name, ini)
        {
            return Ok((cached.value.clone(), true));
        }
        let value = build()?;
        ensure!(!cancelled(), "operation cancelled");
        *self.scenario.lock().unwrap_or_else(|e| e.into_inner()) = Some(
            crate::scenario_cache::CachedScenario::new(name, ini, value.clone()),
        );
        Ok((value, false))
    }

    fn decode(&self, selection: &AssetSelection) -> Result<PreviewAssets> {
        let tmp_name = selection.tmp_name.trim();
        let shp_name = selection.shp_name.trim();
        ensure!(
            !tmp_name.is_empty() && !shp_name.is_empty(),
            tr!(assets.enter_tmp_shp_filenames)
        );
        let (tmp_bytes, tmp_source) = self
            .manager
            .get_with_source_ref(tmp_name)
            .with_context(|| tr!(assets.tile_not_found_tmp_name, tmp_name = tmp_name))?;
        let tmp = TmpFile::from_bytes(tmp_bytes)
            .with_context(|| tr!(assets.parse_failed, name = tmp_name))?;
        let tile = tmp
            .tiles
            .get(selection.sub_tile)
            .and_then(Option::as_ref)
            .with_context(|| {
                tr!(
                    assets.subtile_index_tmp_name_missing_empty,
                    tmp_name = tmp_name,
                    index = selection.sub_tile,
                    count = tmp.tiles.len()
                )
            })?;
        let tile_rgba = tmp.tile_to_rgba(selection.sub_tile, &self.theater.iso_palette)?;
        let (shp_bytes, shp_source) = self
            .manager
            .get_with_source_ref(shp_name)
            .with_context(|| tr!(assets.sprite_not_found_shp_name, shp_name = shp_name))?;
        let shp = ShpFile::from_bytes(shp_bytes)
            .with_context(|| tr!(assets.parse_failed, name = shp_name))?;
        let frame = shp.frames.get(selection.frame).with_context(|| {
            tr!(
                assets.frame_index_shp_name_out_range,
                shp_name = shp_name,
                index = selection.frame,
                count = shp.frames.len()
            )
        })?;
        let sprite_rgba = shp.frame_to_rgba(selection.frame, &self.theater.unit_palette)?;
        let palette_source = |name: &str| -> Result<String> {
            self.manager
                .resolve_ref(name)
                .map(|r| r.source_archive.to_owned())
                .with_context(|| tr!(common.palette_not_found_name, name = name))
        };
        Ok(PreviewAssets {
            tile: DecodedImage {
                model_remap_gain: None,
                indices: Vec::new(),
                info: AssetInfo {
                    name: tmp_name.into(),
                    source: tmp_source.into(),
                    palette: "isotem.pal".into(),
                    palette_source: palette_source("isotem.pal")?,
                    index: selection.sub_tile,
                    count: tmp.tiles.len(),
                    offset: [tile.offset_x, tile.offset_y],
                    width: tile.pixel_width,
                    height: tile.pixel_height,
                },
                rgba: tile_rgba,
            },
            sprite: DecodedImage {
                model_remap_gain: None,
                indices: Vec::new(),
                info: AssetInfo {
                    name: shp_name.into(),
                    source: shp_source.into(),
                    palette: "unittem.pal".into(),
                    palette_source: palette_source("unittem.pal")?,
                    index: selection.frame,
                    count: shp.frames.len(),
                    offset: [i32::from(frame.frame_x), i32::from(frame.frame_y)],
                    width: u32::from(frame.frame_width),
                    height: u32::from(frame.frame_height),
                },
                rgba: sprite_rgba,
            },
            archive_count: self.manager.registered_archive_names().len(),
            tileset_slots: self.theater.lookup.len(),
        })
    }
}

fn catalog_inputs_equal(old: &AssetManager, new: &AssetManager, theater_name: &str) -> bool {
    if old.ini_roots() != new.ini_roots()
        || old.ships_ares() != new.ships_ares()
        || old.ares_setting() != new.ares_setting()
        || old.npatch_setting() != new.npatch_setting()
        || old.kratos_setting() != new.kratos_setting()
        || old.phobos_setting() != new.phobos_setting()
    {
        return false;
    }
    // Picture adoption also depends on the base ART and which SHPs/pictures
    // exist in the selected sources. Equal overlaid INIs alone cannot prove
    // that a catalog remains valid after switching a mod/resource directory.
    if uses_game_folder_pictures(old) || uses_game_folder_pictures(new) {
        return false;
    }
    let names = [
        old.ini_roots().rules(),
        old.ini_roots().art(),
        old.ini_roots().ai(),
        old.ini_roots().sound(),
        old.ini_roots().eva(),
        "ra2md.csf",
    ];
    let control = match theater_name.to_ascii_uppercase().as_str() {
        "TEMPERATE" => "temperat",
        "SNOW" => "snow",
        "URBAN" => "urban",
        "NEWURBAN" => "urbann",
        "DESERT" => "desert",
        "LUNAR" => "lunar",
        _ => return false,
    };
    let theater_ini = old.ini_roots().theater_ini(control);
    let palettes = match control {
        "temperat" => ["isotem.pal", "unittem.pal", "temperat.pal"],
        "snow" => ["isosno.pal", "unitsno.pal", "snow.pal"],
        "urban" => ["isourb.pal", "uniturb.pal", "urban.pal"],
        "urbann" => ["isoubn.pal", "unitubn.pal", "urbann.pal"],
        "desert" => ["isodes.pal", "unitdes.pal", "desert.pal"],
        _ => ["isolun.pal", "unitlun.pal", "lunar.pal"],
    };
    names
        .iter()
        .all(|name| old.get_ref(name) == new.get_ref(name))
        && old.get_ref(&theater_ini) == new.get_ref(&theater_ini)
        && palettes
            .iter()
            .all(|name| old.get_ref(name) == new.get_ref(name))
}

pub struct LoadResult {
    pub generation: u64,
    pub result: Result<PreviewAssets>,
}

/// A single worker owns the archive mappings. Only decoded images cross into UI.
pub struct AssetLoader {
    requests: Sender<(u64, AssetSelection, bool, ra2_map_i18n::Language)>,
    pub results: Receiver<LoadResult>,
}

impl AssetLoader {
    pub fn new(ctx: egui::Context) -> Result<Self> {
        let (requests, incoming) =
            mpsc::channel::<(u64, AssetSelection, bool, ra2_map_i18n::Language)>();
        let (outgoing, results) = mpsc::channel();
        std::thread::Builder::new()
            .name("asset-loader".into())
            .spawn(move || {
                let mut install: Option<Install> = None;
                while let Ok(mut request) = incoming.recv() {
                    // Superseded sliders/paths need no decoding or GPU upload.
                    for newer in incoming.try_iter() {
                        request = newer;
                    }
                    let (generation, selection, refresh, language) = request;
                    let _language = ra2_map_i18n::enter(language);
                    let result = (|| {
                        if refresh
                            || install
                                .as_ref()
                                .is_none_or(|i| i.directory != selection.directory)
                        {
                            // Drop the old mapping before opening a different installation.
                            install = None;
                            install = Some(Install::open(&selection.directory)?);
                        }
                        install
                            .as_ref()
                            .context(tr!(assets.asset_directory_not_loaded))?
                            .decode(&selection)
                    })();
                    if outgoing.send(LoadResult { generation, result }).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .context(tr!(assets.could_not_start_asset_loader))?;
        Ok(Self { requests, results })
    }

    pub fn request(&self, generation: u64, selection: AssetSelection, refresh: bool) -> Result<()> {
        if self
            .requests
            .send((
                generation,
                selection,
                refresh,
                ra2_map_i18n::selected_language(),
            ))
            .is_err()
        {
            bail!(tr!(assets.asset_loader_stopped));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
