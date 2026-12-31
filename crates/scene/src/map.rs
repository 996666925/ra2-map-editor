//! Derived terrain scenes, diagnostics, spatial indexing and pixel picking.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{assets::Install, catalog};
pub use ra2_map_document::source::SourceMap;
use ra2_map_document::source::{MAX_SOURCE_BYTES, MapInput};
use ra2_map_i18n::tr;
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
    ops::{Deref, DerefMut},
    path::Path,
    sync::Arc,
    time::Instant,
};
use vera20k_core::map::{
    playfield::{self, PlayfieldBounds},
    resolved_terrain::ResolvedTerrainGrid,
    terrain::{self, TerrainCell},
    theater::{self, TileImage, TileKey},
};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[derive(Clone, Serialize)]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub cell: Option<[u16; 2]>,
}

/// Measurements for one scene build/update. Durations are diagnostic only;
/// tests should assert counters and reuse decisions rather than wall-clock limits.
#[derive(Clone, Copy, Debug, Default, serde::Serialize)]
pub struct SceneRefreshMetrics {
    pub snapshot_serialize_ms: f64,
    pub source_parse_ms: f64,
    pub resolved_terrain_ms: f64,
    pub terrain_grid_ms: f64,
    pub tile_image_decode_ms: f64,
    pub bounds_ms: f64,
    pub pick_index_ms: f64,
    pub visual_projection_ms: f64,
    pub terrain_diff_ms: f64,
    pub terrain_layer_reused: bool,
    pub light_grid_reused: bool,
    pub resolved_cells: usize,
    pub projected_cells: usize,
    pub changed_projection_cells: usize,
    pub image_keys: usize,
    pub decoded_images: usize,
    pub reused_images: usize,
    pub pick_buckets: usize,
    pub reused_pick_buckets: usize,
    pub rebuilt_pick_buckets: usize,
    pub visual_surfaces: usize,
    pub reused_visual_surfaces: usize,
    pub visual_draws: usize,
    pub scenario_catalog_reused: bool,
    pub sprite_palette_complete: bool,
    pub sprite_prepare_ms: f64,
    pub planned_object_types: usize,
    pub planned_overlay_frames: usize,
}

/// Immutable terrain projection shared by scene revisions that do not change
/// terrain. Large buffers stay behind `Arc` so replacing a scene never copies
/// the previous revision's cells, pick index, or decoded TMP pixels.
#[derive(Clone)]
pub struct SharedCells(Arc<[TerrainCell]>);

impl SharedCells {
    pub fn make_mut(&mut self) -> &mut [TerrainCell] {
        Arc::make_mut(&mut self.0)
    }
}

impl Default for SharedCells {
    fn default() -> Self {
        Self(Arc::from([]))
    }
}

impl From<Vec<TerrainCell>> for SharedCells {
    fn from(cells: Vec<TerrainCell>) -> Self {
        Self(Arc::from(cells))
    }
}

impl Deref for SharedCells {
    type Target = [TerrainCell];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'a> IntoIterator for &'a SharedCells {
    type Item = &'a TerrainCell;
    type IntoIter = std::slice::Iter<'a, TerrainCell>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> IntoIterator for &'a mut SharedCells {
    type Item = &'a mut TerrainCell;
    type IntoIter = std::slice::IterMut<'a, TerrainCell>;

    fn into_iter(self) -> Self::IntoIter {
        self.make_mut().iter_mut()
    }
}

type PixelBucketKey = (i32, i32);
type PixelBuckets = Arc<HashMap<PixelBucketKey, Arc<[usize]>>>;

#[derive(Clone)]
pub struct TerrainLayer {
    pub cells: SharedCells,
    pub images: Arc<HashMap<TileKey, Arc<TileImage>>>,
    pub bounds: egui::Rect,
    buckets: PixelBuckets,
    frozen_shores: Arc<HashMap<[u16; 2], TileKey>>,
}

impl Default for TerrainLayer {
    fn default() -> Self {
        Self {
            cells: SharedCells::default(),
            images: Arc::new(HashMap::new()),
            bounds: egui::Rect::NOTHING,
            buckets: Arc::new(HashMap::new()),
            frozen_shores: Default::default(),
        }
    }
}

#[derive(Clone)]
pub struct MapScene {
    pub(crate) terrain: Arc<TerrainLayer>,
    pub(crate) resolved: Option<Arc<ResolvedTerrainGrid>>,
    pub(crate) authored_bridge_decks: Arc<BTreeMap<[u16; 2], (u16, i16)>>,
    pub(crate) high_bridge_overlay_ids: Vec<u16>,
    pub revision: Arc<ra2_map_assets::profile::Revision>,
    pub mission_resources: Arc<ra2_map_assets::mission_resources::MissionResources>,
    pub mission_definitions: Arc<ra2_map_document::mission::ExternalDefinitions>,
    pub visual: Arc<crate::visual::VisualScene>,
    pub source: SourceMap,
    /// Effective entities contributed by INI includes/inheritance. They are
    /// rendered as read-only previews because their bytes are not in the root
    /// document's editable source.
    pub(crate) included_entities: Vec<(u64, ra2_map_document::document::Record)>,
    pub diagnostics: Vec<Diagnostic>,
    pub elapsed_ms: u128,
    pub refresh_metrics: SceneRefreshMetrics,
    pub playfield: PlayfieldBounds,
    pub catalog: Arc<catalog::Catalog>,
    pub brushes: Vec<catalog::TerrainBrush>,
    pub palette: Arc<catalog::TerrainPalette>,
    pub sprites: Arc<ra2_map_assets::sprites::SpritePalette>,
}

// Preserve the existing read-facing `scene.cells`, `scene.images`, and
// `scene.bounds` API while keeping their ownership in one copy-on-write layer.
impl Deref for MapScene {
    type Target = TerrainLayer;

    fn deref(&self) -> &Self::Target {
        &self.terrain
    }
}

impl DerefMut for MapScene {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.terrain)
    }
}

impl MapScene {
    /// Effective include/inheritance objects also occupy authoring space.
    pub fn included_records(&self) -> impl Iterator<Item = &ra2_map_document::document::Record> {
        self.included_entities.iter().map(|(_, record)| record)
    }
    /// Read-only identities retain the scene's resolved include provenance.
    pub fn included_record_entries(
        &self,
    ) -> impl Iterator<Item = (u64, &ra2_map_document::document::Record)> {
        self.included_entities
            .iter()
            .map(|(id, record)| (*id, record))
    }
    pub(crate) fn capture_shared_terrain_metrics(&mut self) {
        self.refresh_metrics.terrain_layer_reused = true;
        self.refresh_metrics.resolved_cells = self.resolved.as_ref().map_or(0, |v| v.cells().len());
        self.refresh_metrics.projected_cells = self.cells.len();
        self.refresh_metrics.image_keys = self.images.len();
        self.refresh_metrics.reused_images = self.images.len();
        self.refresh_metrics.pick_buckets = self.buckets.len();
        self.refresh_metrics.reused_pick_buckets = self.buckets.len();
    }

