//! Whole-bridge authoring: heads and deck share one preview and transaction.
use crate::{
    cliff_authoring::{complete_replacement, stamp},
    cliff_tools::{CliffStamp, PlateauPlan},
    map::MapScene,
    terrain_tools::value,
};
use anyhow::{Context, Result, ensure};
use ra2_map_document::bridge_layers::{Layers, Span};
use ra2_map_document::document::{Cell, MapDocument, Record, TerrainValue};
use ra2_map_i18n::{source, tr};
use std::collections::{BTreeMap, BTreeSet};
use vera20k_core::map::{
    bridge_facts::{BridgeStampFamily, high_bridge_stamp_for_overlay},
    cell_index::MAX_CELL_SIDE,
};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;
use vera20k_core::rules::terrain_rules::{LandType, tmp_terrain_to_land_type};
use vera20k_core::util::lepton::BRIDGE_DECK_HEIGHT_LEVELS;

pub(crate) fn deck_level(base: u8) -> i16 {
    i16::from(base as i8) + BRIDGE_DECK_HEIGHT_LEVELS as i16
}

/// Leave resolved high-bridge overlays in place during ground height edits.
pub(crate) fn height_editable_overlay(doc: &MapDocument, scene: &MapScene, at: Cell) -> bool {
    let id = doc.overlay(at).0;
    id == NO_OVERLAY_ID
        || scene
            .authored_bridge_decks
            .get(&at)
            .is_some_and(|&(saved, _)| id == saved)
}

/// Project the relevant authored stamps before overlay edits reach the scene.
/// The engine visits anchors in OverlayPack (Y, X) order. A structural slot
/// enables the deck, while the last pointer write selects its base level.
pub(crate) fn authored_deck_level(
    scene: &MapScene,
    at: Cell,
    level_at: impl Fn(Cell) -> u8,
    overlay_at: impl Fn(Cell) -> u16,
) -> Option<i16> {
    if let Some(&level) = scene.visual.deck_levels.get(&at) {
        return Some(level);
    }
    let anchor_deck = |anchor: Cell| {
        let id = overlay_at(anchor);
        // Pending terrain edits do not move an already resolved span.
        scene
            .authored_bridge_decks
            .get(&anchor)
            .filter(|&&(saved, _)| id == saved)
            .map_or_else(|| deck_level(level_at(anchor)), |&(_, level)| level)
    };
    stamped_deck_level(
        at,
        |c| high_bridge_stamp_for_overlay(overlay_at(c)),
        anchor_deck,
    )
}

/// A region transaction can cut, join or replace a span. Resolve from the
/// prospective anchors and bridgeheads, including existing cells outside it.
pub(crate) fn prospective_deck_level(
    scene: &MapScene,
    at: Cell,
    terrain_at: impl Fn(Cell) -> Option<TerrainValue>,
    overlay_at: impl Fn(Cell) -> u16,
) -> Option<i16> {
    if let Some(&level) = scene.visual.deck_levels.get(&at) {
        return Some(level);
    }
    let stamp_at = |at| {
        let id = overlay_at(at);
        let stamp = high_bridge_stamp_for_overlay(id)?;
        (scene.high_bridge_overlay_ids.contains(&id) && terrain_at(at).is_some()).then_some(stamp)
    };
    stamped_deck_level(at, stamp_at, |anchor| {
        let stamp = stamp_at(anchor).expect("stamped bridge anchor");
        let axis = usize::from(stamp.1 != 0);
        let run_end = |delta| {
            let mut end = anchor;
            while let Ok(next) = step(end, axis, delta) {
                if stamp_at(next) != Some(stamp) {
                    break;
                }
                end = next;
            }
            end
        };
        let (first, last) = (run_end(-1), run_end(1));
        let first_ground = terrain_at(first).expect("span start terrain");
        let last_ground = terrain_at(last).expect("span end terrain");
        let tile = |v: TerrainValue| {
            scene
                .palette
                .raw_ids
                .get(&v.tile)
                .copied()
                .or_else(|| u16::try_from(v.tile).ok())
        };
        let wood = |tile| {
            scene
                .palette
                .wood_bridge_rims
                .get(&tile)
                .filter(|rim| rim.axis == axis)
        };
        let concrete = scene.palette.bridge_rim.filter(|rim| rim.base >= 0);
        let middle = |relative, base: i32| (0..4).any(|n| relative == base.wrapping_add(n));
        let start_deck = step(first, axis, -1)
            .ok()
            .and_then(&terrain_at)
            .and_then(|road| {
                let start_tile = tile(first_ground)?;
                if tile(road)? != start_tile {
                    return None;
                }
                let sub = first_ground.sub;
                let wooden = wood(start_tile).is_some_and(|rim| {
                    rim.anchor_subtile == Some(sub) && rim.road_subtile == road.sub
                });
                let concrete = concrete.is_some_and(|rim| {
                    let relative = i32::from(start_tile) - rim.base + 1;
                    // The engine tests the X direction first if theater keys alias.
                    let x = (sub == 8 && rim.top_left.contains(&relative))
                        || (sub == 5 && middle(relative, rim.middle[0]));
                    if x {
                        axis == 0
                    } else {
                        axis == 1
                            && ((sub == 12 && rim.top_right.contains(&relative))
                                || (sub == 7 && middle(relative, rim.middle[1])))
                    }
                });
                (wooden || concrete).then_some(i16::from(road.level as i8))
            });
        let end_deck = step(last, axis, 1)
            .ok()
            .and_then(&terrain_at)
            .and_then(|road| {
                let tile = tile(road)?;
                let wooden = wood(tile).is_some_and(|rim| {
                    rim.anchor_subtile.is_none() && rim.road_subtile == road.sub
                });
                let concrete = concrete.is_some_and(|rim| {
                    let relative = i32::from(tile) - rim.base + 1;
                    let (sub, ends) = if axis == 0 {
                        (4, rim.bottom_right)
                    } else {
                        (2, rim.bottom_left)
                    };
                    road.sub == sub
                        && (ends.contains(&relative) || middle(relative, rim.middle[axis]))
                });
                (wooden || concrete).then_some(i16::from(road.level as i8))
            });
        match (start_deck, end_deck) {
            (Some(a), Some(b)) => a.min(b),
            (Some(deck), None) | (None, Some(deck)) => deck,
            (None, None) => deck_level(first_ground.level).min(deck_level(last_ground.level)),
        }
    })
}

