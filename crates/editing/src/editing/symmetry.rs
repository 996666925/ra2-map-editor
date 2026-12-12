//! Symmetry configuration and map-specific reflection rules.
use super::{Cell, MapScene, Tool, tunnel_edit};
use crate::{
    document::{MapDocument, Record, Target, TerrainValue, Value},
    i18n::tr,
};
use ra2_map_scene::{placement, terrain_tools};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum SymmetryMode {
    #[default]
    Off,
    Horizontal,
    Vertical,
}

/// Stores independent axis offsets and keeps them within the active map's
/// dimensions. The editor retains its public `symmetry` field as a facade.
#[derive(Default)]
pub(super) struct SymmetryOffsets([i16; 2]);

pub(super) struct ApplyContext<'a> {
    pub(super) document: &'a mut MapDocument,
    pub(super) scene: &'a MapScene,
    pub(super) records: &'a BTreeMap<u64, Record>,
    pub(super) mode: SymmetryMode,
    pub(super) offset: i16,
    pub(super) operation: Tool,
    pub(super) allow_overlap: bool,
    pub(super) auto_walls: bool,
}

impl SymmetryOffsets {
    pub(super) fn slot_limit(scene: &MapScene, mode: SymmetryMode) -> Option<(usize, i16)> {
        let header = &scene.source.header;
        match mode {
            SymmetryMode::Off => None,
            SymmetryMode::Horizontal => Some((0, (header.height as i16 - 1).max(0))),
            SymmetryMode::Vertical => Some((1, (header.width as i16 - 1).max(0))),
        }
    }

    pub(super) fn offset(&self, scene: &MapScene, mode: SymmetryMode) -> i16 {
        Self::slot_limit(scene, mode).map_or(0, |(slot, limit)| self.0[slot].clamp(-limit, limit))
    }

    pub(super) fn set(&mut self, scene: &MapScene, mode: SymmetryMode, offset: i16) {
        if let Some((slot, limit)) = Self::slot_limit(scene, mode) {
            self.0[slot] = offset.clamp(-limit, limit);
        }
    }
}

/// Coordinates used for both cell reflection and the editor's painted axis.
pub(super) fn axis_coordinate(scene: &MapScene, mode: SymmetryMode, offset: i16) -> Option<i32> {
    let header = &scene.source.header;
    match mode {
        SymmetryMode::Off => None,
        SymmetryMode::Horizontal => {
            Some(header.width as i32 + header.height as i32 + i32::from(offset))
        }
        SymmetryMode::Vertical => Some(i32::from(offset)),
    }
}

pub(super) fn mirror_cell(
    scene: &MapScene,
    [x, y]: Cell,
    mode: SymmetryMode,
    offset: i16,
) -> Option<Cell> {
    let axis = axis_coordinate(scene, mode, offset)?;
    let (x, y) = (i32::from(x), i32::from(y));
    let (x, y) = match mode {
        SymmetryMode::Off => return None,
        SymmetryMode::Horizontal => (axis - y, axis - x),
        SymmetryMode::Vertical => (y + axis, x - axis),
    };
    grid_cell(scene, x, y)
}

fn grid_cell(scene: &MapScene, x: i32, y: i32) -> Option<Cell> {
    let grid = 0..i32::from(scene.source.header.cell_grid().side());
    if !grid.contains(&x) || !grid.contains(&y) {
        return None;
    }
    vera20k_core::map::playfield::size_diamond_contains(
        scene.source.header.width as i32,
        scene.source.header.height as i32,
        (x as i16, y as i16),
    )
    .then_some([x as u16, y as u16])
}

fn directional_terrain(scene: &MapScene, tile: u16) -> bool {
    use ra2_map_assets::terrain_library::TerrainCategory;
    scene.palette.groups.get(&tile).is_some_and(|group| {
        matches!(
            group.category,
            TerrainCategory::Cliff
                | TerrainCategory::Ramp
                | TerrainCategory::Road
                | TerrainCategory::Shore
                | TerrainCategory::Bridge
                | TerrainCategory::Tunnel
        )
    })
}

