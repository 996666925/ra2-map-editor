//! Height-only plans that preserve existing terrain art and complete cliff stamps.
use crate::{
    cliff_tools::PlateauPlan,
    map::MapScene,
    terrain_tools::{self, TerrainMode, value},
};
use anyhow::{Context, Result, ensure};
use ra2_map_assets::terrain_library::TerrainCategory;
use ra2_map_document::document::{Cell, MapDocument, TerrainValue};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

/// Boundary detection needs tile identity, not complete or valid TMP geometry.
pub(crate) fn is_cliff(scene: &MapScene, value: TerrainValue) -> bool {
    scene
        .palette
        .raw_ids
        .get(&value.tile)
        .and_then(|tile| scene.palette.groups.get(tile))
        .is_some_and(|group| group.category == TerrainCategory::Cliff)
}

/// Per-cell geometry also works for deliberately hand-assembled partial stamps.
pub(crate) fn cliff_geometry(scene: &MapScene, v: TerrainValue) -> Result<Option<(u8, u8)>> {
    let Some(&tile) = scene.palette.raw_ids.get(&v.tile) else {
        return Ok(None);
    };
    if !scene
        .palette
        .groups
        .get(&tile)
        .is_some_and(|g| g.category == TerrainCategory::Cliff)
    {
        return Ok(None);
    }
    let t = scene
        .palette
        .templates
        .get(&(tile, 0))
        .with_context(|| tr!(terrain.missing_cliff_template_geometry))?;
    let relative = t
        .cells
        .get(usize::from(v.sub))
        .and_then(|s| *s)
        .with_context(|| tr!(terrain.invalid_cliff_subtile_id))?
        .height;
    let mut top = t
        .cells
        .iter()
        .flatten()
        .map(|s| s.height)
        .max()
        .with_context(|| tr!(terrain.cliff_template_empty))?;
    // Some standard cliff pieces contain only low-side cells. Their cliff top
    // is still four levels above the base, regardless of the local TMP maximum.
    if crate::coastal_cliffs::piece(scene, tile).is_some() {
        top = top.max(4);
    }
    Ok(Some((relative, top)))
}

struct CliffCells {
    base: u8,
    cells: Vec<(Cell, TerrainValue)>,
}

/// Recover a cliff from any subtile, requiring all its cells within Size.
fn cliff_cells(doc: &MapDocument, scene: &MapScene, at: Cell) -> Result<Option<CliffCells>> {
    let v = value(doc, scene, at);
    let Some(&tile) = scene.palette.raw_ids.get(&v.tile) else {
        return Ok(None);
    };
    if !scene
        .palette
        .groups
        .get(&tile)
        .is_some_and(|g| g.category == TerrainCategory::Cliff)
    {
        return Ok(None);
    }
    let t = scene
        .palette
        .templates
        .get(&(tile, 0))
        .with_context(|| tr!(terrain.missing_cliff_template_geometry))?;
    ensure!(t.width > 0, tr!(terrain.invalid_cliff_template_width));
    let sub = usize::from(v.sub);
    let s = t
        .cells
        .get(sub)
        .and_then(|s| *s)
        .with_context(|| tr!(common.invalid_cliff_subtile))?;
    let base = v
        .level
        .checked_sub(s.height)
        .with_context(|| tr!(terrain.inconsistent_cliff_subtile_heights))?;
    let x = i32::from(at[0]) - sub as i32 % i32::from(t.width);
    let y = i32::from(at[1]) - sub as i32 / i32::from(t.width);
    let mut cells = Vec::new();
    for (sub, s) in t.cells.iter().enumerate() {
        let Some(s) = s else { continue };
        let [Ok(px), Ok(py)] = [
            u16::try_from(x + sub as i32 % i32::from(t.width)),
            u16::try_from(y + sub as i32 / i32::from(t.width)),
        ] else {
            continue;
        };
        let p = [px, py];
        if !doc.contains_cell(p) {
            continue;
        }
        let old = value(doc, scene, p);
        ensure!(
            old.tile == v.tile
                && usize::from(old.sub) == sub
                && u16::from(old.level) == u16::from(base) + u16::from(s.height),
            tr!(
                terrain.cliff_template_x_y_incomplete_inconsistent,
                x = p[0],
                y = p[1]
            )
        );
        cells.push((p, old));
    }
    Ok(Some(CliffCells { base, cells }))
}

