//! Repair brushed gaps and connected misplaced runs without changing the document.
use super::*;
use crate::cliff_tools::CliffStamp;

mod contour;
mod heights;

fn neighborhood(doc: &MapDocument, cells: &BTreeSet<Cell>, radius: i32) -> BTreeSet<Cell> {
    cells
        .iter()
        .flat_map(|&at| {
            (-radius..=radius)
                .flat_map(move |dx| (-radius..=radius).filter_map(move |dy| offset(at, dx, dy)))
        })
        .filter(|&at| doc.contains_cell(at))
        .collect()
}

/// Follow high ground while tolerating erased subtiles. Intact stamps supply
/// their logical rim, rather than treating their raised lips as flat ground.
fn topology(
    doc: &MapDocument,
    scene: &MapScene,
    seeds: &BTreeSet<Cell>,
    base: u8,
) -> BTreeSet<Cell> {
    let mut queue = CellQueue::new(doc);
    for &at in seeds {
        let v = value(doc, scene, at);
        if cliff(scene, v, at).is_none() && v.level == base + 4 {
            queue.push(at);
        }
    }
    let mut core = BTreeSet::new();
    let mut stamps = BTreeSet::new();
    while let Some(at) = queue.pop() {
        if !doc.contains_cell(at) {
            continue;
        }
        let v = value(doc, scene, at);
        if let Some((id, origin, b)) = cliff(scene, v, at) {
            if b != base {
                continue;
            }
            stamps.insert((id, origin));
        } else if v.level == base + 4 {
            core.insert(at);
        } else {
            continue;
        }
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(p) = offset(at, dx, dy) {
                    queue.push(p);
                }
            }
        }
    }
    // Raised TMP lips alone do not prove a plateau interior. Open manual
    // lines must not grow a return wall around their footprint.
    if core.is_empty() {
        return core;
    }
    for (id, origin) in stamps {
        core.extend(
            cliff_rim(scene, id, origin, base)
                .filter(|&at| doc.contains_cell(at) && value(doc, scene, at).level == base + 4),
        );
    }
    core
}

fn protected(scene: &MapScene, v: TerrainValue) -> bool {
    let Some(id) = tile(scene, v.tile) else {
        return true;
    };
    if crate::coastal_cliffs::piece(scene, id).is_some() {
        return false;
    }
    let Some(ids) = scene.palette.tile_ids else {
        return true;
    };
    [
        (ids.ramp_base, 20),
        (ids.ramp_smooth, 12),
        (ids.slope_set_pieces, 10),
    ]
    .into_iter()
    .any(|(start, len)| start >= 0 && (start..start + len).contains(&i32::from(id)))
        || [ids.cliffs.bridge_set, ids.cliffs.wood_bridge_set]
            .into_iter()
            .flatten()
            .any(|start| (start..start + 16).contains(&id))
        || scene
            .palette
            .templates
            .get(&(id, 0))
            .and_then(|t| t.cells.get(usize::from(v.sub)))
            .and_then(|s| *s)
            .is_some_and(|s| s.slope != 0)
}

fn add(
    doc: &MapDocument,
    scene: &MapScene,
    plan: &mut PlateauPlan,
    stamp: CliffStamp,
    cells: BTreeMap<Cell, TerrainValue>,
) -> Result<()> {
    for (&at, &v) in &cells {
        ensure!(
            plan.edits.get(&at).is_none_or(|&old| old == v),
            tr!(
                landscape.repair_templates_conflict_x_y_reduce,
                x = at[0],
                y = at[1]
            )
        );
        let old = value(doc, scene, at);
        ensure!(
            old == v || !protected(scene, old),
            tr!(
                landscape.ramp_bridgehead_occupies_x_y_cliff,
                x = at[0],
                y = at[1]
            )
        );
        ensure!(
            cliff(scene, old, at).is_none_or(|(id, origin, base)| {
                (id, origin, base) == (stamp.tile, stamp.origin, stamp.base)
            }),
            tr!(
                landscape.another_cliff_template_occupies_x_y,
                x = at[0],
                y = at[1]
            )
        );
    }
    cliff_tools::validate(doc, scene, &cells, stamp.base, true)?;
    plan.edits.extend(
        cells
            .into_iter()
            .filter(|(at, v)| *v != value(doc, scene, *at)),
    );
    plan.cliffs.push(stamp);
    Ok(())
}

