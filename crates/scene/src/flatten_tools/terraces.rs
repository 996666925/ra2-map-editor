//! Compile native four-level walls before solving the remaining corner heights.
use super::*;
use crate::{cliff_tools, cliff_variants, coastal_cliffs};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

type Goals = BTreeMap<Cell, (u8, bool)>;
const RISE: u8 = 4;

pub fn is_cliff(scene: &MapScene, v: TerrainValue) -> bool {
    scene
        .palette
        .raw_ids
        .get(&v.tile)
        .and_then(|&id| coastal_cliffs::piece(scene, id))
        .is_some()
}

/// Find discontinuities in the *final* heights, not changes relative to the
/// original map. A uniformly raised map has no internal cliff. A lowered lake
/// needs an inward-facing rim even when none of the high bank is painted.
fn contours(
    doc: &MapDocument,
    scene: &MapScene,
    goals: &Goals,
) -> BTreeMap<(bool, u8), BTreeSet<Cell>> {
    let mut seeds = BTreeMap::<(bool, u8), BTreeSet<Cell>>::new();
    let mut expand = BTreeMap::<(bool, u8), BTreeSet<Cell>>::new();
    for (&at, &(height, _)) in goals {
        let old = value(doc, scene, at);
        if height == old.level || is_cliff(scene, old) {
            continue;
        }
        for n in terrain_tools::neighbors(at).filter(|&n| doc.contains_cell(n)) {
            let other = value(doc, scene, n);
            if is_cliff(scene, other) {
                continue;
            }
            let adjacent = goals.get(&n).map_or(other.level, |v| v.0);
            let gap = height.abs_diff(adjacent);
            if gap < RISE {
                continue;
            }
            let pit = height < adjacent;
            // When both sides move, compile the same edge only once.
            if goals.contains_key(&n) && adjacent != other.level {
                let a = height.abs_diff(old.level);
                let b = adjacent.abs_diff(other.level);
                if a < b || a == b && pit {
                    continue;
                }
            }
            let mut level = height;
            seeds.entry((pit, level)).or_default().insert(at);
            for _ in 1..gap / RISE {
                expand.entry((pit, level)).or_default().insert(at);
                level = if pit { level + RISE } else { level - RISE };
                seeds.entry((pit, level)).or_default();
            }
        }
    }
    // Work from the highest plateau / deepest floor outwards. Merge touching
    // regions regardless of material so equal-height seams never get walls.
    let mut keys: Vec<_> = seeds.keys().copied().collect();
    keys.sort_by_key(|&(pit, h)| if pit { h } else { u8::MAX - h });
    for (pit, level) in keys {
        let mask = seeds.get_mut(&(pit, level)).unwrap();
        let mut queue: VecDeque<_> = mask.iter().copied().collect();
        while let Some(p) = queue.pop_front() {
            for n in terrain_tools::neighbors(p) {
                if goals
                    .get(&n)
                    .is_some_and(|&(h, _)| if pit { h <= level } else { h >= level })
                    && mask.insert(n)
                {
                    queue.push_back(n);
                }
            }
        }
        if let Some(mut ledge) = expand.remove(&(pit, level)) {
            // Only expand components with another full drop. Other plateaus
            // can share this elevation while standing on a higher plain.
            let mut queue: VecDeque<_> = ledge.iter().copied().collect();
            while let Some(at) = queue.pop_front() {
                for n in terrain_tools::neighbors(at) {
                    if mask.contains(&n) && ledge.insert(n) {
                        queue.push_back(n);
                    }
                }
            }
            // Reserve a flat ledge between two complete native footprints.
            let mut front: Vec<_> = ledge.iter().copied().collect();
            for _ in 0..3 {
                let mut next = Vec::new();
                for [x, y] in front {
                    for dx in -1..=1 {
                        for dy in -1..=1 {
                            if let Some((x, y)) =
                                x.checked_add_signed(dx).zip(y.checked_add_signed(dy))
                                && doc.contains_cell([x, y])
                                && ledge.insert([x, y])
                            {
                                next.push([x, y]);
                            }
                        }
                    }
                }
                front = next;
            }
            let outer = if pit { level + RISE } else { level - RISE };
            seeds.get_mut(&(pit, outer)).unwrap().extend(ledge);
        }
    }
    seeds
}

