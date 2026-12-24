//! Random-map options and serialization of the engine's generated flat tile IDs.
use crate::{
    new_map::{MAX_PLAYERS, NewMapOptions},
    raw_ini::{lcw_encode, pack_lines},
};
use anyhow::{Result, ensure};
use ra2_map_i18n::{source, tr};
use vera20k_core::{
    map::{
        entities::EntityCategory,
        map_file::MapFile,
        rmg::{MapGeometry, RmgOptions, emit},
    },
    util::lzo,
};

pub const LANDSCAPES: [&str; 5] = [
    source!(map.archipelago),
    source!(map.continent),
    source!(map.team_continents),
    source!(map.inland_lakes),
    source!(map.mountains),
];
pub const ENVIRONMENTS: [&str; 5] = [
    source!(map.temperate),
    source!(map.snow),
    source!(map.urban),
    source!(map.desert),
    source!(map.new_urban),
];
pub const SIZES: [&str; 8] = [
    source!(map.small),
    source!(workspace.medium),
    source!(map.large),
    source!(map.extra_large),
    source!(map.huge),
    source!(map.giant),
    source!(map.enormous),
    source!(map.colossal),
];

#[derive(Clone, Debug)]
pub struct RandomMapOptions {
    pub title: String,
    pub terrain: RmgOptions,
    /// Use the blank map's lighting instead of applying `terrain.time`.
    pub use_default_lighting: bool,
    pub ore: bool,
    /// Keep the gems placed by the engine instead of converting them to ore.
    pub gems: bool,
    pub tech_buildings: bool,
}

impl Default for RandomMapOptions {
    fn default() -> Self {
        Self {
            title: "Random Map".into(),
            terrain: RmgOptions {
                map_type: 3,
                seed: 1,
                width: 2,
                height: 2,
                water_amount: 20,
                ruggedness: 20,
                vegetation: 35,
                urban_presence: 50,
                tiberium: 60,
                tiberium_layout: 50,
                accessibility: 70,
                resources: 3,
                ..Default::default()
            },
            use_default_lighting: true,
            ore: true,
            gems: true,
            tech_buildings: true,
        }
    }
}

impl RandomMapOptions {
    /// A mood replaces both time-of-day and the editor's flat lighting.
    pub fn has_mood(&self) -> bool {
        self.terrain
            .extras
            .get(vera20k_core::map::rmg::extras::Extra::Mood)
            != 0
    }

    /// Apply the GUI landscape recommendation without resetting unrelated manual values.
    pub fn recommend_landscape(&mut self) {
        (self.terrain.water_amount, self.terrain.ruggedness) = match self.terrain.map_type {
            0 => (65, 10),
            1 => (40, 20),
            2 => (60, 15),
            3 => (20, 20),
            _ => (10, 70),
        };
    }