/// FA2's normal cliff click ignores brush size. Ctrl follows the connected
/// tileset (including diagonal contacts) before expanding complete stamps.
pub fn cliff_selection(
    doc: &MapDocument,
    scene: &MapScene,
    seed: Cell,
    connected: bool,
) -> Result<Option<BTreeSet<Cell>>> {
    doc.check_cell(seed)?;
    if cliff_geometry(scene, value(doc, scene, seed))?.is_none() {
        return Ok(None);
    }
    let tile = scene.palette.raw_ids[&value(doc, scene, seed).tile];
    let group = scene.palette.groups[&tile].id;
    let mut queue = VecDeque::from([seed]);
    let mut seen = BTreeSet::new();
    let mut selected = BTreeSet::new();
    while let Some(at) = queue.pop_front() {
        if !seen.insert(at) || !doc.contains_cell(at) {
            continue;
        }
        let v = value(doc, scene, at);
        let matched = scene
            .palette
            .raw_ids
            .get(&v.tile)
            .and_then(|tile| scene.palette.groups.get(tile))
            .is_some_and(|g| g.category == TerrainCategory::Cliff && g.id == group);
        if !matched {
            continue;
        }
        if let Some(stamp) = cliff_cells(doc, scene, at)? {
            selected.extend(stamp.cells.into_iter().map(|(at, _)| at));
        }
        if connected {
            for dx in -1..=1 {
                for dy in -1..=1 {
                    if let (Ok(x), Ok(y)) = (
                        u16::try_from(i32::from(at[0]) + dx),
                        u16::try_from(i32::from(at[1]) + dy),
                    ) {
                        queue.push_back([x, y]);
                    }
                }
            }
        }
    }
    Ok(Some(selected))
}

/// Keep the ground reachable from the stroke origin inside the brushed area.
/// Cliff subtiles are barriers even when both banks still have the same height.
/// Diagonal brush samples join only across cliff-free corners, so a one-cell
/// diagonal stroke still works without leaking through touching cliff faces.
pub fn ground_selection(
    doc: &MapDocument,
    scene: &MapScene,
    selected: &BTreeSet<Cell>,
    seed: Cell,
) -> Result<BTreeSet<Cell>> {
    if !selected.contains(&seed) {
        return Ok(BTreeSet::new());
    }
    // Include corner intermediates so thin diagonal strokes cannot squeeze
    // through two touching cliff cells, even when neither face was brushed.
    let nearby: BTreeSet<_> = selected
        .iter()
        .copied()
        .flat_map(|at| std::iter::once(at).chain(terrain_tools::neighbors(at)))
        .collect();
    let mut cliffs = BTreeSet::new();
    for at in nearby {
        if selected.contains(&at) {
            doc.check_cell(at)?;
        }
        if is_cliff(scene, value(doc, scene, at)) {
            cliffs.insert(at);
        }
    }
    if cliffs.is_empty() {
        // Leaving and re-entering the canvas may create disjoint samples.
        // Preserve the ordinary height brush when no cliff boundary is nearby.
        return Ok(selected.clone());
    }
    let mut queue = VecDeque::from([seed]);
    let mut seen = BTreeSet::new();
    let mut ground = BTreeSet::new();
    while let Some(at) = queue.pop_front() {
        if !selected.contains(&at) || !seen.insert(at) {
            continue;
        }
        if cliffs.contains(&at) {
            continue;
        }
        ground.insert(at);
        queue.extend(terrain_tools::neighbors(at));
        for dx in [-1, 1] {
            for dy in [-1, 1] {
                let (Ok(x), Ok(y)) = (
                    u16::try_from(i32::from(at[0]) + dx),
                    u16::try_from(i32::from(at[1]) + dy),
                ) else {
                    continue;
                };
                let diagonal = [x, y];
                if selected.contains(&diagonal)
                    && !seen.contains(&diagonal)
                    && !cliffs.contains(&[x, at[1]])
                    && !cliffs.contains(&[at[0], y])
                {
                    queue.push_back(diagonal);
                }
            }
        }
    }
    Ok(ground)
}