fn stamped_deck_level(
    at: Cell,
    stamp_at: impl Fn(Cell) -> Option<(BridgeStampFamily, u8)>,
    anchor_deck: impl Fn(Cell) -> i16,
) -> Option<i16> {
    // ANCHOR_SELF takes precedence over a pointer from a neighbouring stamp.
    if stamp_at(at).is_some() {
        return Some(anchor_deck(at));
    }
    let mut structural = false;
    let mut last_anchor = None;
    // Inverse offsets from the target to the anchor for F1, F2, Opposite
    // and ExtraDir6. F3 and the anchor itself do not write the pointer.
    for (x, y, direction, supports_deck) in [
        (0, 1, 0, true),
        (0, 2, 0, true),
        (0, -1, 0, true),
        (1, 0, 6, true),
        (2, 0, 6, true),
        (-1, 0, 6, true),
        (-2, 0, 6, false),
    ] {
        let Ok(anchor) = cell(at, x, y) else { continue };
        if stamp_at(anchor).is_some_and(|(_, dir)| dir == direction) {
            structural |= supports_deck;
            let packed_order = (anchor[1], anchor[0]);
            last_anchor = Some(last_anchor.map_or(packed_order, |prev| packed_order.max(prev)));
        }
    }
    let (y, x) = last_anchor.filter(|_| structural)?;
    Some(anchor_deck([x, y]))
}

#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    serde::Serialize,
    serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum BridgeKind {
    #[default]
    HighConcrete,
    HighWood,
    LowWood,
    LowConcrete,
}
impl BridgeKind {
    pub const ALL: [Self; 4] = [
        Self::HighConcrete,
        Self::HighWood,
        Self::LowWood,
        Self::LowConcrete,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::HighConcrete => source!(landscape.elevated_concrete_bridge),
            Self::HighWood => source!(landscape.elevated_wooden_bridge),
            Self::LowWood => source!(landscape.low_wooden_bridge_over_water),
            Self::LowConcrete => source!(landscape.low_concrete_bridge_over_water),
        }
    }
    pub fn high(self) -> bool {
        matches!(self, Self::HighConcrete | Self::HighWood)
    }
}
fn cell(a: Cell, x: i32, y: i32) -> Result<Cell> {
    let x = i32::from(a[0]) + x;
    let y = i32::from(a[1]) + y;
    ensure!(
        (0..i32::from(MAX_CELL_SIDE)).contains(&x) && (0..i32::from(MAX_CELL_SIDE)).contains(&y),
        tr!(landscape.bridge_extends_beyond_grid)
    );
    Ok([x as u16, y as u16])
}
fn overlay_name(id: u16) -> String {
    match id {
        24 => "BRIDGE1".into(),
        25 => "BRIDGE2".into(),
        237 => "BRIDGEB1".into(),
        238 => "BRIDGEB2".into(),
        74..=101 => format!("LOBRDG{:02}", id - 73),
        205..=232 => format!("LOBRDB{:02}", id - 204),
        _ => String::new(),
    }
}

pub(crate) fn standard_overlay(scene: &MapScene, id: u16) -> bool {
    let expected = overlay_name(id);
    !expected.is_empty()
        && scene
            .catalog
            .overlays
            .get(usize::from(id))
            .is_some_and(|name| name.eq_ignore_ascii_case(&expected))
}

fn overlay(scene: &MapScene, id: u16, frame: u8) -> Result<()> {
    let name = scene
        .catalog
        .overlays
        .get(usize::from(id))
        .with_context(|| tr!(landscape.theater_no_bridge_deck_overlays))?;
    ensure!(
        standard_overlay(scene, id),
        tr!(landscape.mod_overrides_overlay_id_id_standard, id = id)
    );
    // Some bridge-end cross rows are intentionally empty SHP frames. Their
    // map data is still required even though the renderer has no image.
    ensure!(
        scene
            .sprites
            .get("Overlay", name)
            .and_then(|p| p.image.as_ref())
            .is_some_and(|p| usize::from(frame) < p.info.count),
        tr!(
            landscape.frame_frame_missing_bridge_deck_name,
            name = name,
            frame = frame
        )
    );
    Ok(())
}

fn low_overlay(scene: &MapScene, id: u16) -> bool {
    matches!(id, 74..=101 | 205..=232) && standard_overlay(scene, id)
}

fn high_overlay(scene: &MapScene, id: u16) -> bool {
    matches!(id, 24 | 25 | 237 | 238) && standard_overlay(scene, id)
}

fn clear_crossing(doc: &MapDocument, scene: &MapScene, at: Cell) -> Result<TerrainValue> {
    let id = u16::try_from(
        scene
            .palette
            .tile_ids
            .with_context(|| tr!(landscape.missing_terrain_configuration))?
            .clear,
    )?;
    let tile = *scene
        .catalog
        .raw_tiles
        .get(&id)
        .with_context(|| tr!(landscape.existing_terrain_unrecognized))?;
    let sub = scene
        .palette
        .templates
        .get(&(id, 0))
        .and_then(|t| t.cells.first())
        .and_then(|s| *s)
        .with_context(|| tr!(landscape.missing_geometry_existing_terrain))?;
    ensure!(
        sub.height == 0 && sub.slope == 0,
        tr!(landscape.bridge_area_contains_slopes)
    );
    Ok(TerrainValue {
        tile,
        sub: 0,
        level: value(doc, scene, at).level,
        ice: 0,
    })
}

fn land(scene: &MapScene, v: ra2_map_document::document::TerrainValue) -> bool {
    let Some(&id) = scene.palette.raw_ids.get(&v.tile) else {
        return false;
    };
    let Some(s) = scene
        .palette
        .templates
        .get(&(id, 0))
        .and_then(|t| t.cells.get(usize::from(v.sub)))
        .and_then(|s| *s)
    else {
        return false;
    };
    // Morphable describes terrain editing, not whether units can enter a bank.
    // Retail snow LATs (Icy, Grey/Clear, etc.) are flat dry ground without that
    // flag. Use their TMP land type; low bridges leave those templates intact.
    s.slope == 0
        && s.terrain < 16
        && matches!(
            tmp_terrain_to_land_type(s.terrain),
            LandType::Clear | LandType::Road | LandType::Rough | LandType::Ice
        )
}

/// A cliff face's picked subcell can be at the foot of the cliff. Recover
/// the bank height from its TMP rather than treating that foot as a landing.
fn bank_level(doc: &MapDocument, scene: &MapScene, at: Cell) -> Result<u8> {
    let v = value(doc, scene, at);
    let id = scene
        .palette
        .raw_ids
        .get(&v.tile)
        .with_context(|| tr!(landscape.unknown_terrain_landing))?;
    if crate::coastal_cliffs::piece(scene, *id).is_some() || bridge_head(scene, *id) {
        let sub = scene
            .palette
            .templates
            .get(&(*id, 0))
            .and_then(|t| t.cells.get(usize::from(v.sub)))
            .and_then(|s| *s)
            .with_context(|| tr!(landscape.missing_cliff_subtile))?;
        return v
            .level
            .checked_sub(sub.height)
            .and_then(|b| b.checked_add(4))
            .with_context(|| tr!(landscape.invalid_cliff_height));
    }
    Ok(v.level)
}