    /// Choose a fresh GUI seed; repeated protocol requests reuse their original receipt.
    pub fn refresh_seed(&mut self) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos() as u64;
        let mut mixed = time.wrapping_add(
            SEQUENCE
                .fetch_add(1, Ordering::Relaxed)
                .wrapping_mul(0x9e3779b97f4a7c15),
        );
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d049bb133111eb);
        let seed = ((mixed ^ (mixed >> 31)) & 0xffff) as i32;
        self.terrain.seed = if seed == self.terrain.seed {
            (seed + 1) & 0xffff
        } else {
            seed
        };
    }

    /// Restore the complete editor recipe when reopening a generated map.
    pub fn from_source(source: &crate::source::SourceMap) -> Option<Self> {
        use vera20k_core::rules::{ares_switch::read_ares_way, ini_parser::IniFile};
        let _dialect = read_ares_way(source.reads_ares);
        let ini = IniFile::from_bytes(source.bytes()).ok()?;
        Self::from_ini(&ini, &source.title, source.reads_ares)
    }

    fn from_ini(
        ini: &vera20k_core::rules::ini_parser::IniFile,
        title: &str,
        reads_ares: bool,
    ) -> Option<Self> {
        let section = ini.section("RandomMap")?;
        let mut options = Self::default();
        options.terrain.apply_sed(ini, reads_ares);
        // Older recipes implicitly selected the time-of-day preset.
        options.use_default_lighting = section.read_bool("EditorDefaultLighting", false);
        // The source owns decoded user-facing text; native INI strings widen
        // legacy bytes instead of decoding editor-authored UTF-8.
        options.title = title.to_owned();
        options.ore = section.read_bool("EditorOre", true);
        // Older editor maps encoded the gem checkbox as Resources=1/3.
        // Engine recipes have no editor keys and keep their native gem fields.
        let editor_recipe =
            section.is_present("EditorOre") || section.is_present("EditorTechBuildings");
        options.gems = section.read_bool(
            "EditorGems",
            !editor_recipe || options.terrain.resources == 3,
        );
        options.tech_buildings = section.read_bool("EditorTechBuildings", true);
        options.validate().ok()?;
        Some(options)
    }
    pub fn dimensions(&self) -> (u16, u16) {
        let (width, height) = self.geometry().map_size();
        (width as u16, height as u16)
    }

    /// Use Vera's native geometry, including extended player counts and sizes.
    pub fn geometry(&self) -> MapGeometry {
        // VERA20k owns the player-count and extended-size geometry rules.
        MapGeometry::from_options(&self.terrain)
    }

    pub fn validate(&self) -> Result<()> {
        let t = &self.terrain;
        ensure!(
            (0..=4).contains(&t.theater),
            tr!(map.invalid_random_map_theater)
        );
        ensure!(
            (0..=4).contains(&t.map_type),
            tr!(map.invalid_random_map_terrain_type)
        );
        ensure!(
            (0..=vera20k_core::map::rmg::MAX_SIZE_OPTION).contains(&t.width)
                && (0..=vera20k_core::map::rmg::MAX_SIZE_OPTION).contains(&t.height),
            tr!(map.invalid_random_map_size_preset)
        );
        ensure!(
            (2..=i32::from(MAX_PLAYERS)).contains(&t.num_players),
            tr!(map.random_maps_support_2_max_player, max = MAX_PLAYERS)
        );
        ensure!(
            (0..=65535).contains(&t.seed),
            tr!(map.random_seed_between_0_65535)
        );
        ensure!(
            [
                t.water_amount,
                t.ruggedness,
                t.vegetation,
                t.accessibility,
                t.region_size,
                t.tiberium_layout,
                t.urban_presence,
                t.tech_building_amount,
                t.derelict_amount,
                t.damage_amount,
                t.civilian_amount,
                t.animal_amount,
                t.wild_amount,
            ]
            .iter()
            .all(|v| (0..=100).contains(v))
                && (1..=100).contains(&t.tiberium),
            tr!(map.random_map_ratio_out_range)
        );
        ensure!(
            (0..=3).contains(&t.resources),
            tr!(map.invalid_resource_type)
        );
        ensure!((0..=3).contains(&t.time), tr!(map.invalid_time_day));
        let (width, height) = self.dimensions();
        NewMapOptions {
            title: self.title.clone(),
            theater: emit::theater_name(t.theater).into(),
            width,
            height,
            players: t.num_players as u8,
            ..Default::default()
        }
        .validate()
    }

    /// `raw_tile` must invert the active theater's legacy map translation.
    /// Writing the generator's flat IDs directly corrupts saved shore/cliff sets.
    pub fn map_bytes(
        &self,
        map: &MapFile,
        reads_ares: bool,
        raw_tile: impl Fn(i32) -> Result<i32>,
    ) -> Result<Vec<u8>> {
        self.validate()?;
        let h = &map.header;
        ensure!(
            map.waypoints.len() == self.terrain.num_players as usize,
            tr!(map.player_starts_could_not_placed_reduce)
        );
        let wide = map.overlays.iter().any(|o| o.overlay_id >= 255);
        let format = if wide { 5 } else { 4 };
        let mut out = format!(
            "; Created by YR Map Editor random map generator\r\n\
             [Basic]\r\nName={}\r\nNewINIFormat={format}\r\nMultiplayerOnly=yes\r\nMinPlayers=2\r\nMaxPlayers={}\r\n\
             [Map]\r\nTheater={}\r\nSize=0,0,{},{}\r\nLocalSize={},{},{},{}\r\nLevel=0\r\nFill=Clear\r\n",
            self.title.trim(), self.terrain.num_players, h.theater, h.width, h.height,
            h.local_left, h.local_top, h.local_width, h.local_height
        ).into_bytes();
        if map.waypoints.values().any(|w| w.rx >= 1000)
            || map.terrain_objects.iter().any(|t| t.rx >= 1000)
        {
            out.extend_from_slice(b"VeraCellFormat=1\r\n");
        }
        // Persist the recipe in a harmless INI section for reproducibility.
        out.extend(self.terrain.to_sed_bytes(reads_ares));
        out.extend_from_slice(
            format!(
                "EditorOre={}\r\nEditorGems={}\r\nEditorTechBuildings={}\r\n",
                self.ore, self.gems, self.tech_buildings
            )
            .as_bytes(),
        );
        if self.use_default_lighting {
            out.extend_from_slice(b"EditorDefaultLighting=true\r\n");
        }
        out.extend_from_slice(b"[Lighting]\r\n");
        if (!self.use_default_lighting || self.has_mood())
            && let Some(lighting) = map.ini.section("Lighting")
        {
            for (key, value) in lighting.raw_entries() {
                out.extend_from_slice(format!("{key}={value}\r\n").as_bytes());
            }
        } else {
            out.extend_from_slice(
                b"Ambient=1.000000\r\nRed=1.000000\r\nGreen=1.000000\r\nBlue=1.000000\r\n",
            );
        }
        let mut terrain = Vec::with_capacity(map.cells.len() * 11 + 4);
        for cell in &map.cells {
            terrain.extend_from_slice(&cell.rx.to_le_bytes());
            terrain.extend_from_slice(&cell.ry.to_le_bytes());
            terrain.extend_from_slice(&raw_tile(cell.tile_index)?.to_le_bytes());
            terrain.extend_from_slice(&[cell.sub_tile, cell.z, cell.legacy_ice_byte]);
        }
        terrain.extend_from_slice(&[0; 4]);
        out.extend_from_slice(b"[IsoMapPack5]\r\n");
        out.extend(pack_lines(&lzo::compress_chunks(&terrain, 8192), b"\r\n"));
        let side = usize::from(map.header.cell_grid().side());
        let mut overlay = vec![crate::document::NO_OVERLAY_ID; side * side];
        let mut density = vec![0; overlay.len()];
        for entry in &map.overlays {
            ensure!(
                usize::from(entry.rx) < side && usize::from(entry.ry) < side,
                tr!(map.generated_overlay_out_bounds)
            );
            let at = usize::from(entry.ry) * side + usize::from(entry.rx);
            overlay[at] = entry.overlay_id;
            density[at] = entry.frame;
        }
        for (section, data) in [
            (
                "OverlayPack",
                crate::document::overlay_bytes(overlay, wide)?,
            ),
            ("OverlayDataPack", density),
        ] {
            out.extend_from_slice(format!("[{section}]\r\n").as_bytes());
            out.extend(pack_lines(&lcw_encode(&data), b"\r\n"));
        }
        out.extend_from_slice(b"[Waypoints]\r\n");
        for slot in 0..self.terrain.num_players as u32 {
            let start = map
                .waypoints
                .get(&slot)
                .ok_or_else(|| anyhow::anyhow!(tr!(map.incomplete_player_start_numbering)))?;
            out.extend_from_slice(
                format!(
                    "{slot}={}\r\n",
                    crate::cell_text::encode([start.rx, start.ry], 1000)?.0
                )
                .as_bytes(),
            );
        }
        out.extend_from_slice(b"[Terrain]\r\n");
        for tree in &map.terrain_objects {
            out.extend_from_slice(
                format!(
                    "{}={}\r\n",
                    crate::cell_text::encode([tree.rx, tree.ry], 1000)?.0,
                    tree.name
                )
                .as_bytes(),
            );
        }
        // Urban generation emits civilian foots as well as buildings. Each
        // class has its own scenario columns (infantry facing is column 7).
        for (section, category) in [
            ("Structures", EntityCategory::Structure),
            ("Units", EntityCategory::Unit),
            ("Infantry", EntityCategory::Infantry),
            ("Aircraft", EntityCategory::Aircraft),
        ] {
            out.extend_from_slice(format!("[{section}]\r\n").as_bytes());
            for (index, entity) in map
                .entities
                .iter()
                .filter(|e| e.category == category)
                .enumerate()
            {
                let tail = match category {
                    EntityCategory::Structure => {
                        format!(
                            "{},None,1,0,{},0,0,None,None,None,0",
                            entity.facing,
                            u8::from(entity.structure_online)
                        )
                    }
                    EntityCategory::Infantry => {
                        format!("{},None,{},None,0,-1,0,1,1", entity.sub_cell, entity.facing)
                    }
                    EntityCategory::Unit => format!("{},None,None,0,-1,0,-1,1,1", entity.facing),
                    EntityCategory::Aircraft => format!("{},None,None,0,-1,1,1", entity.facing),
                };
                out.extend_from_slice(
                    format!(
                        "{index}={},{},{},{},{},{tail}\r\n",
                        entity.owner, entity.type_id, entity.health, entity.cell_x, entity.cell_y
                    )
                    .as_bytes(),
                );
            }
        }
        let derelicts: Vec<_> = map
            .entities
            .iter()
            .filter(|entity| entity.category == EntityCategory::Structure)
            .enumerate()
            .filter(|(_, entity)| entity.structure_columns.derelict)
            .map(|(index, _)| index)
            .collect();
        if !derelicts.is_empty() {
            out.extend_from_slice(b"[VeraDerelicts]\r\n");
            for index in derelicts {
                out.extend_from_slice(format!("{index}=yes\r\n").as_bytes());
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
