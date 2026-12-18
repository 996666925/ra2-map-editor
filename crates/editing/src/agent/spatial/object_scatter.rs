//! Seeded placement uses the same property and occupancy checks as individual objects.
use super::*;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

#[allow(clippy::too_many_arguments)]
pub(super) fn prepare(
    doc: &mut MapDocument,
    scene: &MapScene,
    scope: &BTreeSet<Cell>,
    section: ObjectSection,
    types: &[String],
    count: u16,
    seed: u64,
    spacing: u16,
    owner: &str,
    properties: &ObjectProperties,
    avoid: &[Cell],
    auto_walls: bool,
) -> Result<Vec<(u64, Cell, String)>> {
    ensure!(
        !scope.is_empty() && scope.len() <= MAX_SCOPE,
        "Scatter requires 1..4096 scope cells"
    );
    ensure!(
        (1..=1000).contains(&count) && (1..=32).contains(&spacing),
        "Scatter count must be 1..1000 and spacing 1..32"
    );
    ensure!(
        !types.is_empty() && types.len() <= 32 && avoid.len() <= MAX_SCOPE,
        "Use 1..32 types and at most 4096 avoided cells"
    );
    ensure!(
        properties.type_id.is_none(),
        "Choose scatter types in types, not properties.type_id"
    );
    let section = section.name();
    let first = *scope.first().unwrap();
    let mut templates = Vec::new();
    let mut unique = BTreeSet::new();
    for type_id in types {
        ensure!(unique.insert(type_id), "Scatter types must be unique");
        if !(type_id.len() <= 64
            && scene
                .catalog
                .object_types
                .get(section)
                .is_some_and(|ids| ids.contains(type_id)))
        {
            return Err(diagnostics::InvalidType(type_id.clone()).into());
        }
        // Invalid properties fail before searching, rather than silently skipping every cell.
        let mut probe = doc.fork();
        let id = probe.add_record(section, first, owner, type_id)?;
        patch(&mut probe, scene, id, properties, true, false)?;
        templates.push(probe.record(id).unwrap().clone());
    }
    let occupancy = placement::Occupancy::new(doc, scene, &BTreeSet::new());
    let avoid: BTreeSet<_> = avoid.iter().copied().collect();
    let mut used = occupied(doc, scene);
    let mut order: Vec<_> = scope.iter().copied().collect();
    order.sort_by_key(|&at| (hash(seed, at), at));
    let mut layout: Vec<(Cell, usize)> = Vec::new();
    for at in order {
        if layout
            .iter()
            .any(|(other, _)| other[0].abs_diff(at[0]).max(other[1].abs_diff(at[1])) < spacing)
        {
            continue;
        }
        let start = (hash(seed.wrapping_add(1), at) % templates.len() as u64) as usize;
        for offset in 0..templates.len() {
            let index = (start + offset) % templates.len();
            let record = templates[index].moved(at)?;
            let Ok(area) = footprint(scene, &record) else {
                continue;
            };
            if area.iter().any(|cell| {
                !scope.contains(cell)
                    || used.contains(cell)
                    || avoid.contains(cell)
                    || doc.overlay(*cell).0 != NO_OVERLAY_ID
            }) {
                continue;
            }
            if occupancy
                .validate(
                    doc,
                    scene,
                    std::slice::from_ref(&record),
                    false,
                    &BTreeMap::new(),
                )
                .is_err()
            {
                continue;
            }
            used.extend(area);
            layout.push((at, index));
            break;
        }
        if layout.len() == usize::from(count) {
            break;
        }
    }
    ensure!(
        layout.len() == usize::from(count),
        "Only {} of {count} objects fit; enlarge the selection, lower count/spacing, or inspect occupied cells",
        layout.len()
    );
    let mut result = Vec::with_capacity(layout.len());
    for (cell, index) in layout {
        let type_id = &types[index];
        let id = doc.add_record(section, cell, owner, type_id)?;
        patch(doc, scene, id, properties, false, auto_walls)?;
        result.push((id, cell, type_id.clone()));
    }
    Ok(result)
}