fn step(at: Cell, axis: usize, amount: i32) -> Result<Cell> {
    if axis == 0 {
        cell(at, amount, 0)
    } else {
        cell(at, 0, amount)
    }
}

fn same_head_geometry(scene: &MapScene, a: u16, b: u16) -> bool {
    let (Some(a), Some(b)) = (
        scene.palette.templates.get(&(a, 0)),
        scene.palette.templates.get(&(b, 0)),
    ) else {
        return false;
    };
    a.width == b.width
        && a.height == b.height
        && a.cells.len() == b.cells.len()
        && a.cells.iter().zip(&b.cells).all(|(a, b)| match (a, b) {
            (Some(a), Some(b)) => a.height == b.height && a.slope == b.slope,
            (None, None) => true,
            _ => false,
        })
}

fn head_tile(scene: &MapScene, family: u16, relative: i32) -> Result<u16> {
    let offset = u16::try_from(relative - 1)?;
    let preferred = family
        .checked_add(offset)
        .with_context(|| tr!(landscape.bridgehead_id_overflow))?;
    let reference = scene
        .palette
        .tile_ids
        .and_then(|ids| ids.cliffs.bridge_set)
        .and_then(|base| base.checked_add(offset))
        .with_context(|| tr!(landscape.theater_lacks_bridgehead_orientation))?;
    if same_head_geometry(scene, preferred, reference) {
        return Ok(preferred);
    }
    // NEWURBAN's wooden set orders its heads differently from BridgeSet.
    // Keep the declared piece when compatible; otherwise locate its geometry
    // within this family instead of placing a head facing the wrong bank.
    (0..16)
        .filter_map(|n| family.checked_add(n))
        .find(|&tile| same_head_geometry(scene, tile, reference))
        .with_context(|| tr!(landscape.theater_lacks_bridgehead_orientation))
}

/// Check only the low cells covered by this pier. A river farther along the
/// span says nothing about whether the landing itself is wet.
fn head_over_water(
    doc: &MapDocument,
    scene: &MapScene,
    head: &CliffStamp,
    axis: usize,
    direction: i32,
    water_tile: u16,
) -> bool {
    let t = &scene.palette.templates[&(head.tile, 0)];
    let width = usize::from(t.width);
    t.cells.iter().enumerate().any(|(sub, meta)| {
        if !meta.is_some_and(|m| m.height == 0) {
            return false;
        }
        let Ok(at) = cell(head.origin, (sub % width) as i32, (sub / width) as i32) else {
            return false;
        };
        if !doc.contains_cell(at) {
            return false;
        }
        let v = value(doc, scene, at);
        if v.level != head.base {
            return false;
        }
        if crate::shore_tools::wet(scene, v) {
            return true;
        }
        let Some(id) = crate::shore_tools::id(scene, v) else {
            return false;
        };
        if id == water_tile || crate::coastal_cliffs::piece(scene, id).is_some_and(|(_, wet)| wet) {
            return true;
        }
        // Rebuilding a saved head hides the original ground. As when erasing
        // it, use the water immediately beside the span-facing edge.
        bridge_head(scene, id)
            && step(at, axis, direction).is_ok_and(|next| {
                if !doc.contains_cell(next) {
                    return false;
                }
                let adjacent = value(doc, scene, next);
                adjacent.level == head.base && crate::shore_tools::flat_water(scene, adjacent)
            })
    })
}

/// Recover the same bank profile when later cliff edits encounter a saved head.
pub(crate) fn head_profile(scene: &MapScene, tile: u16) -> Option<(usize, i32, bool)> {
    let base = scene.palette.tile_ids?.cliffs.bridge_set?;
    let rim = scene.palette.bridge_rim?;
    for (pair, profile) in [
        (rim.top_left, (0, 0, false)),
        (rim.bottom_right, (0, 1, true)),
        (rim.top_right, (1, 0, false)),
        (rim.bottom_left, (1, 1, true)),
    ] {
        for relative in pair {
            if let Some(offset) = relative.checked_sub(1).and_then(|n| u16::try_from(n).ok())
                && let Some(reference) = base.checked_add(offset)
                && same_head_geometry(scene, tile, reference)
            {
                return Some(profile);
            }
        }
    }
    None
}

fn bridge_head(scene: &MapScene, tile: u16) -> bool {
    scene.palette.tile_ids.is_some_and(|ids| {
        [ids.cliffs.bridge_set, ids.cliffs.wood_bridge_set]
            .into_iter()
            .flatten()
            .any(|base| tile >= base && tile - base < 16)
    }) && head_profile(scene, tile).is_some()
}