    pub(crate) fn capture_visual_metrics(&mut self, previous: Option<&Self>) {
        self.refresh_metrics.visual_surfaces = self.visual.surfaces.len();
        self.refresh_metrics.visual_draws = self.visual.draws.len();
        self.refresh_metrics.reused_visual_surfaces =
            if previous.is_some_and(|old| Arc::ptr_eq(&old.visual, &self.visual)) {
                self.visual.surfaces.len()
            } else {
                self.visual.reused_surfaces
            };
        self.refresh_metrics.light_grid_reused =
            previous.is_some_and(|old| self.visual.light_is_shared(&old.visual));
    }

    /// Static Unit water art follows Ares' cell-land test and OnBridge gate.
    /// All consumers (canvas, picking, selection and ghosts) share this choice.
    pub fn object_sprite(
        &self,
        section: &str,
        id: &str,
        at: [u16; 2],
        on_bridge: bool,
    ) -> Option<&ra2_map_assets::map_sprites::ObjectSprite> {
        use vera20k_core::rules::terrain_rules::LandType;
        let water = self
            .resolved
            .as_ref()
            .and_then(|terrain| terrain.cell(at[0], at[1]))
            .is_some_and(|cell| cell.land_type == LandType::Water.as_index());
        self.object_sprite_on_water(section, id, water, on_bridge)
    }

    /// Use the published building rules and the authored health of this record.
    pub fn object_sprite_for_record(
        &self,
        record: &ra2_map_document::document::Record,
    ) -> Option<&ra2_map_assets::map_sprites::ObjectSprite> {
        self.object_sprite_for_record_at(record, record.cell()?)
    }

    pub(crate) fn object_sprite_for_record_at(
        &self,
        record: &ra2_map_document::document::Record,
        at: [u16; 2],
    ) -> Option<&ra2_map_assets::map_sprites::ObjectSprite> {
        let id = record.type_id();
        let base = self.object_sprite(
            &record.section,
            &id,
            at,
            crate::visual::object_on_bridge(record),
        )?;
        self.select_record_appearance(record, &id, base)
    }

    pub fn object_sprite_for_record_terrain(
        &self,
        record: &ra2_map_document::document::Record,
        terrain: ra2_map_document::document::TerrainValue,
        overlay: u16,
    ) -> Option<&ra2_map_assets::map_sprites::ObjectSprite> {
        let id = record.type_id();
        let base = self.object_sprite_for_terrain(
            &record.section,
            &id,
            terrain,
            overlay,
            crate::visual::object_on_bridge(record),
        )?;
        self.select_record_appearance(record, &id, base)
    }

