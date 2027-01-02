//! Read-only authoring choices resolved from the active retail installation.
use std::{borrow::Cow, collections::BTreeMap, sync::Arc};
use vera20k_core::{
    assets::{asset_manager::AssetManager, csf_file::CsfFile, picture_file::PictureFrames},
    map::theater::{TheaterData, TileKey},
    rules::ini_parser::IniFile,
};
#[derive(Clone)]
pub struct TerrainBrush {
    pub key: TileKey,
    pub raw: i32,
    pub label: String,
}

#[derive(Default)]
pub struct TerrainPalette {
    pub supports_ice: bool,
    pub bundled_ice_sets: Option<[u16; 3]>,
    pub brushes: Vec<TerrainBrush>,
    pub images: std::collections::HashMap<TileKey, crate::assets::DecodedImage>,
    pub depths: std::collections::HashMap<TileKey, Vec<u8>>,
    /// Geometry is decoded on the resource worker, never while dragging a tool.
    pub templates: std::collections::HashMap<(u16, u8), TerrainTemplate>,
    pub tile_ids: Option<vera20k_core::map::rmg::TileIds>,
    /// Local terrain ID -> native orientation template. Only exact footprint matches.
    pub sketch_cliffs: std::collections::HashMap<u16, u16>,
    pub morphable: std::collections::HashSet<u16>,
    pub groups: std::collections::HashMap<u16, crate::terrain_library::TerrainGroup>,
    pub previews: std::collections::HashMap<(u16, u8), crate::assets::DecodedImage>,
    pub framework_images: std::collections::HashMap<TileKey, crate::assets::DecodedImage>,
    pub framework_previews: std::collections::HashMap<(u16, u8), crate::assets::DecodedImage>,
    pub framework_native: std::collections::HashSet<u16>,
    pub framework_heights: Vec<crate::assets::DecodedImage>,
    pub bridge_rim: Option<vera20k_core::map::bridge_rim_tiles::HighBridgeRimTiles>,
    pub raw_ids: std::collections::HashMap<i32, u16>,
    pub wood_bridge_rims: std::collections::HashMap<u16, WoodBridgeRim>,
}

#[derive(Clone)]
pub struct TilePicture {
    pub frames: Vec<Vec<u8>>,
    pub size: [u32; 2],
    pub scale: u32,
}

fn tile_picture_pixels(picture: &TilePicture, frame: usize, size: [u32; 2]) -> Option<Vec<u8>> {
    vera20k_core::assets::picture_file::shrunk_region(
        picture.frames.get(frame)?,
        picture.size,
        picture.scale,
        size,
    )
}

#[derive(Clone, Copy)]
pub struct WoodBridgeRim {
    pub axis: usize,
    pub anchor_subtile: Option<u8>,
    pub road_subtile: u8,
}

impl WoodBridgeRim {
    fn from_template(tmp: &vera20k_core::assets::tmp_file::TmpFile) -> Option<Self> {
        use vera20k_core::{
            rules::terrain_rules::{LandType, tmp_terrain_to_land_type},
            util::lepton::BRIDGE_DECK_HEIGHT_LEVELS,
        };
        let (axis, depth) = match (tmp.template_width, tmp.template_height) {
            (depth @ (2 | 3), 5) => (0, depth),
            (5, depth @ (2 | 3)) => (1, depth),
            _ => return None,
        };
        let subtile = |along, across| {
            if axis == 0 {
                across * tmp.template_width + along
            } else {
                along * tmp.template_width + across
            }
        };
        let tile = |along, across| tmp.tiles.get(subtile(along, across) as usize)?.as_ref();
        let deck = BRIDGE_DECK_HEIGHT_LEVELS as u8;
        // Match the pristine WoodBridgeSet footprint used by VERA20k on load.
        let raised_road = (0..2).all(|along| {
            (1..=3).all(|across| {
                tile(along, across).is_some_and(|tile| {
                    tile.has_damaged_data
                        && tile.height == deck
                        && tmp_terrain_to_land_type(tile.terrain_type) == LandType::Road
                })
            })
        });
        if !raised_road
            || (depth == 3
                && !tile(2, 2).is_some_and(|tile| tile.has_damaged_data && tile.height < deck))
        {
            return None;
        }
        Some(Self {
            axis,
            anchor_subtile: (depth == 3).then(|| subtile(2, 2) as u8),
            road_subtile: subtile(if depth == 3 { 1 } else { 0 }, 2) as u8,
        })
    }
}