/// Erasing any subtile of a bridgehead removes its complete terrain template.
/// Recover the bank from native head geometry, so saved maps work as well as
/// bridges placed during the current editor session.
pub fn erase_head(doc: &MapDocument, scene: &MapScene, at: Cell) -> Result<Option<PlateauPlan>> {
    use ra2_map_document::document::{Target, Value};
    let old = value(doc, scene, at);
    let Some(id) = scene
        .palette
        .raw_ids
        .get(&old.tile)
        .copied()
        .filter(|&id| bridge_head(scene, id))
    else {
        return Ok(None);
    };
    let (axis, edge, reverse) =
        head_profile(scene, id).with_context(|| tr!(landscape.missing_bridgehead_orientation))?;
    let template = &scene.palette.templates[&(id, 0)];
    let metadata = template
        .cells
        .get(usize::from(old.sub))
        .and_then(|s| *s)
        .with_context(|| tr!(landscape.invalid_bridgehead_subtile))?;
    let base = old
        .level
        .checked_sub(metadata.height)
        .with_context(|| tr!(landscape.invalid_bridgehead_height))?;
    ensure!(
        base <= crate::cliff_tools::MAX_CLIFF_BASE,
        tr!(landscape.bridgehead_height_outside_cliff_range)
    );
    let origin = cell(
        at,
        -(i32::from(old.sub) % i32::from(template.width)),
        -(i32::from(old.sub) / i32::from(template.width)),
    )?;
    // A saved head hides its former ground. Continue the immediately adjacent
    // span-side water instead of leaving dry rectangles under coastal piers.
    let water = template
        .cells
        .iter()
        .enumerate()
        .find_map(|(sub, metadata)| {
            if !metadata.is_some_and(|s| s.height == 0) {
                return None;
            }
            let mut p = cell(
                origin,
                sub as i32 % i32::from(template.width),
                sub as i32 / i32::from(template.width),
            )
            .ok()?;
            let depth = if axis == 0 {
                template.width
            } else {
                template.height
            };
            p[axis] = if reverse {
                origin[axis].checked_sub(1)?
            } else {
                origin[axis].checked_add(depth)?
            };
            if !doc.contains_cell(p) {
                return None;
            }
            let v = value(doc, scene, p);
            (v.level == base && crate::shore_tools::flat_water(scene, v)).then_some(v)
        });
    let mut scratch = doc.fork();
    let mut result = PlateauPlan {
        edits: BTreeMap::new(),
        overlays: BTreeMap::new(),
        cliffs: vec![],
        interior: BTreeSet::new(),
        base,
    };
    let mut selection = BTreeSet::new();
    for (sub, metadata) in template.cells.iter().enumerate() {
        let Some(metadata) = metadata else { continue };
        let p = cell(
            origin,
            sub as i32 % i32::from(template.width),
            sub as i32 / i32::from(template.width),
        )?;
        doc.check_cell(p)?;
        let v = value(doc, scene, p);
        ensure!(
            v.tile == old.tile
                && usize::from(v.sub) == sub
                && v.level.checked_sub(metadata.height) == Some(base),
            tr!(landscape.bridgehead_template_incomplete_nothing)
        );
        let relative = i32::from(p[axis]) - i32::from(origin[axis]);
        // Both heads include a raised cliff lip at `edge`. Rebuild it as
        // a cliff; treating it as plateau interior shifts the face outward.
        let high = if reverse {
            relative > edge
        } else {
            relative < edge
        };
        let replacement = if !high && let Some(water) = water {
            TerrainValue {
                tile: water.tile,
                sub: water.sub,
                level: base,
                ..v
            }
        } else {
            crate::cliff_authoring::clear(scene, v, base + if high { 4 } else { 0 })?
        };
        scratch.set(Target::Terrain(p), Some(Value::Terrain(replacement)))?;
        result.edits.insert(p, replacement);
        selection.insert(p);
        let overlay = doc.overlay(p);
        if scene.high_bridge_overlay_ids.contains(&overlay.0) {
            scratch.set(Target::Overlay(p), Some(Value::Overlay(NO_OVERLAY_ID, 0)))?;
            result.overlays.insert(p, (NO_OVERLAY_ID, 0));
        }
    }
    for span in Layers::read(doc)?.spans.values() {
        ensure!(
            !selection.contains(&span.bank(false)) && !selection.contains(&span.bank(true)),
            tr!(landscape.layer_protect_head)
        );
    }
    let restored = crate::cliff_authoring::repair(&scratch, scene, &selection)?;
    result.edits.extend(restored.edits);
    result.cliffs.extend(restored.cliffs);
    crate::coastal_cliffs::adapt(&scratch, scene, &mut result)?;
    // Repair produces narrow geometry primitives. Use the same native long
    // pieces and coordinate-stable visual styles as ordinary cliff authoring.
    crate::cliff_variants::apply(&scratch, scene, &mut result);
    Ok(Some(result))
}

fn saved_head_end(
    doc: &MapDocument,
    scene: &MapScene,
    at: Cell,
    axis: usize,
    direction: i32,
) -> Option<Cell> {
    let v = value(doc, scene, at);
    let id = *scene.palette.raw_ids.get(&v.tile)?;
    if !bridge_head(scene, id) {
        return None;
    }
    let (head_axis, _, reverse) = head_profile(scene, id)?;
    if axis != head_axis || reverse != (direction < 0) {
        return None;
    }
    let t = scene.palette.templates.get(&(id, 0))?;
    let origin = cell(
        at,
        -i32::from(u16::from(v.sub) % t.width),
        -i32::from(u16::from(v.sub) / t.width),
    )
    .ok()?;
    if axis == 0 {
        cell(origin, 1, 2).ok()
    } else {
        cell(origin, 2, 1).ok()
    }
}

fn high_end(
    doc: &MapDocument,
    scene: &MapScene,
    mut at: Cell,
    other: Cell,
    axis: usize,
    direction: i32,
    landing: u8,
) -> Result<Cell> {
    if let Some(end) = saved_head_end(doc, scene, at, axis, direction) {
        return Ok(end);
    }
    // Only the clicked cliff's own footprint may be searched backwards.
    let v = value(doc, scene, at);
    let id = scene
        .palette
        .raw_ids
        .get(&v.tile)
        .with_context(|| tr!(landscape.unknown_terrain_landing))?;
    let reach = if crate::coastal_cliffs::piece(scene, *id).is_some() {
        let t = &scene.palette.templates[&(*id, 0)];
        if axis == 0 { t.width } else { t.height }
    } else {
        0
    };
    for _ in 0..reach {
        if value(doc, scene, at).level == landing {
            break;
        }
        at = step(at, axis, -direction)?;
        doc.check_cell(at)?;
    }
    ensure!(
        value(doc, scene, at).level == landing,
        tr!(landscape.start_dragging_elevated_bridge_high_ground)
    );
    loop {
        let next = step(at, axis, direction)?;
        ensure!(next != other, tr!(landscape.there_no_lower_ground_span_use));
        doc.check_cell(next)?;
        if let Some(end) = saved_head_end(doc, scene, next, axis, direction) {
            return Ok(end);
        }
        if value(doc, scene, next).level != landing {
            // Align the outer cliff shoulders, not the raised centre of the
            // road. Both heads overhang the low ground by one centre cell.
            return if direction > 0 {
                step(at, axis, 1)
            } else {
                Ok(at)
            };
        }
        at = next;
    }
}

fn low_end(
    doc: &MapDocument,
    scene: &MapScene,
    mut at: Cell,
    axis: usize,
    outward: i32,
    level: u8,
) -> Result<Cell> {
    // A shore is at most a few cells thick. Never search through a whole
    // water body when an endpoint was accidentally placed in open water.
    for _ in 0..=4 {
        let behind = step(at, axis, outward)?;
        let mut dry = true;
        for side in -1..=1 {
            let p = step(behind, 1 - axis, side)?;
            doc.check_cell(p)?;
            let v = value(doc, scene, p);
            dry &= v.level == level && land(scene, v);
        }
        if dry {
            return Ok(at);
        }
        at = behind;
    }
    anyhow::bail!(tr!(landscape.low_bridges_need_banks_equal_height))
}

