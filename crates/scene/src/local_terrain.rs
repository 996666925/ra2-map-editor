//! Produce one validated, deterministic edit for both the canvas and history.
use crate::{map::MapScene, placement, terrain_tools};
use anyhow::{Result, ensure};
use ra2_map_document::document::{
    Cell, MapDocument, NO_OVERLAY_ID, Record, Target, TerrainValue, Value,
};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet};

mod ground;
mod scatter;

pub use ground::ground_groups;

use serde::{Deserialize, Serialize};

pub const FULL: u32 = 1_000_000;
pub const MAX_GROUPS: usize = 10;

/// Probability in millionths. Keep editable index lists as text so a partially
/// typed value cannot silently fall back to every tile or overlay frame.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group<T> {
    pub chance: u32,
    pub items: Vec<T>,
    #[serde(default)]
    pub options: String,
}

impl<T> Group<T> {
    pub fn new(chance: u32, items: Vec<T>) -> Self {
        Self {
            chance,
            items,
            options: String::new(),
        }
    }

    pub fn numbers<N: std::str::FromStr>(&self) -> Result<Vec<N>> {
        if self.options.trim().is_empty() {
            return Ok(Vec::new());
        }
        self.options
            .split([',', '，'])
            .map(|v| {
                v.trim().parse().map_err(|_| {
                    anyhow::anyhow!(tr!(terrain.local_generator_bad_numbers, value = v))
                })
            })
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub ground: Vec<Group<u16>>,
    pub terrain: Vec<Group<String>>,
    pub overlays: Vec<Group<String>>,
    pub smudges: Vec<Group<String>>,
    pub spacing: u8,
    pub scale: u8,
    pub clusters: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            ground: Vec::new(),
            terrain: Vec::new(),
            overlays: Vec::new(),
            smudges: Vec::new(),
            spacing: 1,
            scale: 25,
            clusters: false,
        }
    }
}

impl Config {
    pub fn validate(&self) -> Result<()> {
        fn valid<T>(groups: &[Group<T>]) -> bool {
            groups.len() <= MAX_GROUPS
                && groups
                    .iter()
                    .all(|g| g.chance <= FULL && (g.chance == 0 || !g.items.is_empty()))
        }
        ensure!(
            valid(&self.ground)
                && valid(&self.terrain)
                && valid(&self.overlays)
                && valid(&self.smudges)
                && (1..=32).contains(&self.spacing)
                && self.scale > 0,
            tr!(terrain.local_generator_invalid_settings)
        );
        for g in &self.ground {
            g.numbers::<u16>()?;
        }
        for g in &self.overlays {
            g.numbers::<u8>()?;
        }
        Ok(())
    }
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    #[default]
    Ground,
    Terrain,
    Overlay,
    Smudge,
}

/// An explicit one-shot action. Destructive choices never travel in a preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Generate,
    Clear(Layer),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    pub action: Action,
    hidden: HiddenLayers,
    pub cleared: BTreeSet<Cell>,
    removed: BTreeSet<u64>,
    pub ground: BTreeMap<Cell, TerrainValue>,
    pub overlays: Vec<(Cell, u16, u8)>,
    pub eligible_ground: usize,
    pub blocked: usize,
    pub cells: BTreeSet<Cell>,
    smudges: Vec<Record>,
    objects: Vec<Record>,
}

// Move the original values out of the active plan until the layer is restored.
// Both drawing and applying then see only the visible layers.
#[derive(Debug, Default, PartialEq, Eq)]
struct HiddenLayers {
    ground: BTreeMap<Cell, TerrainValue>,
    overlays: Vec<(Cell, u16, u8)>,
    smudges: Vec<Record>,
    objects: Vec<Record>,
}

impl Plan {
    pub fn smudges(&self) -> &[Record] {
        &self.smudges
    }
    pub fn objects(&self) -> &[Record] {
        &self.objects
    }

    pub fn has_layer(&self, layer: Layer) -> bool {
        self.action == Action::Generate
            && match layer {
                Layer::Ground => !self.ground.is_empty(),
                Layer::Terrain => !self.objects.is_empty(),
                Layer::Overlay => !self.overlays.is_empty(),
                Layer::Smudge => !self.smudges.is_empty(),
            }
    }