#[derive(PartialEq, Eq)]
pub struct TerrainTemplate {
    pub width: u16,
    pub height: u16,
    pub cells: Vec<Option<TerrainSubtile>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct TerrainSubtile {
    pub height: u8,
    pub slope: u8,
    /// Raw TMP terrain byte, before conversion to the engine land type.
    pub terrain: u8,
}
#[derive(Clone)]
pub struct Catalog {
    /// Effective engine switch after installation and scenario overrides.
    pub phobos: bool,
    pub voxel_light: ra2_map_voxel::vxl_normals::VxlLight,
    pub wall_buildings: vera20k_core::rules::ruleset::GeneralBuildingTypes,
    pub ew_gate_types: Vec<String>,
    pub ns_gate_types: Vec<String>,
    pub radar: Arc<crate::radar::Palette>,
    /// Per-InfantryType retained banks projected by the production Rules owner.
    pub infantry_appearances: BTreeMap<String, crate::mission_resources::InfantryAppearance>,
    /// Rules-derived aircraft model and shadow inputs keyed by uppercase ID.
    pub vehicle_appearances: BTreeMap<String, crate::vehicle_appearance::VehicleAppearance>,
    pub aircraft_appearances: BTreeMap<String, crate::mission_resources::AircraftAppearance>,
    /// Completed-building appearance rules keyed by uppercase BuildingType ID.
    pub building_appearances: BTreeMap<String, crate::building_appearance::BuildingAppearance>,
    pub shp_vehicle_turrets:
        BTreeMap<String, vera20k_core::rules::animation_sequence::ShpVehicleTurret>,
    pub shp_vehicle_body_frames: BTreeMap<String, [Option<u16>; 256]>,
    pub alternate_theater_shps:
        BTreeMap<(&'static str, String), crate::mission_resources::TheaterShpAppearance>,
    pub water_images: BTreeMap<String, crate::mission_resources::WaterAppearance>,
    pub rules: IniFile,
    /// Names captured from installation rules before any map INI merge. Map
    /// [VariableNames] are local variables and must never certify global slots.
    pub installation_global_names: BTreeMap<u32, String>,
    pub production_inventory: Option<Arc<ra2_map_document::production_settings::Inventory>>,
    /// Active installation language table; shared by map-local catalog clones.
    strings: Option<Arc<CsfFile>>,
    /// Simplified display text cached on resource load, keyed by unchanged IDs.
    object_names: BTreeMap<String, String>,
    pub art: Arc<vera20k_core::rules::art_data::ArtRegistry>,
    pub object_types: BTreeMap<String, Vec<String>>,
    /// Mission reference families in registration order, separate from display labels.
    pub mission_registries: BTreeMap<String, Vec<String>>,
    /// Fixed root/LANG Countries projected by the engine process owner. Later
    /// map/mode countries append; their indices need a scenario projection.
    pub mission_country_indices: BTreeMap<String, i32>,
    pub mission_country_names: BTreeMap<String, String>,
    /// Fixed process Type arrays, including implicit allocations; display order is separate.
    pub mission_type_orders: BTreeMap<String, Vec<String>>,
    pub mission_vehicle_templates: BTreeMap<String, BTreeMap<String, String>>,
    pub overlays: Vec<String>,
    pub raw_tiles: BTreeMap<u16, i32>,
    pub defaults: Vec<TileKey>,
    pub ore: Option<u16>,
    pub gems: Option<u16>,
}
impl Default for Catalog {
    fn default() -> Self {
        Self {
            phobos: false,
            voxel_light: Default::default(),
            wall_buildings: Default::default(),
            ew_gate_types: Vec::new(),
            ns_gate_types: Vec::new(),
            radar: Default::default(),
            infantry_appearances: BTreeMap::new(),
            aircraft_appearances: BTreeMap::new(),
            vehicle_appearances: BTreeMap::new(),
            building_appearances: BTreeMap::new(),
            shp_vehicle_turrets: BTreeMap::new(),
            shp_vehicle_body_frames: BTreeMap::new(),
            alternate_theater_shps: BTreeMap::new(),
            water_images: BTreeMap::new(),
            rules: IniFile::empty(),
            installation_global_names: BTreeMap::new(),
            production_inventory: None,
            strings: None,
            object_names: BTreeMap::new(),
            art: Arc::new(vera20k_core::rules::art_data::ArtRegistry::from_ini(
                &IniFile::empty(),
            )),
            object_types: BTreeMap::new(),
            mission_registries: BTreeMap::new(),
            mission_country_indices: BTreeMap::new(),
            mission_country_names: BTreeMap::new(),
            mission_type_orders: BTreeMap::new(),
            mission_vehicle_templates: BTreeMap::new(),
            overlays: vec![],
            raw_tiles: BTreeMap::new(),
            defaults: vec![],
            ore: None,
            gems: None,
        }
    }
}
impl Catalog {
    /// The same scalar-versus-three-axis gate used by the engine renderer.
    pub fn turret_offset(&self, image: &str) -> [i32; 3] {
        self.art
            .get(image)
            .map_or([0; 3], |art| art.effective_turret_offset(self.phobos))
    }