mod manual;

/// Restore damaged pieces, bridge bracketed straight-line gaps, then recover
/// missing faces from heights or infer bends from surviving template directions.
/// Whole templates may extend beyond the brush. Correct joins stay put;
/// misplaced manual runs are rebuilt along their original trend.
pub fn plan(
    doc: &MapDocument,
    scene: &MapScene,
    selection: &BTreeSet<Cell>,
) -> Result<PlateauPlan> {
    ensure!(
        !selection.is_empty(),
        tr!(landscape.hold_left_mouse_button_paint_over)
    );
    for &at in selection {
        doc.check_cell(at)?;
    }
    let ids = scene
        .palette
        .tile_ids
        .with_context(|| tr!(landscape.missing_terrain_configuration))?;
    ids.cliffs
        .cliff_set
        .with_context(|| tr!(landscape.theater_lacks_standard_land_cliff_set))?;
    let radius = scene
        .palette
        .templates
        .iter()
        .filter(|((id, variant), _)| {
            *variant == 0 && crate::coastal_cliffs::piece(scene, *id).is_some()
        })
        .map(|(_, t)| i32::from(t.width.max(t.height)))
        .max()
        .unwrap_or(1)
        + 2;
    let zone = neighborhood(doc, selection, radius);
    let height_edits = heights::normalize(doc, scene, &neighborhood(doc, selection, 1))?;
    let mut scratch;
    let source = doc;
    let doc = if height_edits.is_empty() {
        doc
    } else {
        scratch = doc.fork();
        for (&at, &v) in &height_edits {
            scratch.set(
                ra2_map_document::document::Target::Terrain(at),
                Some(ra2_map_document::document::Value::Terrain(v)),
            )?;
        }
        &scratch
    };
    let mut stamps = BTreeSet::new();
    let mut bases = BTreeSet::new();
    for &at in &zone {
        let v = value(doc, scene, at);
        if let Some((id, origin, base)) = cliff(scene, v, at) {
            if base <= cliff_tools::MAX_CLIFF_BASE {
                stamps.insert((id, origin, base));
                bases.insert(base);
            }
        } else {
            for (dx, dy) in [(1, 0), (0, 1)] {
                if let Some(p) = offset(at, dx, dy).filter(|&p| doc.contains_cell(p)) {
                    let other = value(doc, scene, p);
                    let base = v.level.min(other.level);
                    if v.level.abs_diff(other.level) == 4 && base <= cliff_tools::MAX_CLIFF_BASE {
                        bases.insert(base);
                    }
                }
            }
        }
    }
    let mut plan = PlateauPlan {
        edits: BTreeMap::new(),
        overlays: BTreeMap::new(),
        cliffs: vec![],
        interior: BTreeSet::new(),
        base: bases.first().copied().unwrap_or(0),
    };
    let handled = manual::repair(doc, scene, selection, &stamps, &mut plan)?;
    let handled_cells: BTreeSet<_> = handled
        .iter()
        .map(|&(id, origin, base)| stamp_clipped(doc, scene, id, origin, base))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flat_map(|cells| cells.into_keys())
        .collect();
    let zone: BTreeSet<_> = zone
        .difference(&neighborhood(doc, &handled_cells, 1))
        .copied()
        .collect();
    stamps.retain(|s| !handled.contains(s));
    // Surviving subtiles identify the exact template, including its visual variant.
    for &(tile, origin, base) in &stamps {
        let cells = stamp_clipped(doc, scene, tile, origin, base)?;
        if cells.keys().any(|at| selection.contains(at))
            && cells.iter().any(|(&at, &v)| value(doc, scene, at) != v)
        {
            add(
                doc,
                scene,
                &mut plan,
                CliffStamp { tile, origin, base },
                cells,
            )?;
        }
    }
    // Open cliff polylines need no filled high ground. Two matching straight
    // anchors bracket a repair unambiguously; never extend a free endpoint.
    let mut lines: BTreeMap<(u16, u8, usize, u16), BTreeSet<u16>> = BTreeMap::new();
    for &(tile, origin, base) in &stamps {
        let s = CliffStamp { tile, origin, base };
        let halves = crate::cliff_variants::narrow_halves(scene, &s);
        for s in halves
            .as_ref()
            .map_or(std::slice::from_ref(&s), |h| h.as_slice())
        {
            let Some((index, _)) = crate::coastal_cliffs::piece(scene, s.tile) else {
                continue;
            };
            let axis = match index + 1 {
                8 | 26 => 0,
                18 | 38 => 1,
                _ => continue,
            };
            lines
                .entry((s.tile, s.base, axis, s.origin[1 - axis]))
                .or_default()
                .insert(s.origin[axis]);
        }
    }
    for ((tile, base, axis, fixed), anchors) in lines {
        let anchors: Vec<_> = anchors.into_iter().collect();
        for pair in anchors.windows(2).filter(|p| p[1] > p[0] + 1) {
            let mut gap = Vec::new();
            for along in pair[0] + 1..pair[1] {
                let origin = if axis == 0 {
                    [along, fixed]
                } else {
                    [fixed, along]
                };
                let cells = stamp_clipped(doc, scene, tile, origin, base)?;
                if cells.is_empty() || !cells.keys().any(|at| selection.contains(at)) {
                    gap.clear();
                    break;
                }
                gap.push((CliffStamp { tile, origin, base }, cells));
            }
            for (s, cells) in gap {
                add(doc, scene, &mut plan, s, cells)?;
            }
        }
    }
    let mut contour_stamps = stamps.clone();
    for &base in &bases {
        let core = topology(doc, scene, &zone, base);
        if core.is_empty() {
            continue;
        }
        // Compile the complete boundary to preserve the selector's stamp phase.
        // Only complete missing footprints touching the brush enter the plan.
        let edge = neighborhood(doc, &core, 1);
        let generated = cliff_tools::open_geometry(doc, scene, core, base, &edge)?;
        // Real plateau boundaries already have a deterministic height-based
        // solution. Keep their rim constraints out of unrelated open lines.
        for &(tile, origin, b) in &stamps {
            if b == base
                && stamp_clipped(doc, scene, tile, origin, b)?
                    .keys()
                    .any(|at| generated.edits.contains_key(at))
            {
                contour_stamps.remove(&(tile, origin, b));
            }
        }
        for s in generated.cliffs {
            let cells = stamp_clipped(doc, scene, s.tile, s.origin, base)?;
            if !cells.keys().any(|at| selection.contains(at))
                || cells.keys().any(|&at| {
                    cliff(scene, value(doc, scene, at), at).is_some()
                        || plan.edits.contains_key(&at)
                })
                || cells.iter().all(|(&at, &v)| value(doc, scene, at) == v)
            {
                continue;
            }
            add(doc, scene, &mut plan, s, cells)?;
        }
    }
    // Actual heights and surviving subtiles take priority over inferred bends.
    // A hand-assembled open run has no high-ground interior to contour around.
    for base in bases {
        contour::repair(
            doc,
            scene,
            selection,
            &zone,
            &contour_stamps,
            base,
            &mut plan,
        )?;
    }
    for (at, v) in height_edits {
        plan.edits.entry(at).or_insert(v);
    }
    plan.edits.retain(|&at, v| *v != value(source, scene, at));
    Ok(plan)
}

#[cfg(test)]
mod tests;
