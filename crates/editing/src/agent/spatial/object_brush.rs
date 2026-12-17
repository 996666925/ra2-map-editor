//! Bounded path painting shares the GUI's interpolation and provisional geometry.
use super::*;
use crate::editing::{BrushVisit, brush_segment, brush_visit};

const MAX_PATH_SAMPLES: usize = 4096;
const MAX_SKIP_SAMPLES: usize = 32;

#[derive(Default)]
struct Skips {
    count: usize,
    reasons: BTreeMap<&'static str, usize>,
    samples: Vec<Json>,
}
impl Skips {
    fn add(&mut self, cell: Cell, reason: &'static str, detail: impl ToString) {
        self.count += 1;
        *self.reasons.entry(reason).or_default() += 1;
        if self.samples.len() < MAX_SKIP_SAMPLES {
            self.samples.push(json!({
                "cell":cell,"reason":reason,
                "detail":detail.to_string().chars().take(320).collect::<String>()
            }));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare_mirrored(
    doc: &mut MapDocument,
    scene: &MapScene,
    scope: &BTreeSet<Cell>,
    section: ObjectSection,
    type_id: &str,
    path: &[Cell],
    owner: &str,
    properties: &ObjectProperties,
    allow_overlap: bool,
    auto_walls: bool,
    mirror: Option<&dyn Fn(Cell) -> Result<Cell>>,
    mirror_record: Option<&dyn Fn(&Record) -> Result<Record>>,
) -> Result<Json> {
    ensure!((1..=256).contains(&path.len()), "Use 1..256 brush vertices");
    // Count before allocating a line: a single u16 segment can exceed the budget.
    let samples = 1 + path
        .windows(2)
        .map(|p| usize::from(p[0][0].abs_diff(p[1][0]).max(p[0][1].abs_diff(p[1][1]))) + 1)
        .sum::<usize>();
    ensure!(
        samples <= MAX_PATH_SAMPLES,
        "Brush path exceeds 4096 interpolated samples (including repeated segment endpoints)"
    );
    ensure!(
        properties.type_id.is_none(),
        "Choose the brush type in type_id, not properties.type_id"
    );
    ensure!(
        owner.len() <= 64 && properties.fields.len() <= 16,
        "Brush owner/property limits exceeded"
    );
    let section = section.name();
    if !(type_id.len() <= 64
        && scene
            .catalog
            .object_types
            .get(section)
            .is_some_and(|ids| ids.iter().any(|id| id == type_id)))
    {
        return Err(diagnostics::InvalidType(type_id.into()).into());
    }
    // Configuration errors reject the operation even when every path cell is illegal.
    // The frozen scope supplies a valid probe cell; overlap is irrelevant to field validation.
    // Terrain's legacy coordinate radix must not make configuration validation
    // depend on the scope's x coordinate. The first Size cell is representable.
    let scoped = *scope.first().context("Capture a nonempty brush scope")?;
    let first = if section == "Terrain" {
        [1, u16::try_from(doc.base.header.width)?]
    } else {
        scoped
    };
    doc.check_cell(first)?;
    let mut probe = doc.fork();
    let probe_id = probe.add_record(section, first, owner, type_id)?;
    patch(&mut probe, scene, probe_id, properties, true, false)?;

    let offsets = placement::offsets(scene, section, type_id);
    let occupancy = placement::Occupancy::new(doc, scene, &BTreeSet::new());
    let mut visited = BTreeSet::new();
    let mut occupied = BTreeSet::new();
    let mut last = None;
    let mut repeated = 0;
    let mut footprint_duplicates = 0;
    let mut skipped = Skips::default();
    let mut placed = Vec::new();
    for &at in path {
        for sample in brush_segment(last, at) {
            let reflected = mirror.map(|mirror| mirror(sample)).transpose()?;
            for (cell, mirrored) in [(Some(sample), false), (reflected, true)] {
                let Some(cell) = cell else { continue };
                let area = match brush_visit(&mut visited, &occupied, &offsets, cell) {
                    Ok(BrushVisit::Duplicate) => {
                        repeated += 1;
                        continue;
                    }
                    Ok(BrushVisit::Occupied) => {
                        footprint_duplicates += 1;
                        continue;
                    }
                    Ok(BrushVisit::Footprint(area)) => area,
                    Err(error) => {
                        skipped.add(cell, "fixed_grid", error);
                        continue;
                    }
                };
                if area.iter().any(|&at| !doc.contains_cell(at)) {
                    skipped.add(
                        cell,
                        "outside_map",
                        "Object footprint is outside editable Size",
                    );
                    continue;
                }
                if section == "Terrain" && occupancy.has_tree(cell) {
                    skipped.add(
                        cell,
                        "terrain_occupied",
                        "A terrain object already occupies this cell",
                    );
                    continue;
                }
                let result = doc.atomic(|doc| {
                    let id = doc.add_record(section, cell, owner, type_id)?;
                    patch(doc, scene, id, properties, true, false)?;
                    if mirrored {
                        if let Some(reflect) = mirror_record {
                            let record = reflect(
                                doc.record(id).context("Placed mirror record disappeared")?,
                            )?;
                            doc.set(Target::Record(id), Some(Value::Record(record)))?;
                        }
                    }
                    occupancy.validate(
                        doc,
                        scene,
                        &[doc.record(id).unwrap().clone()],
                        allow_overlap,
                        &BTreeMap::new(),
                    )?;
                    Ok(id)
                });
                match result {
                    Ok(id) => {
                        occupied.extend(area);
                        placed.push((id, cell));
                    }
                    Err(error) => skipped.add(cell, "placement_invalid", error),
                }
            }
        }
        last = Some(at);
    }
    if auto_walls && section == "Structures" && !occupied.is_empty() {
        terrain_tools::connect_walls(doc, scene, &occupied)?;
    }
    Ok(json!({
        "object_ids":placed.iter().map(|(id,_)|id.to_string()).collect::<Vec<_>>(),
        "placements":placed.iter().map(|(_,cell)|json!({"cell":cell,"type_id":type_id})).collect::<Vec<_>>(),
        "placed":placed.len(),"path_samples":samples,"visited":visited.len(),
        "duplicate_points":repeated,"footprint_duplicates":footprint_duplicates,
        "skipped":skipped.count,"skip_counts":skipped.reasons,"skips":skipped.samples,
        "skips_truncated":skipped.count.saturating_sub(MAX_SKIP_SAMPLES),
    }))
}

#[cfg(test)]
mod tests;