    pub fn alternate_theater_shp(
        &self,
        section: &str,
        id: &str,
    ) -> Option<&crate::mission_resources::TheaterShpAppearance> {
        let section = match section {
            "Structures" => "Structures",
            "Units" => "Units",
            "Aircraft" => "Aircraft",
            _ => return None,
        };
        self.alternate_theater_shps
            .get(&(section, id.to_ascii_uppercase()))
    }

    pub fn vehicle_appearance(
        &self,
        id: &str,
    ) -> Option<&crate::vehicle_appearance::VehicleAppearance> {
        self.vehicle_appearances.get(&id.to_ascii_uppercase())
    }

    pub fn aircraft_appearance(
        &self,
        id: &str,
    ) -> Option<&crate::mission_resources::AircraftAppearance> {
        self.aircraft_appearances.get(&id.to_ascii_uppercase())
    }

    pub fn building_appearance(
        &self,
        id: &str,
    ) -> Option<&crate::building_appearance::BuildingAppearance> {
        self.building_appearances.get(&id.to_ascii_uppercase())
    }

    /// An ART Image redirect changes the SHP name only. The owning building
    /// keeps its Rules image section for BibShape, palette and attachments.
    pub(crate) fn building_art_image<'a>(&'a self, id: &'a str) -> &'a str {
        self.alternate_theater_shp("Structures", id)
            .map(|appearance| appearance.image.as_str())
            .or_else(|| self.rules.section(id)?.read_name("Image", 256))
            .unwrap_or(id)
    }

    pub(crate) fn infantry_appearance(
        &self,
        id: &str,
    ) -> Option<&crate::mission_resources::InfantryAppearance> {
        self.infantry_appearances.get(&id.to_ascii_uppercase())
    }

    pub fn infantry_image(&self, id: &str) -> Option<&str> {
        self.infantry_appearance(id)
            .map(|appearance| appearance.image.as_str())
    }

    /// First Ready image, resolved with the same signed native record and facing
    /// conversion as the game. Rules owns INI rereads; the editor only projects it.
    pub fn infantry_frame(&self, id: &str, facing: u8) -> Option<usize> {
        let record = self.infantry_appearance(id)?.sequences.infantry_action(0)?;
        crate::infantry_appearance::physical_shp_frame(record, facing, 0)
    }

    /// Resolve map-authored cargo IDs to the exact keys used by the sprite palette.
    pub fn loadout_unit(&self, id: &str) -> Option<(&'static str, &str)> {
        ["Infantry", "Units"].into_iter().find_map(|section| {
            self.object_types
                .get(section)?
                .iter()
                .find(|candidate| candidate.eq_ignore_ascii_case(id))
                .map(|canonical| (section, canonical.as_str()))
        })
    }

    /// Display names never replace the type IDs used by authoring operations.
    pub fn object_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.object_names
            .get(&id.to_ascii_uppercase())
            .map_or_else(|| self.raw_object_name(id), String::as_str)
    }

    /// Chinese authoring names use preferred terminology for recognized stock names.
    /// Custom names come from the loaded resources.
    pub fn object_name_zh<'a>(&'a self, id: &'a str) -> &'a str {
        let name = self.object_name(id);
        crate::chinese::stock_object_name(id, name).unwrap_or(name)
    }