    fn select_record_appearance<'a>(
        &self,
        record: &ra2_map_document::document::Record,
        id: &str,
        base: &'a ra2_map_assets::map_sprites::ObjectSprite,
    ) -> Option<&'a ra2_map_assets::map_sprites::ObjectSprite> {
        if record.section == "Structures"
            && let Some(rules) = self.catalog.building_appearance(id)
            && let Some(health) = record.fields().get(2)
        {
            let authored = vera20k_core::rules::ini_value::crt_atoi(health);
            return base.for_building_state(rules.select(authored));
        }
        Some(base)
    }

    /// Placement and paste operate on provisional terrain and overlays. Use
    /// cached TMP geometry and the same processed overlay registry as the map.
    pub fn object_sprite_for_terrain(
        &self,
        section: &str,
        id: &str,
        terrain: ra2_map_document::document::TerrainValue,
        overlay: u16,
        on_bridge: bool,
    ) -> Option<&ra2_map_assets::map_sprites::ObjectSprite> {
        use vera20k_core::rules::terrain_rules::{LandType, tmp_terrain_to_land_type};
        let subtile = self
            .palette
            .raw_ids
            .get(&terrain.tile)
            .and_then(|tile| self.palette.templates.get(&(*tile, 0)))
            .and_then(|template| template.cells.get(usize::from(terrain.sub)))
            .and_then(|subtile| *subtile);
        let mut land = tmp_terrain_to_land_type(subtile.map_or(0, |subtile| subtile.terrain));
        if let Some(flags) = self.catalog.radar.overlays.flags(overlay) {
            let facts = vera20k_core::map::rmg::phases::zones::OverlayZoneFacts::from_flags(flags);
            // Mirror the retained-overlay projection at the API boundary:
            // resolved_terrain uses retained_overlay_land before tile land.
            if facts.early_land
                || (flags.tiberium && subtile.is_none_or(|subtile| subtile.slope < 5))
            {
                land = flags.land;
            }
        }
        self.object_sprite_on_water(section, id, land == LandType::Water, on_bridge)
    }

    fn object_sprite_on_water(
        &self,
        section: &str,
        id: &str,
        water: bool,
        on_bridge: bool,
    ) -> Option<&ra2_map_assets::map_sprites::ObjectSprite> {
        if section == "Units"
            && !on_bridge
            && water
            && self
                .catalog
                .water_images
                .contains_key(&id.to_ascii_uppercase())
        {
            return self.sprites.water_objects.get(&id.to_ascii_uppercase());
        }
        self.sprites
            .objects
            .get(&(section.to_owned(), id.to_owned()))
    }

    /// Legacy terrain GPU buffers can only be retained with unchanged geometry.
    /// Read-only terrain published with this scene, including corrected bridge
    /// decks. Consumers must retain the matching scene/resource identity.
    pub fn resolved_terrain(&self) -> Option<&Arc<ResolvedTerrainGrid>> {
        self.resolved.as_ref()
    }

    pub fn resolved_terrain_is_shared(&self, other: &Self) -> bool {
        self.resolved
            .as_ref()
            .zip(other.resolved.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
    }
    pub fn key(cell: &TerrainCell) -> TileKey {
        TileKey {
            tile_id: cell.tile_id,
            sub_tile: cell.sub_tile,
            variant: cell.variant,
        }
    }
    /// The game paints snow over dry, frozen shorelines without changing
    /// the authored template, terrain type, or movement rules.
    pub fn draw_key(&self, cell: &TerrainCell) -> TileKey {
        let original = Self::key(cell);
        if let Some(&snow) = self.frozen_shores.get(&[cell.rx, cell.ry]) {
            let plain_diamond = |key| {
                self.images.get(key).is_some_and(|image| {
                    (image.width, image.height, image.offset_x, image.offset_y) == (60, 30, 0, 0)
                })
            };
            if plain_diamond(&original) && plain_diamond(&snow) {
                return snow;
            }
        }
        original
    }
    pub fn image(&self, cell: &TerrainCell) -> Option<&TileImage> {
        self.images.get(&self.draw_key(cell)).map(Arc::as_ref)
    }
    pub fn cell_rect(&self, cell: &TerrainCell) -> Option<egui::Rect> {
        let image = self.image(cell)?;
        Some(egui::Rect::from_min_size(
            egui::pos2(
                cell.screen_x + image.offset_x as f32,
                cell.screen_y + image.offset_y as f32,
            ),
            egui::vec2(image.width as f32, image.height as f32),
        ))
    }
    /// Same alpha, nearest texel and TMP depth admission as the GPU terrain pass.
    /// This selects the visible terrain pixel, including the face of a cliff.
    pub fn pick(&self, world: egui::Pos2) -> Option<usize> {
        let mut winner = None;
        let mut depth = u16::MAX;
        let bucket = (
            (world.x / 128.).floor() as i32,
            (world.y / 128.).floor() as i32,
        );
        for &index in self.buckets.get(&bucket)?.iter() {
            let cell = &self.cells[index];
            let Some(rect) = self.cell_rect(cell) else {
                continue;
            };
            if world.x < rect.min.x
                || world.y < rect.min.y
                || world.x >= rect.max.x
                || world.y >= rect.max.y
            {
                continue;
            }
            let image = self.image(cell).unwrap();
            let x = (world.x - rect.min.x).floor() as usize;
            let y = (world.y - rect.min.y).floor() as usize;
            let pixel = y * image.width as usize + x;
            if image.rgba[pixel * 4 + 3] == 0 {
                continue;
            }
            let z = pixel_depth(cell, image.depth[pixel]);
            if z <= depth {
                depth = z;
                winner = Some(index);
            }
        }
        winner
    }
    fn index_pixels(&mut self, previous: Option<&Self>) {
        if let Some(old) = previous {
            self.index_changed_pixels(old);
            return;
        }
        let mut buckets = HashMap::<PixelBucketKey, Vec<usize>>::new();
        for (index, cell) in self.cells.iter().enumerate() {
            let Some(rect) = self.cell_rect(cell) else {
                continue;
            };
            for bucket in pixel_bucket_keys(rect) {
                buckets.entry(bucket).or_default().push(index);
            }
        }
        self.refresh_metrics.rebuilt_pick_buckets = buckets.len();
        self.buckets = Arc::new(
            buckets
                .into_iter()
                .map(|(key, indices)| (key, Arc::<[usize]>::from(indices)))
                .collect(),
        );
    }

    fn index_changed_pixels(&mut self, old: &Self) {
        let old_indices: HashMap<_, _> = old
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| ((cell.rx, cell.ry), index))
            .collect();
        let new_indices: HashMap<_, _> = self
            .cells
            .iter()
            .enumerate()
            .map(|(index, cell)| ((cell.rx, cell.ry), index))
            .collect();
        let mut affected = HashSet::new();
        let mut additions = HashMap::<PixelBucketKey, Vec<usize>>::new();
        for (index, cell) in self.cells.iter().enumerate() {
            let coord = (cell.rx, cell.ry);
            let unchanged = old_indices.get(&coord).is_some_and(|&old_index| {
                let previous = &old.cells[old_index];
                old_index == index
                    && same_projection_cell(previous, cell)
                    && same_cell_image(old, self, previous, cell)
            });
            if unchanged {
                continue;
            }
            if let Some(old_index) = old_indices.get(&coord)
                && let Some(rect) = old.cell_rect(&old.cells[*old_index])
            {
                affected.extend(pixel_bucket_keys(rect));
            }
            if let Some(rect) = self.cell_rect(cell) {
                for bucket in pixel_bucket_keys(rect) {
                    affected.insert(bucket);
                    additions.entry(bucket).or_default().push(index);
                }
            }
        }
        for (coord, &old_index) in &old_indices {
            if new_indices.contains_key(coord) {
                continue;
            }
            if let Some(rect) = old.cell_rect(&old.cells[old_index]) {
                affected.extend(pixel_bucket_keys(rect));
            }
        }
        if affected.is_empty() {
            self.buckets = old.buckets.clone();
            self.refresh_metrics.reused_pick_buckets = old.buckets.len();
            self.refresh_metrics.rebuilt_pick_buckets = 0;
            return;
        }
        // Clone only the small bucket directory; unchanged bucket membership
        // arrays remain shared with the previous scene revision.
        let mut buckets = (*old.buckets).clone();
        for bucket in &affected {
            let mut indices = Vec::new();
            if let Some(previous_indices) = old.buckets.get(bucket) {
                for &old_index in previous_indices.iter() {
                    let cell = &old.cells[old_index];
                    let coord = (cell.rx, cell.ry);
                    if let Some(&new_index) = new_indices.get(&coord)
                        && self
                            .cell_rect(&self.cells[new_index])
                            .is_some_and(|rect| pixel_bucket_keys(rect).contains(bucket))
                    {
                        indices.push(new_index);
                    }
                }
            }
            indices.extend(additions.remove(bucket).unwrap_or_default());
            indices.sort_unstable();
            indices.dedup();
            if indices.is_empty() {
                buckets.remove(bucket);
            } else {
                buckets.insert(*bucket, Arc::from(indices));
            }
        }
        self.refresh_metrics.rebuilt_pick_buckets = affected.len();
        self.refresh_metrics.reused_pick_buckets = buckets
            .iter()
            .filter(|(key, members)| {
                old.buckets
                    .get(key)
                    .is_some_and(|previous| Arc::ptr_eq(previous, members))
            })
            .count();
        self.buckets = Arc::new(buckets);
    }
    pub fn is_playable(&self, cell: &TerrainCell) -> bool {
        self.playfield
            .contains_geometry_packed(i32::from(cell.rx), i32::from(cell.ry))
    }
    pub fn pick_checks(&self) -> Result<serde_json::Value> {
        let mut probes = Vec::new();
        // Four extrema of Size plus the highest visible cell. Each probe scans
        // the cell's opaque texels to avoid testing a point hidden by a cliff.
        for axis in 0..6 {
            let candidate = self
                .cells
                .iter()
                .enumerate()
                .filter(|(_, c)| {
                    self.image(c)
                        .is_some_and(|image| axis != 5 || image.height > 30)
                })
                .max_by_key(|(_, c)| match axis {
                    0 => -(i32::from(c.rx) + i32::from(c.ry)),
                    1 => i32::from(c.rx) + i32::from(c.ry),
                    2 => i32::from(c.rx) - i32::from(c.ry),
                    3 => i32::from(c.ry) - i32::from(c.rx),
                    4 => i32::from(c.z as i8),
                    _ => self.image(c).unwrap().height as i32,
                });
            let Some(candidate) = candidate else {
                ensure!(axis == 5, "没有可拾取地形：P1 地形烟测需要 TEMPERATE 地图");
                continue;
            };
            let (index, cell) = candidate;
            let rect = self.cell_rect(cell).unwrap();
            let image = self.image(cell).unwrap();
            let mut found = None;
            'pixels: for y in 0..image.height {
                for x in 0..image.width {
                    if image.rgba[((y * image.width + x) * 4 + 3) as usize] == 0 {
                        continue;
                    }
                    let world = rect.min + egui::vec2(x as f32 + 0.5, y as f32 + 0.5);
                    if self.pick(world) == Some(index) {
                        found = Some(world);
                        break 'pixels;
                    }
                }
            }
            let point = found.context("边缘/高度样本完全不可见")?;
            probes.push(serde_json::json!({"probe": (["north","south","east","west","highest","cliff"][axis]), "cell":[cell.rx,cell.ry], "level":cell.z,"world":[point.x,point.y]}));
        }
        ensure!(
            self.pick(self.bounds.min - egui::vec2(100., 100.))
                .is_none(),
            "地图外拾取失败"
        );
        Ok(serde_json::json!({"visible_pixel_probes":probes,"outside":true}))
    }
}

