//! Use the same flat-subtile filter for the menu, planning and LAT validation.
use super::*;
use ra2_map_assets::{catalog::TerrainBrush, terrain_library::TerrainCategory};

fn flat_group(
    scene: &MapScene,
    tile: u16,
    sub: u8,
) -> Option<&ra2_map_assets::terrain_library::TerrainGroup> {
    let group = scene.palette.groups.get(&tile)?;
    let cell = scene
        .palette
        .templates
        .get(&(tile, 0))?
        .cells
        .get(usize::from(sub))?
        .as_ref()?;
    (group.category == TerrainCategory::Ground && cell.height == 0 && cell.slope == 0)
        .then_some(group)
}

pub(super) fn is_flat(scene: &MapScene, value: TerrainValue) -> bool {
    scene
        .palette
        .raw_ids
        .get(&value.tile)
        .and_then(|&tile| flat_group(scene, tile, value.sub))
        .is_some()
}

fn materials(
    scene: &MapScene,
) -> impl Iterator<
    Item = (
        &ra2_map_assets::terrain_library::TerrainGroup,
        &TerrainBrush,
    ),
> {
    scene
        .brushes
        .iter()
        .filter(|b| b.key.variant == 0)
        .filter_map(|brush| {
            let group = flat_group(scene, brush.key.tile_id, brush.key.sub_tile)?;
            Some((group, brush))
        })
}

pub fn ground_groups(scene: &MapScene) -> BTreeMap<u16, String> {
    let mut groups = BTreeMap::new();
    for (group, _) in materials(scene) {
        groups.entry(group.id).or_insert_with(|| group.name.clone());
    }
    groups
}

pub(super) fn generate(
    doc: &MapDocument,
    scene: &MapScene,
    eligible: &BTreeMap<Cell, TerrainValue>,
    config: &Config,
    reset: bool,
    variation: u64,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    if !reset && config.ground.iter().all(|group| group.chance == 0) {
        return Ok(BTreeMap::new());
    }
    let mut starts = BTreeMap::<u16, u16>::new();
    for (&tile, group) in &scene.palette.groups {
        starts
            .entry(group.id)
            .and_modify(|v| *v = (*v).min(tile))
            .or_insert(tile);
    }
    let mut by_set = BTreeMap::<u16, Vec<_>>::new();
    for (group, brush) in materials(scene) {
        by_set.entry(group.id).or_default().push(brush);
    }
    let choices = scatter::Distribution::build(&config.ground, |group| {
        let indexes = group.numbers::<u16>()?;
        let mut choices = Vec::new();
        for id in &group.items {
            let brushes = by_set.get(id).ok_or_else(|| {
                anyhow::anyhow!(tr!(terrain.local_generator_missing_asset, id = id))
            })?;
            let relative = |brush: &TerrainBrush| brush.key.tile_id - starts[id];
            for index in &indexes {
                ensure!(
                    brushes.iter().any(|b| relative(b) == *index),
                    tr!(terrain.local_generator_bad_index, id = id, index = index)
                );
            }
            // Select sets uniformly first, regardless of the number of variants.
            choices.push(
                brushes
                    .iter()
                    .copied()
                    .filter(|b| indexes.is_empty() || indexes.contains(&relative(b)))
                    .collect::<Vec<_>>(),
            );
        }
        Ok(choices)
    })?;
    let mut fork = doc.fork();
    let mut touched = BTreeSet::new();
    if reset {
        let clear = terrain_tools::clear_terrain(scene);
        for (&at, &old) in eligible {
            let new = TerrainValue {
                tile: clear.tile,
                sub: clear.sub,
                ..old
            };
            if old != new {
                fork.set(Target::Terrain(at), Some(Value::Terrain(new)))?;
                touched.insert(at);
            }
        }
    }
    for (at, variants) in choices.patches(eligible, variation, config.scale) {
        let brush = variants[scatter::at(variation, at, 31) as usize % variants.len()];
        let old = eligible[&at];
        let new = TerrainValue {
            tile: brush.raw,
            sub: brush.key.sub_tile,
            ..old
        };
        if old != new || touched.contains(&at) {
            fork.set(Target::Terrain(at), Some(Value::Terrain(new)))?;
            touched.insert(at);
        }
    }
    if touched.is_empty() {
        return Ok(BTreeMap::new());
    }
    // Recalculate on a fork. Check the final diff, including the two-cell halo,
    // before exposing any changes to the editor. Never truncate a transition.
    touched.extend(terrain_tools::recalculate(&mut fork, scene, &touched)?);
    let mut changes = BTreeMap::new();
    for at in touched {
        let old = terrain_tools::value(doc, scene, at);
        let new = terrain_tools::value(&fork, scene, at);
        if old == new {
            continue;
        }
        ensure!(
            eligible.contains_key(&at),
            tr!(terrain.local_generator_transition_outside)
        );
        ensure!(
            old.level == new.level && old.ice == new.ice && is_flat(scene, new),
            tr!(terrain.local_generator_transition_invalid)
        );
        changes.insert(at, new);
    }
    Ok(changes)
}