    pub fn can_restore(&self, layer: Layer) -> bool {
        match self.action {
            Action::Clear(target) => target == layer && !self.cleared.is_empty(),
            Action::Generate => match layer {
                Layer::Ground => !self.hidden.ground.is_empty(),
                Layer::Terrain => !self.hidden.objects.is_empty(),
                Layer::Overlay => !self.hidden.overlays.is_empty(),
                Layer::Smudge => !self.hidden.smudges.is_empty(),
            },
        }
    }

    pub fn toggle_generated_layer(&mut self, scene: &MapScene, layer: Layer) -> Result<()> {
        ensure!(
            self.has_layer(layer) || (self.action == Action::Generate && self.can_restore(layer)),
            tr!(terrain.local_generator_stale)
        );
        use std::mem::swap;
        match layer {
            Layer::Ground => swap(&mut self.ground, &mut self.hidden.ground),
            Layer::Overlay => swap(&mut self.overlays, &mut self.hidden.overlays),
            Layer::Terrain => swap(&mut self.objects, &mut self.hidden.objects),
            Layer::Smudge => swap(&mut self.smudges, &mut self.hidden.smudges),
        }
        let mut occupied: BTreeSet<_> = self.overlays.iter().map(|entry| entry.0).collect();
        occupied.extend(self.objects().iter().filter_map(Record::cell));
        for record in self.smudges() {
            if let Some(at) = record.cell() {
                occupied.extend(footprint(at, smudge_size(scene, &record.type_id())?));
            }
        }
        occupied.extend(self.ground.keys().copied());
        self.cells = occupied;
        Ok(())
    }

    // Plan the changed connection frames on a fork. Neighbors can be outside
    // the selection, so show them as edits, never as cells to be cleared.
    fn repair_cleared_walls(&mut self, doc: &MapDocument, scene: &MapScene) -> Result<()> {
        let walls: BTreeSet<_> = self
            .cleared
            .iter()
            .copied()
            .filter(|&at| {
                let id = doc.overlay(at).0;
                scene
                    .catalog
                    .overlays
                    .get(usize::from(id))
                    .is_some_and(|name| {
                        scene
                            .catalog
                            .rules
                            .section_or_empty(name)
                            .read_bool("Wall", false)
                    })
            })
            .collect();
        if walls.is_empty() {
            return Ok(());
        }
        let mut fork = doc.fork();
        for &at in &walls {
            fork.set(Target::Overlay(at), Some(Value::Overlay(NO_OVERLAY_ID, 0)))?;
        }
        for at in terrain_tools::connect_walls(&mut fork, scene, &walls)? {
            let (id, data) = fork.overlay(at);
            // Leave unrelated wall types and their authored frames alone.
            if terrain_tools::neighbors(at).any(|n| walls.contains(&n) && doc.overlay(n).0 == id) {
                self.overlays.push((at, id, data));
                self.cells.insert(at);
            }
        }
        Ok(())
    }

    /// The editor owns the surrounding atomic history transaction.
    pub fn apply(self, doc: &mut MapDocument) -> Result<()> {
        for id in self.removed {
            doc.set(Target::Record(id), None)?;
        }
        if self.action == Action::Clear(Layer::Overlay) {
            for &at in &self.cleared {
                doc.set(Target::Overlay(at), Some(Value::Overlay(NO_OVERLAY_ID, 0)))?;
            }
        }
        for (at, value) in self.ground {
            doc.set(Target::Terrain(at), Some(Value::Terrain(value)))?;
        }
        for (at, id, data) in self.overlays {
            doc.set(Target::Overlay(at), Some(Value::Overlay(id, data)))?;
        }
        let mut records = self.smudges;
        records.extend(self.objects);
        if !records.is_empty() {
            doc.insert_records(records)?;
        }
        Ok(())
    }
}

fn smudge_size(scene: &MapScene, id: &str) -> Result<[u16; 2]> {
    let rules = scene.catalog.rules.section_or_empty(id);
    let [w, h] = ["Width", "Height"].map(|key| rules.read_int(key, 1));
    ensure!(
        (1..=32).contains(&w) && (1..=32).contains(&h),
        tr!(terrain.local_generator_bad_size, id = id)
    );
    Ok([w as u16, h as u16])
}