fn endpoints(mut a: Cell, mut b: Cell) -> (Cell, Cell, bool) {
    let along_x = a[0].abs_diff(b[0]) >= a[1].abs_diff(b[1]);
    b = if along_x { [b[0], a[1]] } else { [a[0], b[1]] };
    if a[usize::from(!along_x)] > b[usize::from(!along_x)] {
        std::mem::swap(&mut a, &mut b);
    }
    (a, b, along_x)
}

fn low_deck(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
    along_x: bool,
) -> Result<BTreeMap<Cell, (u16, u8)>> {
    let axis = usize::from(!along_x);
    let first = if kind == BridgeKind::LowWood { 74 } else { 205 };
    let mut overlays = BTreeMap::new();
    for coordinate in a[axis]..=b[axis] {
        let piece = if coordinate == a[axis] {
            if along_x { 20 } else { 22 }
        } else if coordinate == b[axis] {
            if along_x { 18 } else { 24 }
        } else {
            (if along_x { 0 } else { 9 }) + (coordinate % 4)
        };
        for side in -1..=1 {
            let anchor = if along_x {
                [coordinate, a[1]]
            } else {
                [a[0], coordinate]
            };
            let at = step(anchor, 1 - axis, side)?;
            doc.check_cell(at)?;
            let frame = (side + 1) as u8;
            overlay(scene, first + piece, frame)?;
            overlays.insert(at, (first + piece, frame));
        }
    }
    Ok(overlays)
}

/// Visual draft at the dragged endpoints, including an unfinished crossing.
/// This does not validate landings, heights or occupancy; placement must use
/// `plan`. Keep the same deck rows and frames as the validated placement.
pub fn preview_low(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
) -> Result<PlateauPlan> {
    ensure!(!kind.high(), tr!(landscape.preview_low_bridges_over_water));
    ensure!(a != b, tr!(landscape.drag_set_bridge_span));
    let (a, b, along_x) = endpoints(a, b);
    doc.check_cell(a)?;
    doc.check_cell(b)?;
    Ok(PlateauPlan {
        edits: BTreeMap::new(),
        overlays: low_deck(doc, scene, a, b, kind, along_x)?,
        cliffs: Vec::new(),
        interior: BTreeSet::new(),
        base: value(doc, scene, a).level,
    })
}

pub fn plan(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
) -> Result<PlateauPlan> {
    plan_with_footprint(doc, scene, a, b, kind).map(|(plan, _)| plan)
}

/// Plan neutral repair huts on the flat banks near both bridge approaches.
/// Prefer the landing's outer edge, then search a larger nearby apron so a
/// usable plateau is not rejected merely because its first few cells are rough.
pub fn repair_hut_records(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
) -> Result<Vec<Record>> {
    let plan = plan(doc, scene, a, b, kind)?;
    choose_huts(doc, scene, a, b, kind, &plan, false)
}

fn choose_huts(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
    plan: &PlateauPlan,
    layered: bool,
) -> Result<Vec<Record>> {
    let (a, _, along_x) = endpoints(a, b);
    let axis = usize::from(!along_x);
    let transverse = 1 - axis;
    let deck_start = plan
        .overlays
        .keys()
        .map(|at| at[axis])
        .min()
        .with_context(|| tr!(landscape.missing_bridge_deck_endpoint))?;
    let deck_end = plan
        .overlays
        .keys()
        .map(|at| at[axis])
        .max()
        .with_context(|| tr!(landscape.missing_bridge_deck_endpoint))?;
    let (start, end) = if kind.high() {
        (
            deck_start
                .checked_sub(1)
                .with_context(|| tr!(landscape.bridgehead_extends_beyond_map))?,
            deck_end
                .checked_add(1)
                .with_context(|| tr!(landscape.bridgehead_extends_beyond_map))?,
        )
    } else {
        (deck_start, deck_end)
    };
    let approach_start = if kind.high() {
        start
            .checked_sub(2)
            .with_context(|| tr!(landscape.there_no_room_behind_bridgehead))?
    } else {
        start
            .checked_sub(1)
            .with_context(|| tr!(landscape.there_no_room_behind_bridgehead))?
    };
    let approach_end = end
        .checked_add(1)
        .with_context(|| tr!(landscape.there_no_room_behind_bridgehead))?;
    let side = if kind.high() { 3i32 } else { 2i32 };
    let landing_level = if kind.high() {
        plan.base
            .checked_add(4)
            .with_context(|| tr!(landscape.invalid_bridge_height))?
    } else {
        plan.base
    };
    // An explicitly bound location is reserved, even on a map whose
    // structure was removed outside this editor.
    let reserved = Layers::read(doc)?.huts;
    let mut huts = Vec::with_capacity(2);
    for (approach, outward, lateral_side) in
        [(approach_start, -1i32, -1i32), (approach_end, 1i32, 1i32)]
    {
        let mut placed = false;
        let mut candidates = Vec::new();
        // Put the two huts on opposite sides of the bridge axis. Expand away
        // from the approach and sideways on that assigned side for wider banks.
        const SEARCH_RADIUS: i32 = 12;
        for radius in side..=SEARCH_RADIUS {
            for distance in 0..=radius - side {
                let lateral = radius - distance;
                if lateral >= side {
                    candidates.push((
                        i32::from(approach) + outward * distance,
                        lateral_side * lateral,
                    ));
                }
            }
        }
        for (candidate_along, offset) in candidates {
            let Some(along) = u16::try_from(candidate_along).ok() else {
                continue;
            };
            let Some(cross) = i32::from(a[transverse])
                .checked_add(offset)
                .and_then(|v| u16::try_from(v).ok())
            else {
                continue;
            };
            let at = if axis == 0 {
                [along, cross]
            } else {
                [cross, along]
            };
            if doc.check_cell(at).is_err() || reserved.contains_key(&at) {
                continue;
            }

            let record = Record {
                section: "Structures".into(),
                key: String::new(),
                value: format!(
                    "Neutral,CABHUT,256,{},{},0,None,0,0,1,0,None,None,None,0,0,0",
                    at[0], at[1]
                )
                .into_bytes(),
                coordinate_radix: 1000,
                derelict: false,
            };
            let Ok(footprint) = crate::placement::footprint(scene, &record) else {
                continue;
            };
            let clear_foundation = footprint.iter().all(|&cell| {
                doc.check_cell(cell).is_ok()
                    && !plan.edits.contains_key(&cell)
                    && !plan.overlays.contains_key(&cell)
                    && doc.overlay(cell).0 == NO_OVERLAY_ID
                    && {
                        let ground = plan
                            .edits
                            .get(&cell)
                            .copied()
                            .unwrap_or_else(|| value(doc, scene, cell));
                        ground.level == landing_level && land(scene, ground)
                    }
            });
            if !clear_foundation {
                continue;
            }

            if doc.record_iter().any(|(_, existing)| {
                existing.section == "Structures"
                    && existing.type_id().eq_ignore_ascii_case("CABHUT")
                    && existing.cell() == Some(at)
            }) {
                // Existing huts can serve a nearby retail bridge even when they have
                // no VERA binding. Only an explicit user choice can reassign them.
                if layered {
                    continue;
                }
                placed = true;
                break;
            }
            let mut proposed = huts.clone();
            proposed.push(record.clone());
            if crate::placement::validate(
                doc,
                scene,
                &proposed,
                &BTreeSet::new(),
                false,
                &plan.edits,
            )
            .is_err()
            {
                continue;
            }
            huts.push(record);
            placed = true;
            break;
        }
        ensure!(placed, tr!(landscape.there_no_clear_flat_ground_beside));
    }
    Ok(huts)
}