    fn raw_object_name<'a>(&'a self, id: &'a str) -> &'a str {
        let canonical = self
            .object_types
            .values()
            .flatten()
            .chain(self.overlays.iter());
        let rules = self.rules.section(id).or_else(|| {
            canonical
                .into_iter()
                .find(|name| name.eq_ignore_ascii_case(id))
                .and_then(|name| self.rules.section(name))
        });
        self.localized_name(id, rules)
    }

    fn localized_name<'a>(
        &'a self,
        id: &'a str,
        rules: Option<&'a vera20k_core::rules::ini_parser::IniSection>,
    ) -> &'a str {
        rules
            .and_then(|rules| rules.read_name("UIName", 32))
            .and_then(|label| self.strings.as_ref()?.get(label))
            .filter(|name| !name.trim().is_empty())
            .or_else(|| {
                rules
                    .and_then(|rules| rules.read_name("Name", 256))
                    .filter(|name| !name.trim().is_empty())
            })
            .unwrap_or(id)
    }

    pub fn object_label<'a>(&'a self, id: &'a str) -> Cow<'a, str> {
        let name = self.object_name(id);
        if name == id {
            Cow::Borrowed(id)
        } else {
            Cow::Owned(format!("{name} · {id}"))
        }
    }

    /// Search translated names, original IDs and the rule's descriptive name.
    pub fn object_matches(&self, id: &str, filter: &str) -> bool {
        let filter = crate::chinese::simplified(filter).to_lowercase();
        filter.is_empty()
            || id.to_lowercase().contains(&filter)
            || self.object_name(id).to_lowercase().contains(&filter)
            || self
                .rules
                .section_or_empty(id)
                .read_name("Name", 256)
                .is_some_and(|name| name.to_lowercase().contains(&filter))
    }

    pub fn terrain_palette(&self, manager: &AssetManager, theater: &TheaterData) -> TerrainPalette {
        use vera20k_core::assets::tmp_file::TmpFile;
        use vera20k_core::map::rmg::{
            phases::shore::TileBlocks, theater_blocks::TheaterTileBlocks,
        };
        // Use the engine's signature-checked slopes for stock New Urban roads.
        // Limit the second decode to the two affected templates. Raw asset
        // inspection and any replacement art retain their own TMP metadata.
        let roads = theater.extension.eq_ignore_ascii_case("ubn").then(|| {
            TheaterTileBlocks::build(&theater.lookup, |name| {
                if name.eq_ignore_ascii_case("prslpe02.ubn")
                    || name.eq_ignore_ascii_case("prslpe04.ubn")
                {
                    manager.get_ref(name)
                } else {
                    None
                }
            })
        });
        let framework = crate::framework::Source::open(manager.ra2_dir(), theater);
        let mut palette = TerrainPalette {
            supports_ice: theater.ice_sets.is_some(),
            bundled_ice_sets: theater.ice_sets.filter(|_| theater.uses_bundled_ice()),
            framework_heights: crate::framework::height_tiles(
                framework
                    .as_ref()
                    .map_or_else(Vec::new, |source| source.heights(theater)),
            ),
            tile_ids: Some(vera20k_core::map::rmg::TileIds::resolve(theater)),
            groups: crate::terrain_library::groups(theater),
            bridge_rim: Some(theater.high_bridge_rim_tiles),
            raw_ids: self.raw_tiles.iter().map(|(&id, &raw)| (raw, id)).collect(),
            ..Default::default()
        };
        let wood_bridge_bounds = theater
            .wood_bridge_set
            .and_then(|set| theater.lookup.bounds().get(usize::from(set)));
        let mut picture_cache = std::collections::HashMap::new();
        for (&tile_id, &raw) in &self.raw_tiles {
            let ice_water = theater.ice_sets.is_some_and(|sets| {
                sets.iter().any(|&base| {
                    tile_id
                        .checked_sub(base)
                        .is_some_and(|offset| (17..64).contains(&offset))
                })
            });
            if theater.lookup.is_morphable(tile_id) {
                palette.morphable.insert(tile_id);
            }
            for variant in 0..theater.lookup.total_file_count(tile_id) {
                let Some(name) = theater.lookup.filename_for_variant(tile_id, variant) else {
                    continue;
                };
                let Some(bytes) = manager.get_ref(name) else {
                    continue;
                };
                let Ok(mut tmp) = TmpFile::from_bytes(bytes) else {
                    continue;
                };
                if variant == 0
                    && let Some(road) = roads
                        .as_ref()
                        .and_then(|roads| roads.block(i32::from(tile_id)))
                {
                    for (tile, sub) in tmp.tiles.iter_mut().zip(&road.subtiles) {
                        if let (Some(tile), Some(sub)) = (tile, sub) {
                            tile.ramp_type = sub.slope;
                        }
                    }
                }
                if variant == 0
                    && wood_bridge_bounds.is_some_and(|bounds| {
                        tile_id
                            .checked_sub(bounds.start)
                            .is_some_and(|offset| offset < bounds.count)
                    })
                    && let Some(rim) = WoodBridgeRim::from_template(&tmp)
                {
                    palette.wood_bridge_rims.insert(tile_id, rim);
                }
                let native = framework
                    .as_ref()
                    .and_then(|source| source.template(theater, tile_id, &tmp));
                let picture =
                    theater
                        .lookup
                        .picture_filename(tile_id, variant)
                        .and_then(|file| {
                            if !picture_cache.contains_key(&file) {
                                let decoded = vera20k_core::assets::picture_file::find_picture(
                                    &file,
                                    |name| manager.get_ref(name),
                                )
                                .and_then(|(found_name, bytes)| {
                                    let frames = PictureFrames::decode(bytes).ok()?;
                                    let max = tmp.tiles.iter().flatten().fold(
                                        [1u32, 1u32],
                                        |max, tile| {
                                            [
                                                max[0].max(tile.pixel_width),
                                                max[1].max(tile.pixel_height),
                                            ]
                                        },
                                    );
                                    let scale = frames.width / max[0];
                                    (scale > 0
                                        && scale <= 8
                                        && [frames.width, frames.height]
                                            == [max[0] * scale, max[1] * scale]
                                        && frames.frames.len() == tmp.tiles.len())
                                    .then_some((
                                        found_name.into_owned(),
                                        TilePicture {
                                            frames: frames.frames,
                                            size: [frames.width, frames.height],
                                            scale,
                                        },
                                    ))
                                });
                                if let Some((found_name, image)) = decoded {
                                    picture_cache.insert(file.clone(), image.clone());
                                    picture_cache.insert(found_name, image);
                                }
                            }
                            picture_cache.get(&file).cloned()
                        });
                if native.is_some() {
                    palette.framework_native.insert(tile_id);
                }
                // Map subtiles are bytes, so larger templates cannot be authored.
                if tmp.tiles.len() > 256 {
                    continue;
                }
                palette.templates.insert(
                    (tile_id, variant),
                    TerrainTemplate {
                        width: tmp.template_width as u16,
                        height: tmp.template_height as u16,
                        cells: tmp
                            .tiles
                            .iter()
                            .enumerate()
                            .map(|(sub, cell)| {
                                cell.as_ref().map(|cell| TerrainSubtile {
                                    height: cell.height,
                                    slope: cell.ramp_type,
                                    // Match resolved_terrain's Ice edge/open-water land patch
                                    // for tools and object ghosts that use provisional cells.
                                    terrain: if variant == 0 && sub == 0 && ice_water {
                                        9
                                    } else {
                                        cell.terrain_type
                                    },
                                })
                            })
                            .collect(),
                    },
                );
                for (index, tile) in tmp.tiles.iter().enumerate().take(256) {
                    let Some(tile) = tile else { continue };
                    let picture_pixels = picture.as_ref().and_then(|picture| {
                        let tile = tmp.tiles.get(index)?.as_ref()?;
                        tile_picture_pixels(picture, index, [tile.pixel_width, tile.pixel_height])
                    });
                    let used_picture = picture_pixels.is_some();
                    let Ok(rgba) = picture_pixels
                        .map(Ok)
                        .unwrap_or_else(|| tmp.tile_to_rgba(index, &theater.iso_palette))
                    else {
                        continue;
                    };
                    let key = TileKey {
                        tile_id,
                        sub_tile: index as u8,
                        variant,
                    };
                    palette.brushes.push(TerrainBrush {
                        key,
                        raw,
                        label: format!(
                            "{} · {name} · {tile_id}:{index} · v{variant}",
                            palette.groups.get(&tile_id).map_or("", |g| g.name.as_str())
                        ),
                    });
                    palette.depths.insert(key, tile.depth.clone());
                    palette.images.insert(
                        key,
                        crate::assets::DecodedImage {
                            model_remap_gain: None,
                            indices: if used_picture {
                                Vec::new()
                            } else {
                                tile.pixels.clone()
                            },
                            info: crate::assets::AssetInfo {
                                name: name.into(),
                                source: String::new(),
                                palette: format!("iso{}.pal", theater.extension),
                                palette_source: String::new(),
                                index,
                                count: tmp.tiles.len(),
                                offset: [tile.offset_x, tile.offset_y],
                                width: tile.pixel_width,
                                height: tile.pixel_height,
                            },
                            rgba,
                        },
                    );
                    let schematic = crate::framework::image(
                        &palette.images[&key],
                        &tmp,
                        index,
                        native.as_ref(),
                        theater,
                    );
                    palette.framework_images.insert(key, schematic);
                }
                if let Some(preview) =
                    crate::terrain_library::template_preview(&palette, tile_id, variant, &tmp)
                {
                    palette.previews.insert((tile_id, variant), preview);
                }
                if let Some(preview) = crate::terrain_library::template_preview_images(
                    &palette.framework_images,
                    tile_id,
                    variant,
                    &tmp,
                ) {
                    palette
                        .framework_previews
                        .insert((tile_id, variant), preview);
                }
            }
        }
        // Keep generated sets compact: they contain only the orientations used
        // by this sketch, so their IDs cannot be interpreted as CliffSet offsets.
        if let Ok(ini) = IniFile::from_bytes(&theater.ini_data) {
            for (i, bounds) in theater.lookup.bounds().iter().enumerate() {
                let section = format!("TileSet{i:04}");
                let sources =
                    ini.section_or_empty(&section)
                        .read_string("SketchCliffSources", "", 4096);
                if sources.is_empty() || sources.split(',').count() != usize::from(bounds.count) {
                    continue;
                }
                for (tile, source) in (bounds.start..).zip(sources.split(',')) {
                    if let Ok(native) = source.parse::<u16>()
                        && native < bounds.start
                        && let Some(shape) = palette.templates.get(&(native, 0))
                        && palette.templates.get(&(tile, 0)) == Some(shape)
                    {
                        palette.sketch_cliffs.insert(tile, native);
                    }
                }
            }
        }
        palette
    }
    pub fn ore_family(&self, id: u16) -> bool {
        self.family(id, "TIB", 20)
    }
    pub fn gem_family(&self, id: u16) -> bool {
        self.family(id, "GEM", 12)
    }
    fn family(&self, id: u16, prefix: &str, max: u8) -> bool {
        self.overlays.get(usize::from(id)).is_some_and(|name| {
            name.get(..prefix.len())
                .is_some_and(|part| part.eq_ignore_ascii_case(prefix))
                && name
                    .get(prefix.len()..)
                    .and_then(|suffix| suffix.parse::<u8>().ok())
                    .is_some_and(|value| (1..=max).contains(&value))
        })
    }
    pub fn load(manager: &AssetManager, theater: &TheaterData) -> Arc<Self> {
        Self::load_with_art(manager, theater, None).expect("no additional ART to load")
    }
    pub(crate) fn load_with_art(
        manager: &AssetManager,
        theater: &TheaterData,
        extra_art: Option<&str>,
    ) -> anyhow::Result<Arc<Self>> {
        let rules = crate::assets::read_ini(manager, manager.ini_roots().rules())
            .ok()
            .unwrap_or_else(IniFile::empty);
        let mut art = crate::assets::read_art_ini(manager)
            .ok()
            .unwrap_or_else(IniFile::empty);
        if let Some(extra_art) = extra_art {
            art.merge(&crate::assets::read_ini(manager, extra_art)?);
        }
        let theater_name = vera20k_core::map::theater::theater_names_and_extensions()
            .find(|(_, extension)| *extension == theater.extension)
            .map_or("TEMPERATE", |(name, _)| name);
        let installation_global_names = rules
            .section_or_empty("VariableNames")
            .raw_entries()
            .filter_map(|(id, name)| {
                id.parse::<u32>()
                    .ok()
                    .filter(|id| *id < 50)
                    .map(|id| (id, name.to_owned()))
            })
            .collect();
        let mut catalog = Self {
            rules,
            installation_global_names,
            strings: CsfFile::load_active(manager.ships_ares(), |name| manager.get_ref(name))
                .ok()
                .map(|(table, _)| Arc::new(table)),
            art: Arc::new(crate::assets::art_registry(
                manager,
                &art,
                theater.extension,
                theater_name,
            )),
            ..Self::default()
        };
        catalog.read_registries();
        let map = IniFile::from_str(&format!("[Map]\nTheater={theater_name}\n"));
        if let Ok(registries) = crate::mission_resources::scenario_registries_with_art(
            manager, &map, false, None, extra_art,
        ) {
            catalog.install_radar(registries.radar);
            catalog.infantry_appearances = registries.infantry_appearances;
            catalog.aircraft_appearances = registries.aircraft_appearances;
            catalog.vehicle_appearances = registries.vehicle_appearances;
            catalog.building_appearances = registries.building_appearances;
            catalog.shp_vehicle_turrets = registries.shp_vehicle_turrets;
            catalog.shp_vehicle_body_frames = registries.shp_vehicle_body_frames;
            catalog.alternate_theater_shps = registries.alternate_theater_shps;
            catalog.water_images = registries.water_images;
            catalog.phobos = registries.phobos;
            catalog.voxel_light = registries.voxel_light;
            catalog.wall_buildings = registries.wall_buildings;
            catalog.ew_gate_types = registries.ew_gate_types;
            catalog.ns_gate_types = registries.ns_gate_types;
            catalog.mission_country_indices = registries.countries;
            catalog.mission_country_names = registries.country_names;
            catalog.mission_type_orders = registries.type_orders;
            catalog.mission_vehicle_templates = registries.vehicle_templates;
        }
        // Save authored disk IDs, never the already-translated render ID.
        for raw in -1..theater.lookup.len() as i32 {
            let translated = theater.lookup.translate_legacy_map_tile_index(raw);
            if let Ok(tile) = u16::try_from(translated)
                && theater.lookup.filename(translated).is_some()
            {
                catalog.raw_tiles.entry(tile).or_insert(raw);
            }
        }
        for tile in [
            theater.rmg_tiles.clear_tile,
            theater.rmg_tiles.pave_tile,
            theater.rmg_tiles.rough_tile,
            theater.rmg_tiles.water_set,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(name) = theater.lookup.filename(i32::from(tile))
                && manager.contains(name)
            {
                catalog.defaults.push(TileKey {
                    tile_id: tile,
                    sub_tile: 0,
                    variant: 0,
                });
            }
        }
        Ok(Arc::new(catalog))
    }
    fn read_registries(&mut self) {
        for registry in ["Countries", "SuperWeaponTypes", "Warheads", "VoxelAnims"] {
            self.mission_registries.insert(
                registry.into(),
                self.rules
                    .section_or_empty(registry)
                    .registry_ids()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            );
        }
        for (section, registry) in [
            ("Structures", "BuildingTypes"),
            ("Units", "VehicleTypes"),
            ("Infantry", "InfantryTypes"),
            ("Aircraft", "AircraftTypes"),
            ("Terrain", "TerrainTypes"),
            ("Smudge", "SmudgeTypes"),
            ("Animations", "Animations"),
        ] {
            self.object_types.insert(
                section.into(),
                self.rules
                    .section_or_empty(registry)
                    .registry_ids()
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
            );
        }
        self.overlays = self
            .rules
            .section_or_empty("OverlayTypes")
            .registry_ids()
            .into_iter()
            .map(str::to_owned)
            .collect();
        self.refresh_overlay_indices();
    }

    /// Brushes, resource tools and radar must index the same processed slots.
    /// Repeated names and scenario passes can differ from merged INI order.
    pub fn install_radar(&mut self, radar: Arc<crate::radar::Palette>) {
        self.overlays = crate::radar::Palette::overlay_ids(&radar.overlays)
            .map(|id| radar.overlays.name(id).unwrap_or_default().to_owned())
            .collect();
        self.radar = radar;
        self.refresh_overlay_indices();
    }

    fn refresh_overlay_indices(&mut self) {
        self.overlays.truncate(usize::from(u16::MAX));
        let find = |name: &str| {
            self.overlays
                .iter()
                .position(|id| id.eq_ignore_ascii_case(name))
                .map(|i| i as u16)
        };
        self.ore = find("TIB01");
        self.gems = find("GEM01");
        self.refresh_object_names();
    }

    fn refresh_object_names(&mut self) {
        self.object_names = self
            .object_types
            .values()
            .flatten()
            .chain(self.overlays.iter())
            .map(|id| {
                (
                    id.to_ascii_uppercase(),
                    // The registry already supplies the canonical ID. Avoid
                    // scanning all 65k slots for each type without a section.
                    crate::chinese::simplified(self.localized_name(id, self.rules.section(id))),
                )
            })
            .collect();
    }
    const ORE_SECTIONS: [&'static str; 4] = ["Riparius", "Cruentus", "Vinifera", "Aboreus"];

    /// Unit prices for ore, gems, ore 3 and ore 4, in that order.
    pub fn ore_values(&self) -> [i32; 4] {
        Self::ORE_SECTIONS.map(|name| self.rules.section_or_empty(name).read_int("Value", 0))
    }

    /// Merge only rule/type sections, never the map's placed [Terrain] records.
    pub fn with_map(self: &Arc<Self>, bytes: &[u8]) -> Arc<Self> {
        let Ok(map) = IniFile::from_bytes(bytes) else {
            return self.clone();
        };
        self.with_map_ini(&map)
    }

    /// Merge effective, already-expanded map rules without reparsing the
    /// physical root file and losing engine-resolved includes/inheritance.
    pub fn with_map_ini(self: &Arc<Self>, map: &IniFile) -> Arc<Self> {
        let registries = [
            "BuildingTypes",
            "VehicleTypes",
            "InfantryTypes",
            "AircraftTypes",
            "TerrainTypes",
            "SmudgeTypes",
            "OverlayTypes",
            "Animations",
            "Countries",
            "SuperWeaponTypes",
            "Warheads",
            "VoxelAnims",
        ];
        let custom = map.section_names().iter().any(|s| {
            registries
                .iter()
                .chain(&Self::ORE_SECTIONS)
                .any(|r| r.eq_ignore_ascii_case(s))
                || self
                    .object_types
                    .values()
                    .flatten()
                    .chain(self.mission_registries.values().flatten())
                    .chain(self.overlays.iter())
                    .any(|id| id.eq_ignore_ascii_case(s))
        });
        if !custom {
            return self.clone();
        }
        let mut catalog = (**self).clone();
        catalog.rules.merge(map);
        catalog.read_registries();
        // Runtime registries retain previously allocated types; map-local list
        // keys must not remove a stock type or renumber an existing overlay.
        for (section, ids) in &self.object_types {
            let extras = catalog.object_types.remove(section).unwrap_or_default();
            let mut merged = ids.clone();
            for id in extras {
                if !merged.iter().any(|old| old.eq_ignore_ascii_case(&id)) {
                    merged.push(id);
                }
            }
            catalog.object_types.insert(section.clone(), merged);
        }
        for (section, ids) in &self.mission_registries {
            let extras = catalog
                .mission_registries
                .remove(section)
                .unwrap_or_default();
            let mut merged = ids.clone();
            for id in extras {
                if !merged.iter().any(|old| old.eq_ignore_ascii_case(&id)) {
                    merged.push(id);
                }
            }
            catalog.mission_registries.insert(section.clone(), merged);
        }
        let extras = std::mem::take(&mut catalog.overlays);
        catalog.overlays = self.overlays.clone();
        let mut known: std::collections::HashSet<_> = self
            .overlays
            .iter()
            .map(|id| id.to_ascii_uppercase())
            .collect();
        for id in extras {
            if known.insert(id.to_ascii_uppercase()) {
                catalog.overlays.push(id);
            }
        }
        catalog.refresh_overlay_indices();
        Arc::new(catalog)
    }
    pub fn brushes(
        &self,
        theater: &TheaterData,
        keys: impl Iterator<Item = TileKey>,
    ) -> Vec<TerrainBrush> {
        let mut keys: Vec<_> = keys
            .filter(|key| {
                self.raw_tiles.contains_key(&key.tile_id)
                    && theater
                        .lookup
                        .filename_for_variant(key.tile_id, key.variant)
                        .is_some()
            })
            .collect();
        keys.sort_by_key(|key| (key.tile_id, key.sub_tile, key.variant));
        keys.dedup();
        keys.into_iter()
            .map(|key| TerrainBrush {
                raw: self.raw_tiles[&key.tile_id],
                label: format!(
                    "{} · {}:{}",
                    theater
                        .lookup
                        .filename_for_variant(key.tile_id, key.variant)
                        .unwrap_or("TMP"),
                    key.tile_id,
                    key.sub_tile
                ),
                key,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