/// Reflects a directional terrain template as a whole, selecting a matching
/// template in the same tileset group and preserving each occupied cell's
/// relative height.
pub(super) fn mirror_terrain_value(
    scene: &MapScene,
    value: TerrainValue,
    at: Cell,
    mirrored: Cell,
    symmetry: SymmetryMode,
    offset: i16,
) -> Option<TerrainValue> {
    let Some(&source_tile) = scene.palette.raw_ids.get(&value.tile) else {
        return Some(value);
    };
    let Some(source_group) = scene.palette.groups.get(&source_tile) else {
        return Some(value);
    };
    if !directional_terrain(scene, source_tile) {
        return Some(value);
    }
    let source_template = scene.palette.templates.get(&(source_tile, 0))?;
    let source_width = usize::from(source_template.width);
    if source_width == 0 || source_template.cells.len() % source_width != 0 {
        return None;
    }
    let source_sub = usize::from(value.sub);
    let Some(Some(source_part)) = source_template.cells.get(source_sub) else {
        return None;
    };
    let source_x = source_sub % source_width;
    let source_y = source_sub / source_width;
    let (origin_x, origin_y) = (
        at[0].checked_sub(source_x as u16)?,
        at[1].checked_sub(source_y as u16)?,
    );
    let mut reflected = Vec::new();
    for (sub, part) in source_template.cells.iter().enumerate() {
        let Some(part) = part else { continue };
        let source_at = [
            origin_x.checked_add((sub % source_width) as u16)?,
            origin_y.checked_add((sub / source_width) as u16)?,
        ];
        let target_at = mirror_cell(scene, source_at, symmetry, offset)?;
        let side = scene.source.header.cell_grid().side();
        if target_at[0] >= side
            || target_at[1] >= side
            || !vera20k_core::map::playfield::size_diamond_contains(
                scene.source.header.width as i32,
                scene.source.header.height as i32,
                (target_at[0] as i16, target_at[1] as i16),
            )
        {
            return None;
        }
        reflected.push((sub, part.height, target_at));
    }
    let min_x = reflected.iter().map(|(_, _, at)| at[0]).min()?;
    let min_y = reflected.iter().map(|(_, _, at)| at[1]).min()?;
    let max_x = reflected.iter().map(|(_, _, at)| at[0]).max()?;
    let max_y = reflected.iter().map(|(_, _, at)| at[1]).max()?;
    let target_width = usize::from(max_x - min_x) + 1;
    let target_height = usize::from(max_y - min_y) + 1;
    let mut mappings = Vec::with_capacity(reflected.len());
    let mut used_subtiles = BTreeSet::new();
    for (sub, source_height, target_at) in reflected {
        let target_sub =
            usize::from(target_at[1] - min_y) * target_width + usize::from(target_at[0] - min_x);
        if !used_subtiles.insert(target_sub) {
            return None;
        }
        mappings.push((sub, source_height, target_sub, target_at));
    }
    let source_occupancy = source_template
        .cells
        .iter()
        .filter(|cell| cell.is_some())
        .count();
    let mut candidates: Vec<_> = scene
        .palette
        .templates
        .iter()
        .filter_map(|(&(candidate_tile, variant), template)| {
            let group = scene.palette.groups.get(&candidate_tile)?;
            (variant == 0
                && group.category == source_group.category
                && group.id == source_group.id
                && usize::from(template.width) == target_width
                && template.width > 0
                && template.cells.len() / usize::from(template.width) == target_height
                && template.cells.iter().filter(|cell| cell.is_some()).count() == source_occupancy
                && mappings.iter().all(|(_, source_height, target_sub, _)| {
                    template
                        .cells
                        .get(*target_sub)
                        .and_then(|cell| *cell)
                        .is_some_and(|target_part| target_part.height == *source_height)
                })
                && scene
                    .palette
                    .raw_ids
                    .values()
                    .any(|&id| id == candidate_tile)
                && mappings.iter().all(|(_, _, target_sub, _)| {
                    u8::try_from(*target_sub).ok().is_some_and(|sub_tile| {
                        scene
                            .palette
                            .images
                            .contains_key(&vera20k_core::map::theater::TileKey {
                                tile_id: candidate_tile,
                                sub_tile,
                                variant: 0,
                            })
                    })
                }))
            .then_some((candidate_tile, template))
        })
        .collect();
    candidates.sort_by_key(|(candidate_tile, _)| (*candidate_tile != source_tile, *candidate_tile));
    let (target_tile, target_template) = candidates.into_iter().next()?;
    let (target_sub, target_at) = mappings
        .iter()
        .find_map(|(sub, _, target_sub, target_at)| {
            (*sub == source_sub).then_some((*target_sub, *target_at))
        })?;
    if target_at != mirrored {
        return None;
    }
    let raw_tile = scene
        .palette
        .raw_ids
        .iter()
        .find_map(|(&raw, &tile)| (tile == target_tile).then_some(raw))?;
    let target_part = target_template
        .cells
        .get(target_sub)
        .and_then(|part| *part)?;
    let level = value
        .level
        .checked_sub(source_part.height)?
        .checked_add(target_part.height)?;
    Some(TerrainValue {
        tile: raw_tile,
        sub: u8::try_from(target_sub).ok()?,
        level,
        ..value
    })
}