pub struct MirroredBridge {
    pub plan: PlateauPlan,
    /// Render each half at its own deck base, even over asymmetric ground.
    pub reflected_levels: BTreeMap<Cell, u8>,
}

/// Reflect the axis-aligned span, then author each bridge using its own
/// landings, directional head templates, and overlay IDs/frames.
pub fn plan_mirrored(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
    mirror: impl Fn(Cell) -> Result<Cell>,
) -> Result<MirroredBridge> {
    let (a, b, _) = endpoints(a, b);
    let [ma, mb] = [mirror(a)?, mirror(b)?];
    validate_mirrored_span(a, b, ma, mb)?;
    let (mut source, source_footprint) = plan_with_footprint(doc, scene, a, b, kind)?;
    let (reflected, reflected_footprint) = plan_with_footprint(doc, scene, ma, mb, kind)
        .with_context(|| tr!(landscape.bridge_cannot_placed_mirrored_side))?;
    let mut reflected_levels = BTreeMap::new();
    if source.edits != reflected.edits
        || source.overlays != reflected.overlays
        || source.base != reflected.base
    {
        ensure!(
            source_footprint.is_disjoint(&reflected_footprint),
            tr!(landscape.mirrored_bridgeheads_landings_decks_overlap)
        );
        if source.base != reflected.base {
            reflected_levels.extend(reflected.overlays.keys().map(|&at| (at, reflected.base)));
        }
        source.edits.extend(reflected.edits);
        source.overlays.extend(reflected.overlays);
        source.cliffs.extend(reflected.cliffs);
    }
    Ok(MirroredBridge {
        plan: source,
        reflected_levels,
    })
}

pub fn preview_low_mirrored(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
    mirror: impl Fn(Cell) -> Result<Cell>,
) -> Result<MirroredBridge> {
    let (a, b, _) = endpoints(a, b);
    let [ma, mb] = [mirror(a)?, mirror(b)?];
    validate_mirrored_span(a, b, ma, mb)?;
    let mut source = preview_low(doc, scene, a, b, kind)?;
    let reflected = preview_low(doc, scene, ma, mb, kind)?;
    let mut reflected_levels = BTreeMap::new();
    if source.overlays != reflected.overlays {
        ensure!(
            reflected
                .overlays
                .keys()
                .all(|at| !source.overlays.contains_key(at)),
            tr!(landscape.mirrored_decks_overlap_adjust_span_symmetry)
        );
        if source.base != reflected.base {
            reflected_levels.extend(reflected.overlays.keys().map(|&at| (at, reflected.base)));
        }
        source.overlays.extend(reflected.overlays);
    }
    Ok(MirroredBridge {
        plan: source,
        reflected_levels,
    })
}

fn validate_mirrored_span(a: Cell, b: Cell, ma: Cell, mb: Cell) -> Result<()> {
    ensure!(
        ma.iter().zip(mb).any(|(&a, b)| a == b)
            && a[0].abs_diff(b[0]) + a[1].abs_diff(b[1])
                == ma[0].abs_diff(mb[0]) + ma[1].abs_diff(mb[1]),
        tr!(landscape.current_symmetry_axis_cannot_produce)
    );
    Ok(())
}

pub fn plan_with_footprint(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
) -> Result<(PlateauPlan, BTreeSet<Cell>)> {
    let (plan, footprint) = fit_bridge(doc, scene, a, b, kind, false)?;
    let layers = Layers::read(doc)?;
    if !layers.spans.is_empty() {
        let mut scratch = doc.fork();
        plan.apply(&mut scratch)?;
        layers.validate(&scratch)?;
    }
    Ok((plan, footprint))
}