/// A cliff click samples its top even when the picked subtile is the lower face.
pub fn sample(doc: &MapDocument, scene: &MapScene, at: Cell) -> Result<u8> {
    doc.check_cell(at)?;
    let v = value(doc, scene, at);
    let level = if let Some((relative, top)) = cliff_geometry(scene, v)? {
        v.level
            .checked_sub(relative)
            .and_then(|base| base.checked_add(top))
            .with_context(|| tr!(terrain.invalid_cliff_subtile_height_use_cliff))?
    } else {
        v.level
    };
    ensure!(level <= 127, tr!(terrain.levels_0_127_supported));
    Ok(level)
}

/// Explicit low-ground normalization for old, independently painted cliff
/// cells. Only their heights change; no complete-template topology is required.
pub fn repair(
    doc: &MapDocument,
    scene: &MapScene,
    selected: &BTreeSet<Cell>,
    base: u8,
) -> Result<PlateauPlan> {
    ensure!(base <= 127, tr!(terrain.low_ground_between_levels_0_127));
    let mut edits = BTreeMap::new();
    let mut found = false;
    for &at in selected {
        doc.check_cell(at)?;
        let old = value(doc, scene, at);
        let Some((relative, _)) = cliff_geometry(scene, old)? else {
            continue;
        };
        found = true;
        let level = base
            .checked_add(relative)
            .filter(|&level| level <= 127)
            .with_context(|| tr!(terrain.corrected_cliff_height_fall_outside_levels))?;
        if level == old.level {
            continue;
        }
        ensure!(
            doc.overlay(at).0 == NO_OVERLAY_ID,
            tr!(
                terrain.overlay_occupies_x_y_cliff_height,
                x = at[0],
                y = at[1]
            )
        );
        edits.insert(at, TerrainValue { level, ..old });
    }
    ensure!(found, tr!(terrain.selection_contains_no_cliff_subtiles));
    for (_, record) in doc
        .record_iter()
        .filter(|(_, r)| !matches!(r.section.as_str(), "Waypoints" | "Smudge"))
    {
        for at in crate::placement::footprint(scene, record)? {
            ensure!(
                !edits.contains_key(&at),
                tr!(
                    terrain.object_building_occupies_x_y_cliff,
                    x = at[0],
                    y = at[1]
                )
            );
        }
    }
    Ok(PlateauPlan {
        edits,
        overlays: BTreeMap::new(),
        cliffs: vec![],
        interior: BTreeSet::new(),
        base,
    })
}

/// Raw raise/lower shifts all in-map subtiles of a cliff by the same amount.
pub(crate) fn raw(
    doc: &MapDocument,
    scene: &MapScene,
    selected: &BTreeSet<Cell>,
    mode: TerrainMode,
    level: u8,
    change: terrain_tools::HeightChange,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    let mut edits = BTreeMap::new();
    for &at in selected {
        doc.check_cell(at)?;
        if edits.contains_key(&at) {
            continue;
        }
        // A flat-ground brush must not erase a cliff's relative subtile heights.
        // Explicit cliff normalization belongs to the repair tool.
        if mode == TerrainMode::Flatten && cliff_geometry(scene, value(doc, scene, at))?.is_some() {
            continue;
        }
        if matches!(mode, TerrainMode::Raise | TerrainMode::Lower)
            && let Some(stamp) = cliff_cells(doc, scene, at)?
        {
            let top = i16::from(sample(doc, scene, at)?);
            let delta = match change {
                terrain_tools::HeightChange::Step(amount) => {
                    if mode == TerrainMode::Raise {
                        i16::from(amount)
                    } else {
                        -i16::from(amount)
                    }
                }
                terrain_tools::HeightChange::To(_) => {
                    i16::from(change.target(mode, top as u8)) - top
                }
            };
            ensure!(
                (0..=127).contains(&(top + delta)),
                tr!(terrain.cliff_top_fall_outside_levels_0)
            );
            // A cropped toe may leave only high subtiles, but its implied
            // base still needs to fit the engine's height range.
            ensure!(
                i16::from(stamp.base) + delta >= 0,
                tr!(terrain.moving_entire_cliff_exceed_levels_0)
            );
            for (p, old) in stamp.cells {
                let next = i16::from(old.level) + delta;
                ensure!(
                    (0..=127).contains(&next),
                    tr!(terrain.moving_entire_cliff_exceed_levels_0)
                );
                edits.insert(
                    p,
                    TerrainValue {
                        level: next as u8,
                        ..old
                    },
                );
            }
            continue;
        }
        let old = value(doc, scene, at);
        let next = match mode {
            TerrainMode::Raise | TerrainMode::Lower => change.target(mode, old.level),
            _ => level,
        }
        .min(127);
        edits.insert(at, TerrainValue { level: next, ..old });
    }
    if matches!(mode, TerrainMode::Raise | TerrainMode::Lower) {
        crate::road_tools::HeightRoads::new(scene).validate_raw_levels(doc, scene, &edits)?;
    }
    Ok(edits)
}

