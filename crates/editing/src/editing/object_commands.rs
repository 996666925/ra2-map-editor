//! Shared object movement/copy/removal transactions for canvas and Agent commands.
use super::*;
use ra2_map_scene::placement;

pub(crate) fn move_records(
    doc: &mut MapDocument,
    scene: &MapScene,
    proposed: &[(u64, Record)],
    allow_overlap: bool,
    auto_walls: bool,
) -> Result<()> {
    let ids: BTreeSet<_> = proposed.iter().map(|(id, _)| *id).collect();
    ensure!(
        ids.len() == proposed.len(),
        tr!(editing.duplicate_object_ids)
    );
    let mut terrain_ids = Vec::new();
    for (id, _) in proposed {
        let original = doc
            .record(*id)
            .context(tr!(editing.object_no_longer_exists))?;
        if original.section == "Terrain" {
            terrain_ids.push(*id);
        }
    }
    let records: Vec<_> = proposed.iter().map(|(_, r)| r.clone()).collect();
    placement::validate(doc, scene, &records, &ids, allow_overlap, &BTreeMap::new())?;
    let mut walls = BTreeSet::new();
    if auto_walls {
        for (id, record) in proposed {
            let original = doc
                .record(*id)
                .context(tr!(editing.object_no_longer_exists))?;
            for record in [original, record] {
                if record.section == "Structures" {
                    walls.extend(placement::footprint(scene, record)?);
                }
            }
        }
    }
    doc.atomic(|doc| {
        // Terrain keys encode their cells, so swaps must release those keys first.
        // Keep other records in place so movement retains their managed metadata.
        for id in &terrain_ids {
            doc.set(Target::Record(*id), None)?;
        }
        for (id, record) in proposed {
            doc.set(Target::Record(*id), Some(Value::Record(record.clone())))?;
        }
        if !walls.is_empty() {
            terrain_tools::connect_walls(doc, scene, &walls)?;
        }
        Ok(())
    })
}
pub(crate) fn copy_record(
    doc: &mut MapDocument,
    scene: &MapScene,
    record: Record,
    allow_overlap: bool,
    auto_walls: bool,
) -> Result<u64> {
    ensure!(
        record.section != "Waypoints",
        tr!(editing.create_waypoints_waypoint_tool_copy_them)
    );
    placement::validate(
        doc,
        scene,
        std::slice::from_ref(&record),
        &BTreeSet::new(),
        allow_overlap,
        &BTreeMap::new(),
    )?;
    let walls = if auto_walls && record.section == "Structures" {
        placement::footprint(scene, &record)?.into_iter().collect()
    } else {
        BTreeSet::new()
    };
    doc.atomic(|doc| {
        let id = doc.insert_record(record)?;
        if !walls.is_empty() {
            terrain_tools::connect_walls(doc, scene, &walls)?;
        }
        Ok(id)
    })
}
pub(crate) fn delete_records(
    doc: &mut MapDocument,
    scene: &MapScene,
    ids: &BTreeSet<u64>,
    auto_walls: bool,
) -> Result<()> {
    let mut walls = BTreeSet::new();
    for id in ids {
        let record = doc
            .record(*id)
            .context(tr!(editing.object_no_longer_exists))?;
        if auto_walls && record.section == "Structures" {
            walls.extend(placement::footprint(scene, record)?);
        }
    }
    doc.atomic(|doc| {
        for id in ids {
            doc.set(Target::Record(*id), None)?;
        }
        if !walls.is_empty() {
            terrain_tools::connect_walls(doc, scene, &walls)?;
        }
        Ok(())
    })
}
