//! Solve all region boundaries simultaneously so paint order never determines a ramp.
use super::*;

pub struct RegionCell {
    pub terrain: TerrainValue,
    pub slope: u8,
    /// Multi-cell cliffs require a whole-stamp material, never a one-cell ground tile.
    pub cliff: bool,
}

pub fn source_slope(scene: &MapScene, v: TerrainValue) -> Option<u8> {
    if matches!(v.tile, -1 | 65535) {
        return Some(0);
    }
    let id = scene.palette.raw_ids.get(&v.tile)?;
    let slope = scene
        .palette
        .templates
        .get(&(*id, 0))?
        .cells
        .get(usize::from(v.sub))?
        .as_ref()?
        .slope;
    RAMPS.get(usize::from(slope)).map(|_| slope)
}

/// Goals are (minimum level, translate the original corner profile).
/// Return every painted cell plus only the changed surrounding ramp cells.
pub fn region_surface(
    doc: &MapDocument,
    scene: &MapScene,
    goals: &BTreeMap<Cell, (u8, bool)>,
) -> Result<BTreeMap<Cell, RegionCell>> {
    let mut surface = surface(
        doc,
        scene,
        Options {
            steep: true,
            ..Default::default()
        },
    )?;
    for r in scene
        .included_records()
        .filter(|r| r.section != "Waypoints")
    {
        surface.blocked.extend(placement::footprint(scene, r)?);
    }
    let mut seeds = BTreeMap::<Vertex, u8>::new();
    for (&at, &(level, translate)) in goals {
        doc.check_cell(at)?;
        let [x, y] = at.map(i32::from);
        let g = surface.ground(x, y).with_context(|| {
            format!("Cell {at:?} is occupied, protected or not morphable ground")
        })?;
        let original = RAMPS
            .get(usize::from(g.slope))
            .with_context(|| format!("Unsupported slope at {at:?}"))?;
        if let Some(id) = scene.palette.raw_ids.get(&g.value.tile) {
            let t = &scene.palette.templates[&(*id, 0)];
            ensure!(
                t.width == 1 && t.height == 1,
                "Cannot split multi-cell terrain at {at:?}"
            );
        }
        for (v, &delta) in surface.corners(x, y).into_iter().zip(original) {
            let h = level
                .checked_add(if translate { delta } else { 0 })
                .filter(|&h| h <= MAX_TERRAIN_LEVEL)
                .with_context(|| format!("Corner height out of range at {at:?}"))?;
            seeds
                .entry(v)
                .and_modify(|old| *old = (*old).max(h))
                .or_insert(h);
        }
    }
    // Propagate upper and lower bounds independently. A steep diagonal can span
    // two levels, an orthogonal edge at most one. Stop at unchanged ground.
    let mut heights = HashMap::new();
    for raise in [true, false] {
        let mut queue = std::collections::BinaryHeap::new();
        let priority = |h: u8| if raise { h } else { u8::MAX - h };
        for (&v, &h) in &seeds {
            queue.push((priority(h), v));
        }
        let mut visited = HashSet::new();
        while let Some((p, v)) = queue.pop() {
            if !visited.insert(v) {
                continue;
            }
            let h = priority(p);
            let old = surface.initial(v);
            if let Some(&fixed) = seeds.get(&v) {
                ensure!(
                    h == fixed,
                    "Incompatible slopes at vertex [{}, {}]. Leave more space between heights",
                    v.x,
                    v.y
                );
            } else if priority(old) >= p {
                continue;
            }
            if let Some(prev) = heights.insert(v, h) {
                ensure!(prev == h, "Conflicting slopes at [{}, {}]", v.x, v.y);
            }
            if p > 0 {
                queue.extend(surface.neighbours(v).into_iter().map(|n| (p - 1, n)));
            }
        }
    }
    let mut affected = BTreeSet::new();
    for &v in heights.keys() {
        for (i, (x, y)) in Surface::owners(v).into_iter().enumerate() {
            if v.part & (1 << i) != 0 {
                affected.insert([x as u16, y as u16]);
            }
        }
    }
    let mut result = BTreeMap::new();
    for at in affected {
        let [x, y] = at.map(i32::from);
        let g = surface.ground(x, y).context("Missing terrain")?;
        let corners = surface.corners(x, y).map(|v| {
            heights
                .get(&v)
                .copied()
                .unwrap_or_else(|| surface.initial(v))
        });
        let level = *corners.iter().min().unwrap();
        let pattern = corners.map(|z| z - level);
        let slope = if RAMPS.get(usize::from(g.slope)) == Some(&pattern) {
            g.slope
        } else {
            RAMPS.iter().position(|r| *r == pattern).with_context(|| {
                format!(
                    "Unsupported slope at {at:?} with corners {corners:?}. Leave a wider transition"
                )
            })? as u8
        };
        // A barrier can stop propagation, but it must not leave a new
        // vertical gap against a building, cliff, bridge or locked template.
        if level != g.value.level || slope != g.slope {
            let old = RAMPS
                .get(usize::from(g.slope))
                .with_context(|| format!("Unsupported slope at {at:?}"))?;
            for (dx, dy, edge) in [
                (-1, 0, [0, 3]),
                (1, 0, [1, 2]),
                (0, -1, [0, 1]),
                (0, 1, [3, 2]),
            ] {
                if edge
                    .into_iter()
                    .all(|i| corners[i] == g.value.level + old[i])
                {
                    continue;
                }
                let Some(neighbor) = crate::shore_tools::offset(at, dx, dy) else {
                    continue;
                };
                ensure!(
                    doc.check_cell(neighbor).is_err() || surface.ground(x + dx, y + dy).is_some(),
                    "A slope at {at:?} would disconnect protected terrain at {neighbor:?}"
                );
            }
            if let Some(id) = scene.palette.raw_ids.get(&g.value.tile) {
                let t = &scene.palette.templates[&(*id, 0)];
                ensure!(
                    t.width == 1 && t.height == 1,
                    "Cannot adjust part of a multi-cell template at {at:?}"
                );
            }
        }
        let mut terrain = TerrainValue { level, ..g.value };
        if let Some(&(target, _)) = goals.get(&at) {
            ensure!(
                level == target,
                "No room for a ramp at {at:?}. Leave a wider transition"
            );
        } else {
            if level == g.value.level && slope == g.slope {
                continue;
            }
            ensure!(
                corners.iter().all(|&h| h <= MAX_TERRAIN_LEVEL),
                "Corner height out of range at {at:?}"
            );
            if slope != g.slope {
                let ids = scene.palette.tile_ids.context("No ramp set")?;
                let id = u16::try_from(if slope == 0 {
                    ids.clear
                } else {
                    ensure!(ids.ramp_base >= 0, "Missing ramps");
                    ids.ramp_base + i32::from(slope) - 1
                })?;
                terrain.tile = *scene
                    .catalog
                    .raw_tiles
                    .get(&id)
                    .with_context(|| format!("Missing transition ramp {slope} at {at:?}"))?;
                terrain.sub = 0;
                ensure!(
                    source_slope(scene, terrain) == Some(slope),
                    "Invalid transition ramp {slope} at {at:?}"
                );
            }
        }
        result.insert(
            at,
            RegionCell {
                terrain,
                slope,
                cliff: false,
            },
        );
    }
    Ok(result)
}