fn ground(scene: &MapScene, v: TerrainValue) -> bool {
    let tile = scene.palette.raw_ids.get(&v.tile).copied().or_else(|| {
        matches!(v.tile, -1 | 65535)
            .then(|| {
                scene
                    .palette
                    .tile_ids
                    .and_then(|ids| u16::try_from(ids.clear).ok())
            })
            .flatten()
    });
    tile.is_some_and(|tile| {
        scene
            .palette
            .groups
            .get(&tile)
            .is_some_and(|g| g.category == TerrainCategory::Ground)
            && scene.palette.templates.get(&(tile, 0)).is_some_and(|t| {
                t.width == 1
                    && t.height == 1
                    && t.cells
                        .get(usize::from(v.sub))
                        .and_then(|s| *s)
                        .is_some_and(|s| s.height == 0 && s.slope == 0)
            })
    })
}

/// Fill one enclosed four-connected, flat, same-level component. Neither cliffs
/// nor ramps are rewritten, and an open contour cannot flood the map exterior.
pub fn fill(doc: &MapDocument, scene: &MapScene, seed: Cell, target: u8) -> Result<PlateauPlan> {
    doc.check_cell(seed)?;
    ensure!(
        target <= 127,
        tr!(terrain.target_height_between_levels_0_127)
    );
    let source = value(doc, scene, seed);
    ensure!(
        ground(scene, source),
        tr!(terrain.click_flat_ground_inside_cliffs_cliffs)
    );
    if source.level == target {
        return Ok(PlateauPlan {
            edits: BTreeMap::new(),
            overlays: BTreeMap::new(),
            cliffs: vec![],
            interior: BTreeSet::from([seed]),
            base: target,
        });
    }
    let mut queue = VecDeque::from([seed]);
    let mut seen = BTreeSet::new();
    let mut interior = BTreeSet::new();
    let mut edits = BTreeMap::new();
    while let Some(at) = queue.pop_front() {
        if !seen.insert(at) {
            continue;
        }
        ensure!(
            doc.check_cell(at).is_ok(),
            tr!(terrain.area_reaches_map_edge_close_cliff)
        );
        let old = value(doc, scene, at);
        if old.level != source.level || !ground(scene, old) {
            continue;
        }
        interior.insert(at);
        if old.level != target {
            ensure!(
                crate::bridge_tools::height_editable_overlay(doc, scene, at),
                tr!(
                    terrain.overlay_occupies_x_y_terrain_left,
                    x = at[0],
                    y = at[1]
                )
            );
            edits.insert(
                at,
                TerrainValue {
                    level: target,
                    ..old
                },
            );
        }
        let neighbors: Vec<_> = terrain_tools::neighbors(at).collect();
        ensure!(
            neighbors.len() == 4,
            tr!(terrain.area_reaches_map_edge_close_cliff)
        );
        queue.extend(neighbors);
    }
    for (_, record) in doc
        .record_iter()
        .filter(|(_, r)| !matches!(r.section.as_str(), "Waypoints" | "Smudge"))
    {
        for at in crate::placement::footprint(scene, record)? {
            ensure!(
                !edits.contains_key(&at),
                tr!(
                    terrain.object_building_occupies_x_y_terrain,
                    x = at[0],
                    y = at[1]
                )
            );
        }
    }
    Ok(PlateauPlan {
        edits,
        overlays: BTreeMap::new(),
        cliffs: vec![],
        interior,
        base: target,
    })
}

#[cfg(test)]
mod tests;