/// Applies the edits recorded by a document transaction to their reflected
/// targets. This owns symmetry's write policy; the Editor only captures the
/// operation and forwards any user-facing warning.
pub(super) fn apply_pending(context: ApplyContext<'_>) -> Option<String> {
    let ApplyContext {
        document,
        scene,
        records,
        mode,
        offset,
        operation,
        allow_overlap,
        auto_walls,
    } = context;
    if mode == SymmetryMode::Off {
        return None;
    }
    let mut status = None;
    let targets: Vec<_> = document.pending_targets().cloned().collect();
    if let Err(error) = tunnel_edit::mirror_created_routes(document, &targets, |cell| {
        mirror_cell(scene, cell, mode, offset)
    }) {
        status = Some(tr!("对称隧道路径未能写入：{error}", error = error));
    }

    let mut wall_cells = BTreeSet::new();
    // Never overwrite another explicit edit from this same gesture. Its value
    // as authored, not a just-mirrored value, is the source.
    let authored: BTreeSet<_> = targets.iter().collect();
    for target in targets.iter().cloned() {
        match target {
            Target::Terrain(at) => {
                let Some(mirrored) = mirror_cell(scene, at, mode, offset) else {
                    continue;
                };
                if mirrored == at
                    || authored.contains(&Target::Terrain(mirrored))
                    || document.check_cell(mirrored).is_err()
                {
                    continue;
                }
                let Some(source_value) = document.terrain(at) else {
                    continue;
                };
                let Some(value) =
                    mirror_terrain_value(scene, source_value, at, mirrored, mode, offset)
                        .map(Value::Terrain)
                else {
                    status = Some(
                        tr!("该方向性地形模板无法沿当前对称轴完整映射，已跳过以避免损坏模板。")
                            .into(),
                    );
                    continue;
                };
                if let Err(error) = document.set(Target::Terrain(mirrored), Some(value)) {
                    status = Some(tr!("对称地形未能写入：{error}", error = error));
                }
            }
            Target::Overlay(at) => {
                let Some(mirrored) = mirror_cell(scene, at, mode, offset) else {
                    continue;
                };
                if mirrored == at
                    || authored.contains(&Target::Overlay(mirrored))
                    || document.check_cell(mirrored).is_err()
                {
                    continue;
                }
                let (id, frame) = document.overlay(at);
                if let Err(error) =
                    document.set(Target::Overlay(mirrored), Some(Value::Overlay(id, frame)))
                {
                    status = Some(tr!("对称覆盖物未能写入：{error}", error = error));
                }
            }
            Target::Record(id) => {
                if matches!(operation, Tool::Move | Tool::Waypoint)
                    && let Some(original) = records.get(&id)
                    && let Some(original_cell) = original.cell()
                    && let Some(mirrored_original_cell) =
                        mirror_cell(scene, original_cell, mode, offset)
                    && let Some(current) = document.record(id)
                    && let Some(current_cell) = current.cell()
                    && let Some(mirrored_current_cell) =
                        mirror_cell(scene, current_cell, mode, offset)
                    && mirrored_original_cell != original_cell
                {
                    let counterpart = records.iter().find_map(|(pair_id, candidate)| {
                        (*pair_id != id
                            && candidate.section == original.section
                            && (original.section == "Waypoints"
                                || candidate.type_id() == original.type_id())
                            && candidate.cell() == Some(mirrored_original_cell))
                        .then_some(*pair_id)
                    });
                    let mirrored_template = counterpart
                        .and_then(|pair_id| document.record(pair_id).cloned())
                        .or_else(|| Some(current.clone()));
                    if let Some(mirrored_template) = mirrored_template
                        && let Ok(mirrored_record) = mirrored_template.moved(mirrored_current_cell)
                    {
                        let ignored: BTreeSet<_> = counterpart.into_iter().collect();
                        let valid = placement::validate(
                            document,
                            scene,
                            std::slice::from_ref(&mirrored_record),
                            &ignored,
                            allow_overlap,
                            &BTreeMap::new(),
                        )
                        .is_ok();
                        if valid {
                            if auto_walls && original.section == "Structures" {
                                if let Ok(cells) = placement::footprint(scene, original) {
                                    wall_cells.extend(cells);
                                }
                                if let Ok(cells) = placement::footprint(scene, &mirrored_record) {
                                    wall_cells.extend(cells);
                                }
                            }
                            if let Some(pair_id) = counterpart {
                                let _ = document.set(
                                    Target::Record(pair_id),
                                    Some(Value::Record(mirrored_record)),
                                );
                            } else {
                                let _ = document.insert_record(mirrored_record);
                            }
                        }
                    }
                    continue;
                }
                if matches!(operation, Tool::RegionMove | Tool::Erase)
                    && document.record(id).is_none()
                {
                    if let Some(old) = records.get(&id)
                        && let Some(at) = old.cell()
                        && let Some(mirrored) = mirror_cell(scene, at, mode, offset)
                        && mirrored != at
                        && let Some((pair_id, _)) = records.iter().find(|(pair_id, candidate)| {
                            **pair_id != id
                                && candidate.section == old.section
                                && candidate.type_id() == old.type_id()
                                && candidate.cell() == Some(mirrored)
                        })
                    {
                        if auto_walls
                            && old.section == "Structures"
                            && let Ok(cells) = placement::footprint(scene, old)
                        {
                            wall_cells.extend(cells);
                        }
                        let _ = document.set(Target::Record(*pair_id), None);
                    }
                    continue;
                }
                let Some((record, mirrored)) = (|| {
                    if document.base.records.contains_key(&id)
                        && !matches!(operation, Tool::Move | Tool::Waypoint)
                    {
                        return None;
                    }
                    let record = document.record(id)?.clone();
                    let at = record.cell()?;
                    let mirrored = mirror_cell(scene, at, mode, offset)?;
                    (mirrored != at).then_some((record, mirrored))
                })() else {
                    continue;
                };
                let Ok(mut mirrored_record) = record.moved(mirrored) else {
                    continue;
                };
                if mirrored_record.section == "Waypoints" {
                    let used: BTreeSet<u32> = document
                        .record_iter()
                        .filter(|(_, row)| row.section == "Waypoints")
                        .filter_map(|(_, row)| row.key.parse().ok())
                        .collect();
                    let Some(next_index) = (0
                        ..=ra2_map_document::mission::schema::MAX_WAYPOINT_INDEX)
                        .find(|index| !used.contains(index))
                    else {
                        continue;
                    };
                    mirrored_record.key = next_index.to_string();
                }
                let valid = mirrored_record.section == "Waypoints"
                    || placement::validate(
                        document,
                        scene,
                        std::slice::from_ref(&mirrored_record),
                        &BTreeSet::new(),
                        allow_overlap,
                        &BTreeMap::new(),
                    )
                    .is_ok();
                if !valid {
                    continue;
                }
                if document.insert_record(mirrored_record.clone()).is_ok()
                    && auto_walls
                    && mirrored_record.section == "Structures"
                    && let Ok(cells) = placement::footprint(scene, &mirrored_record)
                {
                    wall_cells.extend(cells);
                }
            }
            Target::IniLine(_) | Target::IniNew(_, _) => {}
        }
    }
    if auto_walls
        && !wall_cells.is_empty()
        && let Err(error) = terrain_tools::connect_walls(document, scene, &wall_cells)
    {
        status = Some(tr!("对称墙体连接未完成：{error}", error = error));
    }
    status
}