pub fn sketch_surface(
    doc: &MapDocument,
    scene: &MapScene,
    goals: &Goals,
    water: &BTreeSet<Cell>,
) -> Result<BTreeMap<Cell, RegionCell>> {
    let masks = contours(doc, scene, goals);
    let mut walls = BTreeMap::new();
    let mut targets = goals.clone();
    // Re-exporting an existing sketch must not split its native cliff stamps.
    for (&at, &(height, _)) in goals {
        let v = value(doc, scene, at);
        if is_cliff(scene, v) {
            let tile = scene.palette.raw_ids[&v.tile];
            let template = &scene.palette.templates[&(tile, 0)];
            let meta = template
                .cells
                .get(usize::from(v.sub))
                .and_then(|m| *m)
                .context("Missing cliff metadata")?;
            let base = v
                .level
                .checked_sub(meta.height)
                .context("Invalid existing cliff height")?;
            ensure!(
                height == base || height == base.saturating_add(RISE),
                "Existing cliff at {at:?} has a different height. Adjust the cliff before repainting"
            );
            targets.remove(&at);
            // Repainting even a single cell changes the ID of the whole stamp.
            // Verify siblings before including them in the protection checks.
            if !walls.contains_key(&at) {
                let sub = u16::from(v.sub);
                let origin = [
                    at[0]
                        .checked_sub(sub % template.width)
                        .context("Bad cliff x")?,
                    at[1]
                        .checked_sub(sub / template.width)
                        .context("Bad cliff y")?,
                ];
                for (pos, expected) in
                    crate::cliff_authoring::stamp_clipped(doc, scene, tile, origin, base)?
                {
                    ensure!(
                        value(doc, scene, pos) == expected,
                        "Incomplete cliff at {pos:?}. Repair it before repainting"
                    );
                    walls.insert(pos, expected);
                }
            }
        }
    }
    let mut offsets = BTreeMap::<Cell, i16>::new();
    let mut rims = BTreeSet::new();
    for ((pit, level), mask) in masks {
        let start = *mask.first().context("Empty cliff contour")?;
        let base = if pit { level } else { level - RISE };
        let geometry = if pit {
            cliff_tools::pit_geometry
        } else {
            cliff_tools::drag_geometry
        };
        let mut plan = geometry(doc,scene,mask.clone(),base).with_context(|| {
            format!("Cannot fit a cliff near {start:?} ({base} to {}). Widen the region or leave room for the rim",base+RISE)
        })?;
        coastal_cliffs::adapt_sketch(doc, scene, &mut plan, &|at| {
            goals.get(&at).map(|g| (g.0, water.contains(&at)))
        })?;
        cliff_variants::apply(doc, scene, &mut plan);
        ensure!(!plan.cliffs.is_empty(), "No cliff fits near {start:?}");
        for &at in &mask {
            let step = i16::from(RISE);
            *offsets.entry(at).or_default() += if pit { -step } else { step };
            // A terrace can extend into unpainted space. Keep any higher
            // (or deeper) tier already specified within its footprint.
            let target = targets.entry(at).or_insert((level, false));
            if (pit && target.0 > level) || (!pit && target.0 < level) {
                ensure!(
                    !water.contains(&at),
                    "An intermediate cliff ledge would split the water at {at:?}. Leave space for a bank"
                );
                *target = (level, false);
            }
        }
        for (at, v) in plan.edits {
            if !is_cliff(scene, v) {
                continue;
            }
            ensure!(
                walls.insert(at, v).is_none(),
                "Cliff footprints overlap at {at:?}. Leave more space between tiers"
            );
            ensure!(
                doc.overlay(at).0 == NO_OVERLAY_ID,
                "An overlay blocks the cliff at {at:?}"
            );
            // The selector can put the high subtile outside the painted
            // contour. Pin the logical side here and restore the exact TMP below.
            let inside = mask.contains(&at);
            let side = if inside != pit { base + RISE } else { base };
            rims.insert(at);
            targets.insert(at, (side, false));
        }
    }
    // Temporarily remove every discrete four-level jump. This lets the normal
    // shared-corner solver handle residual slopes without grading the cliff away.
    for (&at, &delta) in &offsets {
        let target = targets
            .get_mut(&at)
            .context("Cliff meets an existing wall")?;
        let flat = i16::from(target.0) - delta;
        ensure!(
            (0..=127).contains(&flat),
            "Incompatible cliff tiers near {at:?}"
        );
        target.0 = flat as u8;
    }
    let mut result = region_surface(doc, scene, &targets)?;
    for (&at, &delta) in &offsets {
        let g = result.get_mut(&at).context("Missing terrace ground")?;
        let h = i16::from(g.terrain.level) + delta;
        ensure!(
            (0..=127).contains(&h)
                && RAMPS[usize::from(g.slope)]
                    .iter()
                    .all(|&d| h + i16::from(d) <= 127),
            "Cliff height out of range at {at:?}"
        );
        g.terrain.level = h as u8;
    }
    for (at, terrain) in walls {
        if rims.contains(&at) {
            ensure!(
                result[&at].slope == 0,
                "A slope crosses a cliff at {at:?}. Leave a flat rim"
            );
        }
        result.insert(
            at,
            RegionCell {
                terrain,
                slope: 0,
                cliff: true,
            },
        );
    }
    Ok(result)
}