/// Native base = -diamond_top - 30 - 15*level, plus TMP per-pixel Z.
/// A constant camera origin cancels from comparisons in this terrain-only pass.
pub fn pixel_depth(cell: &TerrainCell, byte: u8) -> u16 {
    (32768 - cell.screen_y as i32 - 30 - i32::from(cell.z as i8) * 15 + i32::from(byte)) as u16
}

pub fn load_scene(install: &mut Install, name: &str) -> Result<MapScene> {
    load_scene_controlled(install, name, &|| false)
}
pub fn load_scene_controlled(
    install: &mut Install,
    name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<MapScene> {
    load_scene_controlled_with_sprite_mode(install, name, cancelled, false)
}

pub fn load_scene_interactive_controlled(
    install: &mut Install,
    name: &str,
    cancelled: &dyn Fn() -> bool,
) -> Result<MapScene> {
    load_scene_controlled_with_sprite_mode(install, name, cancelled, true)
}

/// Read exactly the selected source. Missing disk, MIX and bundled inputs never
/// change source kind, even when another kind has a map with the same name.
pub fn read_map_input(
    install: &Install,
    input: &MapInput,
    cancelled: &dyn Fn() -> bool,
) -> Result<(Vec<u8>, String)> {
    crate::work::checkpoint(cancelled)?;
    input.validate()?;
    let (bytes, origin) = match input {
        MapInput::Disk { path } => {
            let mut bytes = Vec::new();
            std::fs::File::open(path)
                .with_context(|| tr!(map.could_not_read_map_path, path = path.display()))?
                .take((MAX_SOURCE_BYTES + 1) as u64)
                .read_to_end(&mut bytes)?;
            (bytes, path.display().to_string())
        }
        MapInput::Archive { name } => {
            // The normal asset resolver includes loose files. Only registered
            // archives participate here, in their actual name-lookup order.
            let (origin, bytes) = install
                .manager
                .registered_archives()
                .find_map(|(origin, archive)| {
                    archive.get_by_name(name).map(|bytes| (origin, bytes))
                })
                .with_context(|| tr!(map.map_name_not_found_archive, name = name))?;
            ensure!(bytes.len() <= MAX_SOURCE_BYTES, tr!(map.map_exceeds_32_mib));
            (bytes.to_vec(), origin.to_owned())
        }
        MapInput::Bundled { name } => {
            let bytes = vera20k_core::map::source::bundled_map_bytes(name)
                .with_context(|| tr!(map.built_map_name_not_found, name = name))?;
            (bytes.to_vec(), "VERA20k".to_owned())
        }
    };
    ensure!(bytes.len() <= MAX_SOURCE_BYTES, tr!(map.map_exceeds_32_mib));
    crate::work::checkpoint(cancelled)?;
    Ok((bytes, origin))
}

pub fn load_scene_input_interactive_controlled(
    install: &mut Install,
    input: &MapInput,
    cancelled: &dyn Fn() -> bool,
) -> Result<MapScene> {
    let started = Instant::now();
    let (bytes, origin) = read_map_input(install, input, cancelled)?;
    let mut scene = load_scene_bytes_controlled_with_sprite_mode(
        install,
        &input.name(),
        origin,
        bytes,
        started,
        SceneBuildOptions {
            profile: Default::default(),
            interactive: true,
        },
        cancelled,
    )?;
    scene.source.input = Some(input.clone());
    Ok(scene)
}

fn load_scene_controlled_with_sprite_mode(
    install: &mut Install,
    name: &str,
    cancelled: &dyn Fn() -> bool,
    interactive: bool,
) -> Result<MapScene> {
    crate::work::checkpoint(cancelled)?;
    let started = Instant::now();
    let path = Path::new(name);
    let (bytes, origin, input) = if path.is_file() {
        let input = MapInput::Disk { path: path.into() };
        let (bytes, origin) = read_map_input(install, &input, cancelled)?;
        (bytes, origin, input)
    } else {
        // A bare name can come from a MIX or an engine-bundled map.
        ensure!(
            path.components().count() == 1,
            tr!(map.map_file_name_does_not_exist, name = name)
        );
        use vera20k_core::assets::asset_manager::ResolvedAssetFile;
        let selected = install
            .manager
            .resolve_file_with_limit(name, Some(MAX_SOURCE_BYTES))?;
        match selected {
            Some(ResolvedAssetFile::Loose { path, entry }) => (
                entry.bytes.to_vec(),
                entry.source_archive.to_owned(),
                MapInput::Disk { path: path.into() },
            ),
            Some(ResolvedAssetFile::Mix(entry)) => (
                entry.bytes.to_vec(),
                entry.source_archive.to_owned(),
                MapInput::Archive { name: name.into() },
            ),
            None => {
                let input = MapInput::Bundled { name: name.into() };
                let (bytes, origin) = read_map_input(install, &input, cancelled)?;
                (bytes, origin, input)
            }
        }
    };
    let mut scene = load_scene_bytes_controlled_with_sprite_mode(
        install,
        name,
        origin,
        bytes,
        started,
        SceneBuildOptions {
            profile: Default::default(),
            interactive,
        },
        cancelled,
    )?;
    scene.source.input = Some(input);
    Ok(scene)
}
pub fn load_scene_bytes(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    started: Instant,
) -> Result<MapScene> {
    load_scene_bytes_with_profile(
        install,
        name,
        origin,
        bytes,
        started,
        ra2_map_document::lighting::Profile::Normal,
    )
}

pub fn load_scene_bytes_interactive_controlled(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    started: Instant,
    profile: ra2_map_document::lighting::Profile,
    cancelled: &dyn Fn() -> bool,
) -> Result<MapScene> {
    load_scene_bytes_controlled_with_sprite_mode(
        install,
        name,
        origin,
        bytes,
        started,
        SceneBuildOptions {
            profile,
            interactive: true,
        },
        cancelled,
    )
}

#[derive(Clone, Copy)]
struct SceneBuildOptions {
    profile: ra2_map_document::lighting::Profile,
    interactive: bool,
}

fn load_scene_bytes_controlled_with_sprite_mode(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    started: Instant,
    options: SceneBuildOptions,
    cancelled: &dyn Fn() -> bool,
) -> Result<MapScene> {
    crate::work::checkpoint(cancelled)?;
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
    let parsing = Instant::now();
    let (source, map) = SourceMap::parse_with_assets(
        name.into(),
        origin,
        bytes,
        install.manager.ships_ares(),
        &install.manager,
    )?;
    let source_parse_ms = parsing.elapsed().as_secs_f64() * 1000.;
    let mut diagnostics = vec![Diagnostic {
        code: "EDITOR_PREVIEW",
        message: tr!(map.static_editor_preview_shp_vxl_picture).into(),
        cell: None,
    }];
    if let Ok(base) = &source.edit_base {
        let doc = ra2_map_document::document::MapDocument::new(base.clone());
        if let Err(error) = ra2_map_document::bridge_layers::Layers::read(&doc)
            .and_then(|layers| layers.validate(&doc))
        {
            diagnostics.push(Diagnostic {
                code: "VERA_BRIDGE_SPANS",
                message: format!("{error:#}"),
                cell: None,
            });
        }
    }
    let playfield = PlayfieldBounds::from_map_header(&map.header);
    if let Err(error) = install.activate_scenario_theater(&map) {
        diagnostics.push(Diagnostic {
            code: "UNSUPPORTED_THEATER",
            message: tr!(
                map.could_not_load_assets_theater_theater,
                theater = map.header.theater,
                error = format!("{error:#}")
            ),
            cell: None,
        });
        return Ok(MapScene {
            resolved: None,
            authored_bridge_decks: Default::default(),
            high_bridge_overlay_ids: Vec::new(),
            revision: install.revision.clone(),
            mission_resources: install.mission_resources(),
            mission_definitions: Arc::new(crate::mission_catalog::load(install)),
            visual: Default::default(),
            source,
            included_entities: vec![],
            terrain: Arc::new(TerrainLayer {
                bounds: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(60., 30.)),
                ..Default::default()
            }),
            diagnostics,
            elapsed_ms: started.elapsed().as_millis(),
            refresh_metrics: SceneRefreshMetrics {
                source_parse_ms,
                ..Default::default()
            },
            playfield,
            catalog: install.catalog.clone(),
            brushes: vec![],
            palette: Default::default(),
            sprites: Default::default(),
        });
    }
    crate::work::checkpoint(cancelled)?;
    let (scenario, scenario_reused) = scenario_catalog(install, &source, &map, cancelled)?;
    for (code, message) in scenario.warnings {
        diagnostics.push(Diagnostic {
            code,
            message,
            cell: None,
        });
    }
    let catalog = scenario.catalog;
    let palette = install.terrain_palette();
    let included_entities = included_entity_records(&source, &map);
    let sprite_plan = sprite_plan(&source, &map, &catalog, &included_entities);
    let sprite_started = Instant::now();
    let sprites = if options.interactive {
        install.map_sprite_palette_controlled(&catalog, &sprite_plan, cancelled)?
    } else {
        install.sprite_palette_controlled(&catalog, cancelled)?
    };
    let sprite_ms = sprite_started.elapsed().as_secs_f64() * 1000.;
    if sprites.building_variants_limited {
        diagnostics.push(Diagnostic {
            code: "BUILDING_APPEARANCE_BUDGET",
            message: tr!(map.building_appearance_budget_exceeded).into(),
            cell: None,
        });
    }
    let mut scene = MapScene {
        resolved: None,
        authored_bridge_decks: Default::default(),
        high_bridge_overlay_ids: Vec::new(),
        revision: install.revision.clone(),
        mission_resources: install.mission_resources(),
        mission_definitions: Arc::new(crate::mission_catalog::load(install)),
        visual: Default::default(),
        source,
        included_entities,
        terrain: Arc::new(TerrainLayer::default()),
        diagnostics,
        elapsed_ms: 0,
        refresh_metrics: SceneRefreshMetrics {
            source_parse_ms,
            scenario_catalog_reused: scenario_reused,
            sprite_palette_complete: sprites.complete,
            sprite_prepare_ms: sprite_ms,
            planned_object_types: sprite_plan.objects.len(),
            planned_overlay_frames: sprite_plan.overlay_frames.len(),
            ..Default::default()
        },
        playfield,
        catalog,
        sprites,
        brushes: palette.brushes.clone(),
        palette,
    };
    scene.rebuild_terrain(&map, install, options.profile, None, cancelled)?;
    scene.elapsed_ms = started.elapsed().as_millis();
    Ok(scene)
}
fn scenario_catalog(
    install: &Install,
    source: &SourceMap,
    map: &vera20k_core::map::map_file::MapFile,
    cancelled: &dyn Fn() -> bool,
) -> Result<(ra2_map_assets::scenario_cache::ScenarioCatalog, bool)> {
    install.scenario_catalog_controlled(&source.name, &map.ini, cancelled, || {
        let basic = map.ini.section_or_empty("Basic");
        let multiplayer = basic.read_bool("MultiplayerOnly", false);
        let extension = Path::new(&source.name)
            .extension()
            .and_then(|ext| ext.to_str());
        // Loose .yrm files are admitted by extension. Loose .mpr files
        // default MultiplayerOnly to true in the chooser when absent.
        let multiplayer_modes = multiplayer
            || extension.is_some_and(|ext| ext.eq_ignore_ascii_case("yrm"))
            || (basic.read_bool("MultiplayerOnly", true)
                && (extension.is_some_and(|ext| ext.eq_ignore_ascii_case("mpr"))
                    || basic.read_name("GameMode", 256).is_some()));
        let mut catalog = install.catalog.with_map_ini(&map.ini);
        let mut warnings = Vec::new();
        match ra2_map_assets::mission_resources::scenario_registries_with_art(
            &install.manager,
            &map.ini,
            multiplayer,
            None,
            None,
        ) {
            Ok(mut registries) => {
                let catalog = Arc::make_mut(&mut catalog);
                catalog.install_radar(registries.radar);
                let production = if multiplayer_modes {
                    ra2_map_assets::mission_resources::include_multiplayer_production_types(
                        &install.manager,
                        &map.ini,
                        Arc::make_mut(&mut registries.production_inventory),
                    )
                } else {
                    Ok(())
                };
                catalog.production_inventory = match production {
                    Ok(()) => Some(registries.production_inventory),
                    Err(error) => {
                        warnings.push((
                            "PRODUCTION_REGISTRY",
                            tr!(
                                map.could_not_read_multiplayer_production_types,
                                error = error
                            ),
                        ));
                        None
                    }
                };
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
            Err(error) => {
                let catalog = Arc::make_mut(&mut catalog);
                catalog.production_inventory = None;
                catalog.infantry_appearances.clear();
                catalog.aircraft_appearances.clear();
                catalog.vehicle_appearances.clear();
                catalog.building_appearances.clear();
                catalog.shp_vehicle_turrets.clear();
                catalog.shp_vehicle_body_frames.clear();
                catalog.alternate_theater_shps.clear();
                catalog.water_images.clear();
                catalog.mission_country_indices.clear();
                catalog.mission_country_names.clear();
                catalog.mission_type_orders.clear();
                catalog.mission_vehicle_templates.clear();
                warnings.push((
                    "MISSION_REGISTRY",
                    tr!(map.could_not_map_native_mission_resource, error = error),
                ));
            }
        }
        Ok(ra2_map_assets::scenario_cache::ScenarioCatalog { catalog, warnings })
    })
}

/// Cargo has no placed map records. Prepare up to one row per ship before
/// publishing the scene so the bay works even while the catalog is loading.
pub(crate) fn cargo_sprites(
    map: &vera20k_core::map::map_file::MapFile,
    catalog: &catalog::Catalog,
) -> ra2_map_assets::sprites::SpritePlan {
    use vera20k_core::sim::dropship_loadout::{MAX_DROPSHIPS, SLOTS_PER_DROPSHIP};
    let general = map.ini.section_or_empty("General");
    let mut plan = ra2_map_assets::sprites::SpritePlan::default();
    for ship in 1..=MAX_DROPSHIPS {
        let cargo = ["Fixed", "Initial"]
            .into_iter()
            .filter_map(|role| general.read_name(&format!("Dropship{ship}{role}Units"), 512))
            .flat_map(|value| value.split(','))
            .filter(|id| !id.trim().is_empty())
            .take(SLOTS_PER_DROPSHIP);
        for id in cargo {
            if let Some((section, canonical)) = catalog.loadout_unit(id.trim()) {
                plan.objects
                    .insert((section.to_owned(), canonical.to_owned()));
            }
        }
    }
    plan
}

pub(crate) fn sprite_plan(
    source: &SourceMap,
    map: &vera20k_core::map::map_file::MapFile,
    catalog: &catalog::Catalog,
    included: &[(u64, ra2_map_document::document::Record)],
) -> ra2_map_assets::sprites::SpritePlan {
    use ra2_map_document::document::MapDocument;
    let mut plan = cargo_sprites(map, catalog);
    let mut add_record = |record: &ra2_map_document::document::Record| {
        let id = record.type_id();
        if let Some(resolved) = catalog.object_types.get(&record.section).and_then(|ids| {
            ids.iter()
                .find(|candidate| candidate.eq_ignore_ascii_case(&id))
        }) {
            plan.objects
                .insert((record.section.clone(), resolved.clone()));
        }
    };
    if let Ok(base) = &source.edit_base {
        let doc = MapDocument::new(base.clone());
        for record in doc.records().values() {
            add_record(record);
        }
        if let Ok(layers) = ra2_map_document::bridge_layers::Layers::read(&doc) {
            for (at, id, state, _) in layers.art() {
                if let Some(name) = catalog.overlays.get(usize::from(id)) {
                    plan.overlay_frames
                        .insert((name.clone(), overlay_sprite_frame(true, state, at)));
                }
            }
        }
    }
    for (_, record) in included {
        add_record(record);
    }
    for overlay in &map.overlays {
        let Some(name) = catalog.overlays.get(usize::from(overlay.overlay_id)) else {
            continue;
        };
        if overlay.overlay_id == NO_OVERLAY_ID {
            continue;
        }
        let high_bridge =
            vera20k_core::rules::overlay_types::is_high_bridge_index(overlay.overlay_id)
                && ["BRIDGE1", "BRIDGEB1", "BRIDGE2", "BRIDGEB2"]
                    .iter()
                    .any(|candidate| name.eq_ignore_ascii_case(candidate));
        let frame = overlay_sprite_frame(high_bridge, overlay.frame, [overlay.rx, overlay.ry]);
        plan.overlay_frames.insert((name.clone(), frame));
    }
    plan
}

pub(crate) fn overlay_sprite_frame(high_bridge: bool, state: u8, at: [u16; 2]) -> u8 {
    if high_bridge && (state == 0 || state == 9) {
        state
            + [0, 1, 2, 3, 3, 2, 1, 0, 2, 3, 0, 1, 1, 0, 3, 2]
                [usize::from((at[1] & 3) * 4 + (at[0] & 3))]
    } else {
        state
    }
}

pub fn load_scene_bytes_with_profile(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    started: Instant,
    profile: ra2_map_document::lighting::Profile,
) -> Result<MapScene> {
    load_scene_bytes_controlled(install, name, origin, bytes, started, profile, &|| false)
}
pub fn load_scene_bytes_controlled(
    install: &mut Install,
    name: &str,
    origin: String,
    bytes: Vec<u8>,
    started: Instant,
    profile: ra2_map_document::lighting::Profile,
    cancelled: &dyn Fn() -> bool,
) -> Result<MapScene> {
    load_scene_bytes_controlled_with_sprite_mode(
        install,
        name,
        origin,
        bytes,
        started,
        SceneBuildOptions {
            profile,
            interactive: false,
        },
        cancelled,
    )
}

pub(crate) fn included_entity_records(
    source: &SourceMap,
    map: &vera20k_core::map::map_file::MapFile,
) -> Vec<(u64, ra2_map_document::document::Record)> {
    use ra2_map_document::document::Record;
    use std::collections::HashMap;
    use vera20k_core::map::entities::{EntityCategory, MapEntity};

    fn as_record(entity: &MapEntity, index: usize) -> Record {
        let section = match entity.category {
            EntityCategory::Unit => "Units",
            EntityCategory::Infantry => "Infantry",
            EntityCategory::Structure => "Structures",
            EntityCategory::Aircraft => "Aircraft",
        };
        let fields = match entity.category {
            EntityCategory::Unit => vec![
                entity.owner.clone(),
                entity.type_id.clone(),
                entity.health.to_string(),
                entity.cell_x.to_string(),
                entity.cell_y.to_string(),
                entity.facing.to_string(),
                String::new(),
                entity.trigger_tag.clone().unwrap_or_default(),
                entity.veterancy.map_or_else(String::new, |n| n.to_string()),
                entity.group.to_string(),
                i32::from(entity.high).to_string(),
                entity.follows.map_or_else(String::new, |n| n.to_string()),
                i32::from(entity.recruitable_a).to_string(),
                i32::from(entity.recruitable_b).to_string(),
            ],
            EntityCategory::Aircraft => vec![
                entity.owner.clone(),
                entity.type_id.clone(),
                entity.health.to_string(),
                entity.cell_x.to_string(),
                entity.cell_y.to_string(),
                entity.facing.to_string(),
                String::new(),
                entity.trigger_tag.clone().unwrap_or_default(),
                entity.veterancy.map_or_else(String::new, |n| n.to_string()),
                entity.group.to_string(),
                i32::from(entity.recruitable_a).to_string(),
                i32::from(entity.recruitable_b).to_string(),
            ],
            EntityCategory::Infantry => vec![
                entity.owner.clone(),
                entity.type_id.clone(),
                entity.health.to_string(),
                entity.cell_x.to_string(),
                entity.cell_y.to_string(),
                entity.sub_cell.to_string(),
                String::new(),
                entity.facing.to_string(),
                entity.trigger_tag.clone().unwrap_or_default(),
                entity.veterancy.map_or_else(String::new, |n| n.to_string()),
                entity.group.to_string(),
                i32::from(entity.high).to_string(),
                i32::from(entity.recruitable_a).to_string(),
                i32::from(entity.recruitable_b).to_string(),
            ],
            EntityCategory::Structure => {
                let columns = &entity.structure_columns;
                let mut fields = vec![
                    entity.owner.clone(),
                    entity.type_id.clone(),
                    entity.health.to_string(),
                    entity.cell_x.to_string(),
                    entity.cell_y.to_string(),
                    entity.facing.to_string(),
                    entity.trigger_tag.clone().unwrap_or_default(),
                    i32::from(entity.structure_ai_sellable).to_string(),
                    "0".to_owned(),
                    i32::from(entity.structure_online).to_string(),
                    columns.upgrade_count.to_string(),
                    columns.light_behaviour.to_string(),
                ];
                fields.extend(
                    columns
                        .upgrade_tokens
                        .iter()
                        .map(|token| token.clone().unwrap_or_default()),
                );
                fields.push(i32::from(entity.structure_ai_repairable).to_string());
                fields
            }
        };
        // Stable synthetic keys/IDs are used only inside the render cache; the
        // corresponding draws have no picking owner and cannot enter edits.
        let value = fields.join(",").into_bytes();
        Record {
            section: section.to_owned(),
            key: format!("@included-{index}"),
            value,
            coordinate_radix: 1000,
            derelict: entity.structure_columns.derelict,
        }
    }

    fn identity(record: &Record) -> Option<String> {
        let fields = record.fields();
        let facing = fields.get(if record.section == "Infantry" { 7 } else { 5 })?;
        Some(format!(
            "{}|{}|{}|{}|{}|{}|{}",
            record.section,
            fields.first()?,
            fields.get(1)?,
            fields.get(2)?,
            fields.get(3)?,
            fields.get(4)?,
            facing,
        ))
    }

    let Ok(base) = &source.edit_base else {
        return Vec::new();
    };
    let mut physical = HashMap::<String, usize>::new();
    for record in base.records.values() {
        if let Some(identity) = identity(record) {
            *physical.entry(identity).or_default() += 1;
        }
    }
    let mut included = Vec::new();
    for entity in &map.entities {
        let record = as_record(entity, included.len());
        if let Some(identity) = identity(&record)
            && let Some(count) = physical.get_mut(&identity)
            && *count > 0
        {
            *count -= 1;
            continue;
        }
        let id = u64::MAX - included.len() as u64;
        included.push((id, record));
    }
    included
}

impl MapScene {
    pub(crate) fn rebuild_terrain(
        &mut self,
        map: &vera20k_core::map::map_file::MapFile,
        install: &Install,
        profile: ra2_map_document::lighting::Profile,
        previous: Option<&Self>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        self.diagnostics.retain(|d| {
            !matches!(
                d.code,
                "OUTSIDE_SIZE" | "INVALID_TILE_ID" | "MISSING_TILE" | "NO_RENDERABLE_TERRAIN"
            )
        });
        for cell in &map.cells {
            if !playfield::size_diamond_contains(
                map.header.width as i32,
                map.header.height as i32,
                (cell.rx as i16, cell.ry as i16),
            ) && self
                .diagnostics
                .iter()
                .filter(|d| d.code == "OUTSIDE_SIZE")
                .count()
                < 16
            {
                self.diagnostics.push(Diagnostic {
                    code: "OUTSIDE_SIZE",
                    message: tr!(map.cell_outside_size_diamond_hidden_browser).into(),
                    cell: Some([cell.rx, cell.ry]),
                });
            }
        }
        let mut selector_cache =
            vera20k_core::map::tile_variant_selector::TileVariantSelectorCache::default();
        let mut rng = vera20k_core::sim::rng::SimRng::new(0);
        let mut random = || rng.next_u32();
        let mut fill = |low, _high| low;
        let mut selector = selector_cache.begin_load(&mut random);
        // The engine admits these stamps only when the overlay has an SHP
        // or a CellAnim. Keep the same gate for additions in region previews.
        let registry = &self.catalog.radar.overlays;
        self.high_bridge_overlay_ids = [24, 25, 237, 238]
            .into_iter()
            .filter(|&id| {
                registry
                    .flags(id)
                    .is_some_and(|flags| flags.cell_anim.is_some())
                    || registry.name(id).is_some_and(|name| {
                        vera20k_core::rules::effect_asset_catalog::load_overlay_shape(
                            &install.manager,
                            registry,
                            name,
                            install.theater.extension,
                            &map.header.theater,
                        )
                        .is_some()
                    })
            })
            .collect();
        let resolving = Instant::now();
        let resolved = ResolvedTerrainGrid::build_with_variant_selector(
            map,
            Some(&install.theater),
            Some(&install.manager),
            None,
            Some(&self.catalog.radar.overlays),
            None,
            false,
            0,
            &mut fill,
            &mut selector,
        );
        self.refresh_metrics.resolved_terrain_ms = resolving.elapsed().as_secs_f64() * 1000.;
        self.refresh_metrics.resolved_cells = resolved.cells().len();
        crate::work::checkpoint(cancelled)?;
        let projecting = Instant::now();
        let mut grid = terrain::build_terrain_grid_from_resolved(&resolved, None);
        grid.cells.retain(|c| {
            playfield::size_diamond_contains(
                map.header.width as i32,
                map.header.height as i32,
                (c.rx as i16, c.ry as i16),
            )
        });
        self.refresh_metrics.terrain_grid_ms = projecting.elapsed().as_secs_f64() * 1000.;
        self.refresh_metrics.projected_cells = grid.cells.len();
        let terrain_heights_unchanged = previous.is_some_and(|old| {
            old.cells.len() == grid.cells.len()
                && old.cells.iter().zip(&grid.cells).all(|(before, after)| {
                    before.rx == after.rx && before.ry == after.ry && before.z == after.z
                })
        });
        let mut needed: HashSet<_> = grid.cells.iter().map(MapScene::key).collect();
        needed.extend(install.catalog.defaults.iter().copied());
        let mut frozen_shores = HashMap::new();
        if resolved.uses_bundled_ice() {
            let ids = vera20k_core::map::rmg::TileIds::from_keys(&install.theater.rmg_tiles);
            for cell in &grid.cells {
                if let Some(tile_id) =
                    crate::ice_tools::frozen_bank_art(&resolved, &ids, [cell.rx, cell.ry])
                {
                    let snow = TileKey {
                        tile_id,
                        sub_tile: 0,
                        variant: 0,
                    };
                    frozen_shores.insert([cell.rx, cell.ry], snow);
                    needed.insert(snow);
                }
            }
        }
        // Diagnose authored choices before core's ClearTile fallback hides them.
        // Raw -1 must cross LastTilesInSet translation before sentinel admission.
        let mut authored = HashMap::new();
        let mut invalid_ids = HashSet::new();
        for cell in &map.cells {
            let tile = install
                .theater
                .lookup
                .translate_legacy_map_tile_index(cell.tile_index);
            if tile == -1 || tile == 0xFFFF {
                continue;
            }
            if tile < 0 || tile as usize >= install.theater.lookup.len() {
                if invalid_ids.len() < 16 && invalid_ids.insert(tile) {
                    self.diagnostics.push(Diagnostic {
                        code: "INVALID_TILE_ID",
                        message: tr!(
                            map.original_terrain_index_original_resolves,
                            original = cell.tile_index,
                            tile = tile
                        ),
                        cell: Some([cell.rx, cell.ry]),
                    });
                }
                continue;
            }
            authored
                .entry(TileKey {
                    tile_id: tile as u16,
                    sub_tile: cell.sub_tile,
                    variant: 0,
                })
                .or_insert([cell.rx, cell.ry]);
        }
        let all_needed: HashSet<_> = needed
            .union(&authored.keys().copied().collect())
            .copied()
            .collect();
        let missing = all_needed
            .iter()
            .filter(|key| !previous.is_some_and(|old| old.images.contains_key(key)))
            .copied()
            .collect();
        let decoding_images = Instant::now();
        let decoded_images = theater::load_tile_images(
            &install.manager,
            &install.theater.lookup,
            &install.theater.iso_palette,
            &missing,
        );
        self.refresh_metrics.tile_image_decode_ms = decoding_images.elapsed().as_secs_f64() * 1000.;
        self.refresh_metrics.decoded_images = decoded_images.len();
        let mut images: HashMap<TileKey, Arc<TileImage>> = decoded_images
            .into_iter()
            .map(|(key, image)| (key, Arc::new(image)))
            .collect();
        if let Some(old) = previous {
            images.extend(
                old.images
                    .iter()
                    .filter(|(key, _)| all_needed.contains(key))
                    .map(|(&key, image)| (key, image.clone())),
            );
        }
        for key in all_needed
            .iter()
            .filter(|key| !images.contains_key(key))
            .take(64)
        {
            self.diagnostics.push(Diagnostic {
                code: "MISSING_TILE",
                message: tr!(
                    map.undecoded_terrain_tile_sub_variant_variant,
                    tile = key.tile_id,
                    sub = key.sub_tile,
                    variant = key.variant,
                    file = install
                        .theater
                        .lookup
                        .filename(i32::from(key.tile_id))
                        .unwrap_or(tr!(map.no_filename))
                ),
                cell: authored.get(key).copied().or_else(|| {
                    grid.cells
                        .iter()
                        .find(|c| MapScene::key(c) == *key)
                        .map(|c| [c.rx, c.ry])
                }),
            });
        }
        images.retain(|key, _| needed.contains(key));
        self.refresh_metrics.reused_images = previous.map_or(0, |old| {
            images
                .iter()
                .filter(|(key, image)| {
                    old.images
                        .get(key)
                        .is_some_and(|prior| Arc::ptr_eq(prior, image))
                })
                .count()
        });
        let images = Arc::new(images);
        self.refresh_metrics.image_keys = images.len();
        let measuring_bounds = Instant::now();
        let mut bounds = egui::Rect::NOTHING;
        for c in &grid.cells {
            if let Some(image) = images.get(&MapScene::key(c)) {
                bounds = bounds.union(egui::Rect::from_min_size(
                    egui::pos2(
                        c.screen_x + image.offset_x as f32,
                        c.screen_y + image.offset_y as f32,
                    ),
                    egui::vec2(image.width as f32, image.height as f32),
                ));
            }
        }
        if !bounds.is_finite() {
            self.diagnostics.push(Diagnostic {
                code: "NO_RENDERABLE_TERRAIN",
                message: tr!(map.no_tmp_terrain_displayed_check_asset).into(),
                cell: None,
            });
            bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(60., 30.));
        }
        self.refresh_metrics.bounds_ms = measuring_bounds.elapsed().as_secs_f64() * 1000.;
        let diff_started = Instant::now();
        self.refresh_metrics.changed_projection_cells = previous
            .map(|old| changed_projection_cells(&old.cells, &grid.cells))
            .unwrap_or(grid.cells.len());
        self.refresh_metrics.terrain_diff_ms = diff_started.elapsed().as_secs_f64() * 1000.;
        self.cells = grid.cells.into();
        self.frozen_shores = Arc::new(frozen_shores);
        self.images = images;
        self.bounds = bounds;
        let indexing = Instant::now();
        self.index_pixels(previous);
        self.refresh_metrics.pick_index_ms = indexing.elapsed().as_secs_f64() * 1000.;
        self.refresh_metrics.pick_buckets = self.buckets.len();
        // Terrain-dependent appearances must see this grid during the initial
        // visual build and after a terrain edit, before the scene is published.
        let resolved = Arc::new(resolved);
        // Keep resolved anchor heights for previews while the next terrain
        // snapshot is pending. Map load owns bridgehead recognition.
        self.authored_bridge_decks = Arc::new(
            map.overlays
                .iter()
                .filter_map(|overlay| {
                    let id = overlay.overlay_id;
                    vera20k_core::map::bridge_facts::high_bridge_stamp_for_overlay(id)?;
                    if !crate::bridge_tools::standard_overlay(self, id) {
                        return None;
                    }
                    let deck =
                        resolved.corrected_high_bridge_deck_level((overlay.rx, overlay.ry))?;
                    Some(([overlay.rx, overlay.ry], (id, deck)))
                })
                .collect(),
        );
        self.resolved = Some(resolved.clone());
        let projecting_visuals = Instant::now();
        self.visual = Arc::new(crate::visual::VisualScene::build_cached(
            self,
            install,
            &resolved,
            profile,
            previous.map(|old| {
                if terrain_heights_unchanged {
                    crate::visual::SceneReuse::TerrainSameHeights(&old.visual)
                } else {
                    crate::visual::SceneReuse::Terrain(&old.visual)
                }
            }),
            cancelled,
        )?);
        self.refresh_metrics.visual_projection_ms =
            projecting_visuals.elapsed().as_secs_f64() * 1000.;
        self.capture_visual_metrics(previous);
        Ok(())
    }
}