fn fit_bridge(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
    layered: bool,
) -> Result<(PlateauPlan, BTreeSet<Cell>)> {
    ensure!(a != b, tr!(landscape.drag_set_bridge_span));
    let (mut a, mut b, along_x) = endpoints(a, b);
    doc.check_cell(a)?;
    doc.check_cell(b)?;
    let axis = usize::from(!along_x);
    let landing = if kind.high() {
        bank_level(doc, scene, a)?
    } else {
        value(doc, scene, a).level
    };
    let end_level = if kind.high() {
        bank_level(doc, scene, b)?
    } else {
        value(doc, scene, b).level
    };
    ensure!(
        end_level == landing,
        tr!(landscape.both_landings_same_height)
    );
    if kind.high() {
        let start = high_end(doc, scene, a, b, axis, 1, landing)?;
        b = high_end(doc, scene, b, a, axis, -1, landing)?;
        a = start;
    } else {
        a = low_end(doc, scene, a, axis, -1, landing)?;
        b = low_end(doc, scene, b, axis, 1, landing)?;
    }
    ensure!(
        a[axis] < b[axis],
        tr!(landscape.there_no_usable_span_between_bridge)
    );
    let span = b[axis] - a[axis];
    ensure!(
        span >= if kind.high() { 3 } else { 2 },
        tr!(landscape.span_too_short_bridgeheads_deck)
    );
    let base = if kind.high() {
        landing
            .checked_sub(BRIDGE_DECK_HEIGHT_LEVELS as u8)
            .with_context(|| tr!(landscape.both_ends_elevated_bridge_level_4))?
    } else {
        landing
    };
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    let translated: BTreeMap<_, _> = scene
        .catalog
        .raw_tiles
        .iter()
        .map(|(&id, &raw)| (raw, id))
        .collect();
    let mut p = PlateauPlan {
        edits: BTreeMap::new(),
        overlays: BTreeMap::new(),
        cliffs: Vec::new(),
        interior: BTreeSet::new(),
        base,
    };
    let mut footprint = BTreeSet::new();
    let mut deck = BTreeSet::new();
    let mut under_deck = BTreeSet::new();
    if kind.high() {
        let family = if kind == BridgeKind::HighWood {
            ids.cliffs.wood_bridge_set
        } else {
            ids.cliffs.bridge_set
        }
        .with_context(|| tr!(landscape.theater_no_bridgehead_template_bridge_type))?;
        let rim = scene
            .palette
            .bridge_rim
            .with_context(|| tr!(landscape.missing_bridgehead_orientation_settings))?;
        let (first, last) = if along_x {
            (rim.top_left, rim.bottom_right)
        } else {
            (rim.top_right, rim.bottom_left)
        };
        ensure!(
            first[0] > 0 && last[0] > 0,
            tr!(landscape.theater_lacks_bridgehead_orientation)
        );
        let o1 = if along_x {
            cell(a, -1, -2)?
        } else {
            cell(a, -2, -1)?
        };
        let o2 = if along_x {
            cell(b, -1, -2)?
        } else {
            cell(b, -2, -1)?
        };
        for ([dry, wet], origin, direction) in [(first, o1, 1), (last, o2, -1)] {
            let mut head = CliffStamp {
                tile: head_tile(scene, family, dry)?,
                origin,
                base,
            };
            if wet > 0
                && wet != dry
                && let Ok(tile) = head_tile(scene, family, wet)
                && tile != head.tile
                && same_head_geometry(scene, head.tile, tile)
                && crate::cliff_variants::available(scene, tile)
                && head_over_water(doc, scene, &head, axis, direction, tile)
            {
                head.tile = tile;
            }
            for (at, v) in stamp(doc, scene, head.tile, origin, base)? {
                ensure!(
                    p.edits.insert(at, v).is_none(),
                    tr!(landscape.bridgeheads_overlap_increase_span)
                );
                footprint.insert(at);
            }
            p.cliffs.push(head);
        }
        complete_replacement(doc, scene, &mut p)?;
        footprint.extend(p.edits.keys().copied());
        // Landing strips outside both complete heads remain untouched and must
        // meet their full width, rather than checking just the clicked cells.
        for side in -2..=2 {
            for at in if along_x {
                [cell(a, -2, side)?, cell(b, 1, side)?]
            } else {
                [cell(a, side, -2)?, cell(b, side, 1)?]
            } {
                doc.check_cell(at)?;
                let old = value(doc, scene, at);
                ensure!(
                    old.level == landing && land(scene, old),
                    tr!(landscape.each_bridgehead_needs_flat_strip_land)
                );
                footprint.insert(at);
            }
        }
        let (id, frame) = match (kind, along_x) {
            // Setter direction is transverse to the span: BRIDGE1 marks
            // N/S cross rows for an X span, BRIDGE2 W/E for a Y span.
            (BridgeKind::HighConcrete, true) => (24, 0),
            (BridgeKind::HighConcrete, false) => (25, 9),
            (BridgeKind::HighWood, true) => (237, 0),
            (BridgeKind::HighWood, false) => (238, 9),
            _ => unreachable!(),
        };
        overlay(scene, id, frame)?;
        for i in 1..span - 1 {
            let anchor = if along_x {
                cell(a, i32::from(i), 0)?
            } else {
                cell(a, 0, i32::from(i))?
            };
            p.overlays.insert(anchor, (id, frame));
            // The engine's bridge setter stamps anchor, two forward cells
            // and the opposite neighbour. Check the complete structural row.
            for side in -2..=1 {
                let at = if along_x {
                    cell(anchor, 0, side)?
                } else {
                    cell(anchor, side, 0)?
                };
                doc.check_cell(at)?;
                let under = p
                    .edits
                    .get(&at)
                    .copied()
                    .unwrap_or_else(|| value(doc, scene, at));
                ensure!(
                    (under.level as i8) <= (base as i8) || side == -2 && under.level == landing,
                    tr!(landscape.terrain_under_bridge_below_base_bridge)
                );
                under_deck.insert(at);
                footprint.insert(at);
                if !p.edits.contains_key(&at) && (under.level as i8) <= (base as i8) {
                    deck.insert(at);
                }
            }
        }
    } else {
        p.overlays = low_deck(doc, scene, a, b, kind, along_x)?;
        footprint.extend(p.overlays.keys().copied());
        deck.extend(p.overlays.keys().copied());
        for side in -1..=1 {
            for at in if along_x {
                [cell(a, -1, side)?, cell(b, 1, side)?]
            } else {
                [cell(a, side, -1)?, cell(b, side, 1)?]
            } {
                doc.check_cell(at)?;
                let old = value(doc, scene, at);
                ensure!(
                    old.level == base && land(scene, old),
                    tr!(landscape.low_bridges_need_land_equal_height)
                );
                footprint.insert(at);
            }
        }
    }
    // Only cells sharing an OverlayPack slot need replacement. The high
    // bridge's wider structural row must keep the low deck and ground intact.
    let crossings: BTreeSet<_> = deck
        .iter()
        .copied()
        .filter(|&at| {
            if kind.high() {
                p.overlays.contains_key(&at) && low_overlay(scene, doc.overlay(at).0)
            } else {
                high_overlay(scene, doc.overlay(at).0)
            }
        })
        .collect();
    for &at in &footprint {
        doc.check_cell(at)?;
        let id = doc.overlay(at).0;
        ensure!(
            id == NO_OVERLAY_ID || standard_overlay(scene, id) || layered && deck.contains(&at),
            tr!(
                landscape.overlay_x_y_prevented_bridge_placement,
                x = at[0],
                y = at[1]
            )
        );
        let v = value(doc, scene, at);
        let id = translated
            .get(&v.tile)
            .with_context(|| tr!(landscape.existing_terrain_unrecognized))?;
        let t = scene
            .palette
            .templates
            .get(&(*id, 0))
            .and_then(|t| t.cells.get(usize::from(v.sub)))
            .and_then(|s| *s)
            .with_context(|| tr!(landscape.missing_geometry_existing_terrain))?;
        let land_cliff = crate::coastal_cliffs::piece(scene, *id).is_some();
        let old_head =
            bridge_head(scene, *id) && p.edits.get(&at).is_some_and(|new| new.level == v.level);
        let tile = i32::from(*id);
        let morphable = scene.palette.morphable.contains(id);
        // A suspended span can cross intact terrain, including a cliff face
        // below the bridge. Bridgeheads and overlay crossings replace terrain.
        let keep_ground = kind.high() && deck.contains(&at) && !crossings.contains(&at);
        let keep_cliff = keep_ground && land_cliff;
        let keep_slope = keep_ground
            && t.slope != 0
            && (morphable
                || ids.ramp_base >= 0 && (ids.ramp_base..ids.ramp_base + 20).contains(&tile)
                || ids.ramp_smooth >= 0 && (ids.ramp_smooth..ids.ramp_smooth + 12).contains(&tile));
        let ordinary = land(scene, v)
            || morphable
            || tile == ids.clear
            || ids.is_water_shore_or_waterfall(tile)
            || keep_slope;
        ensure!(
            ordinary
                || old_head
                || keep_cliff
                || land_cliff && (p.edits.contains_key(&at) || v.level == base),
            tr!(
                landscape.special_terrain_tile_name_x_y,
                x = at[0],
                y = at[1],
                tile = id,
                name = scene
                    .palette
                    .groups
                    .get(id)
                    .map_or(tr!(common.unknown), |g| g.name.as_str())
            )
        );
        ensure!(
            t.slope == 0 || old_head || keep_slope || keep_cliff,
            tr!(landscape.bridge_area_contains_slopes)
        );
        if kind.high() {
            ensure!(
                old_head
                    || v.level == base
                    || v.level == landing
                    || under_deck.contains(&at) && (v.level as i8) < (base as i8),
                tr!(landscape.heights_within_bridge_area_do_not)
            );
        } else {
            ensure!(
                v.level == base,
                tr!(landscape.low_bridge_needs_level_surface_across)
            );
        }
    }
    for r in doc
        .records()
        .values()
        .filter(|r| !matches!(r.section.as_str(), "Waypoints" | "Smudge"))
    {
        for at in crate::placement::footprint(scene, r)? {
            ensure!(
                !footprint.contains(&at),
                tr!(
                    landscape.name_id_occupies_x_y_move,
                    x = at[0],
                    y = at[1],
                    name = scene.catalog.object_name(&r.type_id()),
                    id = r.type_id()
                )
            );
        }
    }
    for at in crossings {
        ensure!(
            !layered,
            tr!(landscape.layer_native_conflict, x = at[0], y = at[1])
        );
        p.edits.insert(at, clear_crossing(doc, scene, at)?);
        // A new high anchor already replaces the low overlay in this slot.
        if !kind.high() {
            p.overlays.remove(&at);
        }
    }
    Ok((p, footprint))
}