fn footprint([x, y]: Cell, [w, h]: [u16; 2]) -> impl Iterator<Item = Cell> {
    (x..x.saturating_add(w)).flat_map(move |a| (y..y.saturating_add(h)).map(move |b| [a, b]))
}

fn eligible_cells(
    doc: &MapDocument,
    scene: &MapScene,
    scope: &BTreeSet<Cell>,
    clear: Option<Layer>,
    removed: &mut BTreeSet<u64>,
    cleared: &mut BTreeSet<Cell>,
) -> Result<BTreeMap<Cell, TerrainValue>> {
    let mut cells = BTreeMap::new();
    for &at in scope {
        if doc.contains_cell(at)
            && (doc.overlay(at).0 == NO_OVERLAY_ID || clear == Some(Layer::Overlay))
        {
            let value = terrain_tools::value(doc, scene, at);
            if ground::is_flat(scene, value) {
                cells.insert(at, value);
            }
        }
    }
    // Keep read-only includes, occupied cells and partially selected footprints
    // protected even during an explicit single-layer clear.
    let mut candidates = Vec::new();
    let records = doc
        .record_iter()
        .map(|(id, r)| (Some(id), r))
        .chain(scene.included_records().map(|r| (None, r)));
    for (id, record) in records {
        let Some(at) = record.cell() else {
            continue;
        };
        let (layer, area) = match record.section.as_str() {
            "Structures" => (None, placement::footprint(scene, record)?),
            "Smudge" => (
                Some(Layer::Smudge),
                footprint(at, smudge_size(scene, &record.type_id())?).collect(),
            ),
            "Terrain" => (Some(Layer::Terrain), vec![at]),
            _ => {
                cells.remove(&at);
                continue;
            }
        };
        if let Some(id) = id
            && clear.is_some()
            && layer == clear
            && area.iter().all(|c| cells.contains_key(c))
        {
            candidates.push((id, area));
        } else {
            for c in area {
                cells.remove(&c);
            }
        }
    }
    for (id, area) in candidates {
        if area.iter().all(|c| cells.contains_key(c)) {
            removed.insert(id);
            cleared.extend(area);
        } else {
            for c in area {
                cells.remove(&c);
            }
        }
    }
    if clear == Some(Layer::Overlay) {
        cleared.extend(
            cells
                .keys()
                .copied()
                .filter(|&c| doc.overlay(c).0 != NO_OVERLAY_ID),
        );
    }
    Ok(cells)
}

pub fn plan_action(
    doc: &MapDocument,
    scene: &MapScene,
    scope: &BTreeSet<Cell>,
    config: &Config,
    action: Action,
    variation: u64,
    auto_walls: bool,
) -> Result<Plan> {
    ensure!(
        !scope.is_empty(),
        tr!(terrain.local_generator_select_region)
    );
    let single;
    let (config, clear) = match action {
        Action::Generate => (config, None),
        Action::Clear(layer) => {
            single = Config::default();
            (&single, Some(layer))
        }
    };
    config.validate()?;
    let mut removed = BTreeSet::new();
    let mut cleared = BTreeSet::new();
    let eligible = eligible_cells(doc, scene, scope, clear, &mut removed, &mut cleared)?;
    let ground = ground::generate(
        doc,
        scene,
        &eligible,
        config,
        clear == Some(Layer::Ground),
        variation,
    )?;
    if clear == Some(Layer::Ground) {
        cleared.extend(ground.keys().copied());
    }
    let mut result = Plan {
        action,
        hidden: HiddenLayers::default(),
        removed,
        cells: ground
            .keys()
            .copied()
            .chain(cleared.iter().copied())
            .collect(),
        cleared,
        ground,
        eligible_ground: eligible.len(),
        blocked: scope.len() - eligible.len(),
        overlays: Vec::new(),
        smudges: Vec::new(),
        objects: Vec::new(),
    };
    if action == Action::Generate {
        scatter::populate(doc, scene, &eligible, config, variation, &mut result)?;
    } else if auto_walls && clear == Some(Layer::Overlay) {
        result.repair_cleared_walls(doc, scene)?;
    }
    Ok(result)
}