fn changed_projection_cells(old: &[TerrainCell], new: &[TerrainCell]) -> usize {
    let mut previous: HashMap<_, _> = old.iter().map(|cell| ((cell.rx, cell.ry), cell)).collect();
    let mut changed = 0;
    for cell in new {
        match previous.remove(&(cell.rx, cell.ry)) {
            Some(before) if same_projection_cell(before, cell) => {}
            _ => changed += 1,
        }
    }
    changed + previous.len()
}

fn pixel_bucket_keys(rect: egui::Rect) -> Vec<PixelBucketKey> {
    let min_x = (rect.min.x / 128.).floor() as i32;
    let max_x = (rect.max.x / 128.).floor() as i32;
    let min_y = (rect.min.y / 128.).floor() as i32;
    let max_y = (rect.max.y / 128.).floor() as i32;
    (min_y..=max_y)
        .flat_map(|y| (min_x..=max_x).map(move |x| (x, y)))
        .collect()
}

fn same_cell_image(old: &MapScene, new: &MapScene, a: &TerrainCell, b: &TerrainCell) -> bool {
    let old_image = old.images.get(&old.draw_key(a));
    let new_image = new.images.get(&new.draw_key(b));
    match (old_image, new_image) {
        (Some(old), Some(new)) => Arc::ptr_eq(old, new),
        (None, None) => true,
        _ => false,
    }
}

fn same_projection_cell(a: &TerrainCell, b: &TerrainCell) -> bool {
    a.screen_x.to_bits() == b.screen_x.to_bits()
        && a.screen_y.to_bits() == b.screen_y.to_bits()
        && a.tile_id == b.tile_id
        && a.sub_tile == b.sub_tile
        && a.z == b.z
        && a.rx == b.rx
        && a.ry == b.ry
        && a.variant == b.variant
        && a.tint.map(f32::to_bits) == b.tint.map(f32::to_bits)
        && a.radar_left == b.radar_left
        && a.radar_right == b.radar_right
}

#[cfg(test)]
mod input_tests;
#[cfg(test)]
mod tests;
