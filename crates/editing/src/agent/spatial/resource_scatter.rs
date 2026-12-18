//! Resource count and density share one deterministic, fully validated placement plan.
use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[derive(Debug)]
pub(super) struct Plan {
    id: u16,
    frame: u8,
    cells: Vec<Cell>,
    result: Json,
}

impl Plan {
    pub(super) fn apply(self, doc: &mut MapDocument) -> Result<Json> {
        for at in self.cells {
            doc.set(
                Target::Overlay(at),
                Some(Value::Overlay(self.id, self.frame)),
            )?;
        }
        Ok(self.result)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    doc: &MapDocument,
    scene: &MapScene,
    scope: &BTreeSet<Cell>,
    resource: ResourceKind,
    quantity: ResourceQuantity,
    seed: u64,
    distribution: ResourceDistribution,
    avoid: &[Cell],
    replace: ResourceReplace,
    protection: ProtectionPolicy,
) -> Result<Plan> {
    ensure!(
        !scope.is_empty() && scope.len() <= MAX_SCOPE,
        "Resources require 1..4096 scope cells"
    );
    ensure!(
        avoid.len() <= MAX_SCOPE,
        "Resources allow at most 4096 avoided cells"
    );
    match quantity {
        ResourceQuantity::Count { count } => ensure!(
            (1..=1000).contains(&count),
            "Resource count must be 1..1000"
        ),
        ResourceQuantity::Density { percent } => {
            ensure!(percent <= 100, "Resource density percent must be 0..100")
        }
    }
    let id = match resource {
        ResourceKind::Ore => scene.catalog.ore,
        ResourceKind::Gems => scene.catalog.gems,
    }
    .context("Requested resource is unavailable")?;
    let name = scene
        .catalog
        .overlays
        .get(usize::from(id))
        .filter(|_| id < NO_OVERLAY_ID)
        .context("Resource metadata unavailable")?;
    let frame = (0..=11)
        .rev()
        .find(|&frame| {
            scene
                .sprites
                .overlay_frames
                .contains_key(&(name.clone(), frame))
        })
        .context("Resource image unavailable")?;
    let resources: BTreeSet<u16> = scene
        .catalog
        .overlays
        .iter()
        .enumerate()
        .filter(|(_, name)| {
            scene
                .catalog
                .rules
                .section_or_empty(name)
                .read_bool("Tiberium", false)
        })
        .filter_map(|(index, _)| u16::try_from(index).ok().filter(|id| *id < NO_OVERLAY_ID))
        .collect();
    let mut occupied_cells = BTreeSet::new();
    let mut mission_cells = BTreeSet::new();
    for record in doc
        .record_iter()
        .map(|(_, record)| record)
        .chain(scene.included_records())
    {
        let area = footprint(scene, record).unwrap_or_else(|_| record.cell().into_iter().collect());
        if record.section == "Waypoints" {
            mission_cells.extend(area);
        } else {
            occupied_cells.extend(area);
        }
    }
    for (_, key, _) in doc.ini_entries("CellTags") {
        if let Some(at) = mission::cell_at(doc, &key) {
            mission_cells.insert(at);
        }
    }
    let avoid: BTreeSet<_> = avoid.iter().copied().collect();
    let (
        mut skipped_avoid,
        mut skipped_occupied,
        mut skipped_mission,
        mut skipped_terrain,
        mut skipped_overlay,
    ) = (0, 0, 0, 0, 0);
    let mut order = Vec::new();
    for &at in scope {
        doc.check_cell(at)?;
        if avoid.contains(&at) {
            skipped_avoid += 1;
        } else if occupied_cells.contains(&at) {
            skipped_occupied += 1;
        } else if matches!(protection, ProtectionPolicy::PreserveMission)
            && mission_cells.contains(&at)
        {
            skipped_mission += 1;
        } else if !fill_tools::paintable(scene, terrain_tools::value(doc, scene, at)) {
            skipped_terrain += 1;
        } else {
            let existing = doc.overlay(at).0;
            if existing != NO_OVERLAY_ID
                && !(matches!(replace, ResourceReplace::ResourcesOnly)
                    && resources.contains(&existing))
            {
                skipped_overlay += 1;
            } else {
                order.push(at);
            }
        }
    }
    let eligible = order.len();
    let requested = match quantity {
        ResourceQuantity::Count { count } => usize::from(count),
        ResourceQuantity::Density { percent } => eligible * usize::from(percent) / 100,
    };
    ensure!(
        requested <= 1000,
        "Resource density requests {requested} cells from {eligible} eligible cells; maximum is 1000; lower percent or narrow the scope"
    );
    ensure!(
        requested <= eligible,
        "placement_incomplete: requested {requested} resource cells but only {eligible} eligible cells; no resources placed; enlarge scope, lower count, or inspect avoid/occupancy/mission/terrain/overlay exclusions"
    );
    match distribution {
        ResourceDistribution::Uniform => order.sort_by_key(|&at| (hash(seed, at), at)),
        ResourceDistribution::Compact => {
            let center = order
                .iter()
                .min_by_key(|&&at| (hash(seed, at), at))
                .copied()
                .unwrap_or([0, 0]);
            order.sort_by_key(|&at| {
                (
                    at[0].abs_diff(center[0]).max(at[1].abs_diff(center[1])),
                    hash(seed, at),
                    at,
                )
            });
        }
    }
    order.truncate(requested);
    let changed = order
        .iter()
        .filter(|&&at| doc.overlay(at) != (id, frame))
        .count();
    let result = json!({
        "scope_cells":scope.len(), "eligible_cells":eligible,
        "density_denominator":"eligible_cells", "density_rounding":"floor",
        "requested":requested, "placed":order.len(), "changed_cells":changed,
        "resource_id":id, "resource_type":name, "frame":frame, "cells":order,
        "excluded":{"avoid":skipped_avoid,"occupied":skipped_occupied,"mission":skipped_mission,"terrain":skipped_terrain,"overlay":skipped_overlay},
        "uniform_semantics":"seeded_cell_order_without_replacement"
    });
    Ok(Plan {
        id,
        frame,
        cells: order,
        result,
    })
}

#[cfg(test)]
mod tests;