/// Use the same bridgehead fitter and preview sprites as a retail bridge,
/// but publish only terrain and VERA rows. Never stamp the preview overlays.
#[derive(Clone)]
pub struct LayerPlan {
    spans: Vec<(Span, Vec<Cell>)>,
    pub huts: Vec<Record>,
}

impl LayerPlan {
    pub fn apply(&self, doc: &mut MapDocument, preview: &PlateauPlan) -> Result<Vec<Cell>> {
        doc.atomic(|doc| {
            let mut cells = Vec::new();
            for (&at, &v) in &preview.edits {
                doc.set(
                    ra2_map_document::document::Target::Terrain(at),
                    Some(ra2_map_document::document::Value::Terrain(v)),
                )?;
                cells.push(at);
            }
            for (span, huts) in &self.spans {
                let id = Layers::add(doc, *span)?;
                for (end, &at) in huts.iter().enumerate() {
                    Layers::read(doc)?.bind(doc, at, id, end == 1)?;
                }
                for far in [false, true] {
                    ensure!(
                        value_at_bank(doc, span.bank(far)) == span.level,
                        tr!(landscape.both_landings_same_height)
                    );
                }
                cells.extend((0..=span.last()).map(|row| span.anchor(row)));
            }
            doc.insert_records(self.huts.clone())?;
            Layers::read(doc)?.validate(doc)?;
            Ok(cells)
        })
    }
}

fn value_at_bank(doc: &MapDocument, at: Cell) -> u8 {
    doc.terrain(at)
        .map_or(doc.base.header.level as u8, |v| v.level)
}

pub fn plan_layers(
    doc: &MapDocument,
    scene: &MapScene,
    a: Cell,
    b: Cell,
    kind: BridgeKind,
    add_huts: bool,
    mirror: Option<&dyn Fn(Cell) -> Result<Cell>>,
) -> Result<(MirroredBridge, LayerPlan)> {
    ensure!(kind.high(), tr!(landscape.invalid_bridge_layers));
    let (a, b, _) = endpoints(a, b);
    let mut pairs = vec![(a, b)];
    if let Some(mirror) = mirror {
        let (ma, mb) = (mirror(a)?, mirror(b)?);
        validate_mirrored_span(a, b, ma, mb)?;
        let (ma, mb, _) = endpoints(ma, mb);
        if (ma, mb) != (a, b) {
            pairs.push((ma, mb));
        }
    }
    let mut transaction = LayerPlan {
        spans: vec![],
        huts: vec![],
    };
    let mut preview: Option<MirroredBridge> = None;
    let mut occupied = BTreeSet::new();
    for (start, end) in pairs {
        let (plan, footprint) = fit_bridge(doc, scene, start, end, kind, true)?;
        ensure!(
            occupied.is_disjoint(&footprint),
            tr!(landscape.mirrored_bridgeheads_landings_decks_overlap)
        );
        occupied.extend(footprint);
        let mut bindings = Vec::new();
        if add_huts {
            let huts = choose_huts(doc, scene, start, end, kind, &plan, true)?;
            for hut in &huts {
                bindings.push(
                    hut.cell()
                        .with_context(|| tr!(landscape.layer_hut_conflict))?,
                );
            }
            transaction.huts.extend(huts);
        }
        let first = *plan
            .overlays
            .keys()
            .next()
            .with_context(|| tr!(landscape.missing_bridge_deck_endpoint))?;
        let last = *plan.overlays.keys().next_back().unwrap();
        let span = Span {
            wood: kind == BridgeKind::HighWood,
            start: first,
            end: last,
            level: plan.base + 4,
        };
        ensure!(
            first != last,
            tr!(landscape.span_too_short_bridgeheads_deck)
        );
        transaction.spans.push((span, bindings));
        if let Some(merged) = preview.as_mut() {
            merged
                .reflected_levels
                .extend(plan.overlays.keys().map(|&at| (at, plan.base)));
            merged.plan.edits.extend(plan.edits);
            merged.plan.overlays.extend(plan.overlays);
            merged.plan.cliffs.extend(plan.cliffs);
        } else {
            preview = Some(MirroredBridge {
                plan,
                reflected_levels: Default::default(),
            });
        }
    }
    let preview = preview.unwrap();
    if !transaction.huts.is_empty() {
        crate::placement::validate(
            doc,
            scene,
            &transaction.huts,
            &BTreeSet::new(),
            false,
            &preview.plan.edits,
        )?;
    }
    transaction.apply(&mut doc.fork(), &preview.plan)?;
    Ok((preview, transaction))
}

#[cfg(test)]
mod tests;
