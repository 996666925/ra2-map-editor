//! Normalize hand-painted subtiles before reading their cliff topology.
use super::*;

fn identity(scene: &MapScene, v: TerrainValue, at: Cell) -> Option<(u16, Cell)> {
    let id = tile(scene, v.tile)?;
    crate::coastal_cliffs::piece(scene, id)?;
    let t = scene.palette.templates.get(&(id, 0))?;
    t.cells.get(usize::from(v.sub))?.as_ref()?;
    Some((
        id,
        offset(
            at,
            -(i32::from(v.sub) % i32::from(t.width)),
            -(i32::from(v.sub) / i32::from(t.width)),
        )?,
    ))
}

fn ground(scene: &MapScene, v: TerrainValue) -> bool {
    let Some(id) = tile(scene, v.tile) else {
        return false;
    };
    scene
        .palette
        .groups
        .get(&id)
        .is_some_and(|g| g.category == ra2_map_assets::terrain_library::TerrainCategory::Ground)
        && scene
            .palette
            .templates
            .get(&(id, 0))
            .and_then(|t| t.cells.get(usize::from(v.sub)))
            .and_then(|s| *s)
            .is_some_and(|s| s.height == 0 && s.slope == 0)
}

pub(super) fn normalize(
    doc: &MapDocument,
    scene: &MapScene,
    seeds: &BTreeSet<Cell>,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    // A partially corrected line would create a new height seam at the brush
    // edge. Follow only the touched cliff components and repair their heights
    // together, keeping every existing tile and subtile identity.
    let mut queue = CellQueue::new(doc);
    for &at in seeds {
        queue.push(at);
    }
    let mut stamps = BTreeSet::new();
    while let Some(at) = queue.pop() {
        if !doc.contains_cell(at) {
            continue;
        }
        let Some(s) = identity(scene, value(doc, scene, at), at) else {
            continue;
        };
        stamps.insert(s);
        for dx in -2..=2 {
            for dy in -2..=2 {
                if let Some(p) = offset(at, dx, dy) {
                    queue.push(p);
                }
            }
        }
    }
    let mut groups: BTreeMap<u8, BTreeSet<Cell>> = BTreeMap::new();
    for (id, origin) in stamps {
        let t = &scene.palette.templates[&(id, 0)];
        let mut matched = Vec::new();
        let mut votes = BTreeMap::<u8, usize>::new();
        let mut observed = BTreeSet::new();
        let mut has_low = false;
        let mut has_high = false;
        for (sub, metadata) in t.cells.iter().enumerate() {
            let Some(metadata) = metadata else {
                continue;
            };
            let Some(at) = offset(
                origin,
                sub as i32 % i32::from(t.width),
                sub as i32 / i32::from(t.width),
            )
            .filter(|&at| doc.contains_cell(at)) else {
                continue;
            };
            let old = value(doc, scene, at);
            if tile(scene, old.tile) != Some(id) || usize::from(old.sub) != sub {
                continue;
            }
            has_low |= metadata.height == 0;
            has_high |= metadata.height == 4;
            if let Some(base) = old
                .level
                .checked_sub(metadata.height)
                .filter(|&b| b <= cliff_tools::MAX_CLIFF_BASE)
            {
                *votes.entry(base).or_default() += if metadata.height == 0 { 4 } else { 1 };
                observed.insert(base);
            } else {
                observed.insert(u8::MAX);
            }
            matched.push((at, old, metadata.height));
        }
        // Consistent mixed templates are authoritative, even beside another
        // elevation. Their low and high cells already prove the same base.
        if has_low && has_high && observed.len() == 1 && !observed.contains(&u8::MAX) {
            continue;
        }
        let s = CliffStamp {
            tile: id,
            origin,
            base: 0,
        };
        let halves = crate::cliff_variants::narrow_halves(scene, &s);
        for anchor in halves
            .as_ref()
            .map_or(std::slice::from_ref(&s), |s| s.as_slice())
        {
            for rim in cliff_rim(scene, anchor.tile, anchor.origin, 0) {
                let [dx, dy] = [0, 1].map(|a| i32::from(anchor.origin[a]) - i32::from(rim[a]));
                for step in 1..=4 {
                    let Some(at) = offset(anchor.origin, dx * step, dy * step)
                        .filter(|&at| doc.contains_cell(at))
                    else {
                        break;
                    };
                    let old = value(doc, scene, at);
                    if identity(scene, old, at).is_some() {
                        continue;
                    }
                    if ground(scene, old) && old.level <= cliff_tools::MAX_CLIFF_BASE {
                        *votes.entry(old.level).or_default() += 8;
                    }
                    break;
                }
            }
        }
        let Some((&base, _)) = votes
            .iter()
            .max_by_key(|&(base, count)| (*count, std::cmp::Reverse(*base)))
        else {
            continue;
        };
        for (at, old, relative) in matched {
            if old.level != base + relative {
                groups.entry(base).or_default().insert(at);
            }
        }
    }
    let mut edits = BTreeMap::new();
    for (base, selected) in groups {
        edits.extend(crate::height_tools::repair(doc, scene, &selected, base)?.edits);
    }
    Ok(edits)
}
