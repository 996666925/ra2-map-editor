//! Ordered House BaseClass nodes. Numeric keys use native `%03d` formatting.
use crate::{
    document::{Cell, MapDocument, Target, Value},
    mission::{self, Kind},
};
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::tr;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const SUPPRESSED: &str = "YRMapEditorProductionBaseNodes";

pub const MAX_NODES: usize = 10_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Preserve extension columns and old encoding when moving or reordering.
    pub raw: Vec<u8>,
    pub building: String,
    pub cell: Cell,
}
impl Node {
    pub fn parse(raw: Vec<u8>) -> Result<Self> {
        let f: Vec<_> = raw.split(|b| *b == b',').collect();
        ensure!(f.len() >= 3, tr!(document.enter_node_type_x_y));
        let building = std::str::from_utf8(f[0])?.trim().to_owned();
        ensure!(
            !building.is_empty() && building.is_ascii(),
            tr!(document.invalid_node_type)
        );
        // Negative controls are planner instructions, never building IDs.
        if building.starts_with('-') {
            building
                .parse::<i32>()
                .context(tr!(document.invalid_control_node))?;
        }
        let x = std::str::from_utf8(f[1])?
            .trim()
            .parse::<u16>()
            .context(tr!(document.invalid_node_x_coordinate))?;
        let y = std::str::from_utf8(f[2])?
            .trim()
            .parse::<u16>()
            .context(tr!(document.invalid_node_y_coordinate))?;
        ensure!(
            x <= i16::MAX as u16 && y <= i16::MAX as u16,
            tr!(document.node_coordinates_exceed_signed_16_bit)
        );
        Ok(Self {
            raw,
            building,
            cell: [x, y],
        })
    }
    pub fn new(building: &str, cell: Cell) -> Result<Self> {
        mission::identifier(building)?;
        Self::parse(format!("{building},{},{}", cell[0], cell[1]).into_bytes())
    }
    pub fn moved(&self, cell: Cell) -> Result<Self> {
        let mut f: Vec<_> = self.raw.split(|b| *b == b',').map(<[u8]>::to_vec).collect();
        f[1] = cell[0].to_string().into_bytes();
        f[2] = cell[1].to_string().into_bytes();
        Self::parse(f.join(&b','))
    }
    pub fn control(&self) -> bool {
        self.building.starts_with('-')
    }
}

fn read_active(doc: &MapDocument, house: &str) -> Result<Vec<Node>> {
    ensure!(
        mission::ids(doc, Kind::House).iter().any(|id| id == house),
        tr!(document.house_not_registered)
    );
    let fields = doc.ini_entries(house);
    let keys: BTreeSet<_> = fields.iter().map(|(_, k, _)| k).collect();
    ensure!(
        keys.len() == fields.len(),
        tr!(document.house_duplicate_fields_resolve_them_first)
    );
    let bodies = doc
        .base
        .raw
        .lines
        .iter()
        .filter(|line| {
            line.section == house
                && doc.base.raw.bytes[line.bytes.clone()]
                    .trim_ascii_start()
                    .starts_with(b"[")
        })
        .count();
    ensure!(
        bodies <= 1,
        tr!(document.house_duplicate_sections_resolve_them_first)
    );
    let count = doc
        .ini_value(house, "NodeCount")
        .map(|v| {
            std::str::from_utf8(&v)?
                .trim()
                .parse::<usize>()
                .context(tr!(document.invalid_node_count))
        })
        .transpose()?
        .unwrap_or(0);
    ensure!(
        count <= MAX_NODES,
        tr!(
            document.node_count_exceeds_editor_limit_max,
            max = MAX_NODES
        )
    );
    (0..count)
        .map(|i| {
            Node::parse(
                doc.ini_value(house, &format!("{i:03}"))
                    .with_context(|| tr!(document.missing_node_i, i = format!("{i:03}")))?,
            )
            .with_context(|| tr!(document.node_i, i = format!("{i:03}")))
        })
        .collect()
}

fn suppressed_nodes(doc: &MapDocument, house: &str) -> Result<BTreeMap<usize, Node>> {
    let mut nodes = BTreeMap::new();
    for (_, key, raw) in doc.physical_ini_entries(SUPPRESSED) {
        let Some((owner, index)) = key.rsplit_once(',') else {
            continue;
        };
        if owner != house {
            continue;
        }
        let index = index
            .parse::<usize>()
            .context(tr!(document.invalid_base_node_index_production))?;
        ensure!(
            index < MAX_NODES,
            tr!(document.base_node_index_production_restrictions_out)
        );
        ensure!(
            nodes.insert(index, Node::parse(raw)?).is_none(),
            tr!(document.duplicate_base_node_backup_production)
        );
    }
    Ok(nodes)
}

/// Authoring sees the full plan, including nodes temporarily excluded from
/// the compact plan consumed by the engine.
pub fn read(doc: &MapDocument, house: &str) -> Result<Vec<Node>> {
    let mut nodes = read_active(doc, house)?;
    let suppressed = suppressed_nodes(doc, house)?;
    ensure!(
        nodes.len() + suppressed.len() <= MAX_NODES,
        tr!(document.node_count_exceeds_editor_limit)
    );
    for (index, node) in suppressed {
        nodes.insert(index.min(nodes.len()), node);
    }
    Ok(nodes)
}

fn suppressed_key(house: &str, index: usize) -> String {
    format!("{house},{index:03}")
}

pub(crate) fn has_production_nodes(
    doc: &MapDocument,
    house: &str,
    blocked: &BTreeSet<String>,
) -> bool {
    doc.physical_ini_entries(SUPPRESSED)
        .iter()
        .any(|(_, key, _)| {
            key.rsplit_once(',')
                .is_some_and(|(owner, _)| owner == house)
        })
        || has_blocked_active_node(doc, house, blocked)
}

pub(crate) fn has_blocked_active_node(
    doc: &MapDocument,
    house: &str,
    blocked: &BTreeSet<String>,
) -> bool {
    if blocked.is_empty() {
        return false;
    }
    let count = doc.ini_text(house, "NodeCount");
    let count = if count.is_empty() {
        0
    } else {
        // A matching row in an ambiguous plan must reach the strict reader.
        count.trim().parse::<usize>().unwrap_or(usize::MAX)
    };
    doc.ini_entries(house).iter().any(|(_, key, raw)| {
        key.parse::<usize>()
            .is_ok_and(|index| index < count && *key == format!("{index:03}"))
            && raw
                .split(|&b| b == b',')
                .next()
                .and_then(|token| std::str::from_utf8(token).ok())
                .is_some_and(|building| blocked.contains(&building.trim().to_ascii_uppercase()))
    })
}

pub(crate) type PlanUpdate = (String, String, Option<Vec<u8>>);

pub(crate) fn plan_updates(
    doc: &MapDocument,
    house: &str,
    nodes: &[Node],
) -> Result<Vec<PlanUpdate>> {
    let old = read_active(doc, house)?;
    ensure!(
        nodes.len() <= MAX_NODES,
        tr!(document.node_count_exceeds_editor_limit)
    );
    let blocked = crate::production_settings::blocked_ai_buildings(doc);
    let mut active = Vec::new();
    let mut suppressed = BTreeMap::new();
    for (index, node) in nodes.iter().enumerate() {
        let checked = Node::parse(node.raw.clone())?;
        if blocked.contains(&checked.building.to_ascii_uppercase()) {
            suppressed.insert(index, checked);
        } else {
            active.push(checked);
        }
    }
    if old.len() < active.len() {
        let existing = doc.physical_ini_entries(house);
        for index in old.len()..active.len() {
            let key = format!("{index:03}");
            ensure!(
                existing
                    .iter()
                    .all(|(_, existing_key, _)| *existing_key != key),
                tr!(document.key_outside_node_count_resolve_orphan, key = key)
            );
        }
    }
    let mut edits = Vec::new();
    for index in 0..old.len().max(active.len()) {
        if old.get(index) != active.get(index) {
            edits.push((
                house.into(),
                format!("{index:03}"),
                active.get(index).map(|node| node.raw.clone()),
            ));
        }
    }
    if old.len() != active.len() {
        edits.push((
            house.into(),
            "NodeCount".into(),
            Some(active.len().to_string().into_bytes()),
        ));
    }
    for (index, _) in suppressed_nodes(doc, house)? {
        if !suppressed.contains_key(&index) {
            edits.push((SUPPRESSED.into(), suppressed_key(house, index), None));
        }
    }
    for (index, node) in suppressed {
        let key = suppressed_key(house, index);
        if doc.ini_value(SUPPRESSED, &key).as_ref() != Some(&node.raw) {
            edits.push((SUPPRESSED.into(), key, Some(node.raw)));
        }
    }
    Ok(edits)
}

/// Does not commit history; callers combine node and structure changes in one command.
pub fn write(doc: &mut MapDocument, house: &str, nodes: &[Node]) -> Result<()> {
    let edits = plan_updates(doc, house, nodes)?;
    doc.atomic(|doc| {
        for (section, key, value) in edits {
            doc.set_ini(&section, &key, value)?;
        }
        Ok(())
    })
}

pub fn append(doc: &mut MapDocument, house: &str, building: &str, at: Cell) -> Result<usize> {
    ensure!(
        doc.terrain(at).is_some(),
        tr!(document.node_outside_map_grid)
    );
    let mut nodes = read(doc, house)?;
    nodes.push(Node::new(building, at)?);
    write(doc, house, &nodes)?;
    Ok(nodes.len() - 1)
}
pub fn move_node(doc: &mut MapDocument, house: &str, index: usize, at: Cell) -> Result<()> {
    ensure!(
        doc.terrain(at).is_some(),
        tr!(document.node_outside_map_grid)
    );
    let mut nodes = read(doc, house)?;
    let node = nodes
        .get_mut(index)
        .context(tr!(document.node_no_longer_exists))?;
    *node = node.moved(at)?;
    write(doc, house, &nodes)
}
pub fn remove(doc: &mut MapDocument, house: &str, index: usize) -> Result<()> {
    let mut nodes = read(doc, house)?;
    ensure!(index < nodes.len(), tr!(document.node_no_longer_exists));
    nodes.remove(index);
    write(doc, house, &nodes)
}
pub fn reorder(doc: &mut MapDocument, house: &str, from: usize, to: usize) -> Result<()> {
    let mut nodes = read(doc, house)?;
    ensure!(
        from < nodes.len() && to < nodes.len(),
        tr!(document.node_no_longer_exists)
    );
    let node = nodes.remove(from);
    nodes.insert(to, node);
    write(doc, house, &nodes)
}

pub fn matching_structures(doc: &MapDocument, house: &str, node: &Node) -> Vec<u64> {
    doc.records()
        .iter()
        .filter_map(|(&id, r)| {
            (r.section == "Structures"
                && r.cell() == Some(node.cell)
                && r.type_id().eq_ignore_ascii_case(&node.building)
                && r.fields().first().is_some_and(|owner| owner == house))
            .then_some(id)
        })
        .collect()
}
/// Only the selected, matching placed building is changed. Node order is independent.
pub fn set_rebuild(doc: &mut MapDocument, house: &str, index: usize, rebuild: bool) -> Result<()> {
    let nodes = read(doc, house)?;
    let node = nodes
        .get(index)
        .context(tr!(document.node_no_longer_exists))?;
    let ids = matching_structures(doc, house, node);
    ensure!(
        ids.len() == 1,
        tr!(document.exactly_one_building_match_node_s)
    );
    let record = doc.records()[&ids[0]].patched(&[(8, u8::from(rebuild).to_string())])?;
    doc.set(Target::Record(ids[0]), Some(Value::Record(record)))
}

/// Add missing plan sites without changing existing plan order or control nodes.
pub fn import_structures(doc: &mut MapDocument, house: &str) -> Result<usize> {
    let mut nodes = read(doc, house)?;
    let before = nodes.len();
    for r in doc.records().values().filter(|r| {
        r.section == "Structures" && r.fields().first().is_some_and(|owner| owner == house)
    }) {
        let cell = r
            .cell()
            .context(tr!(document.invalid_building_coordinates))?;
        if !nodes
            .iter()
            .any(|n| n.cell == cell && n.building.eq_ignore_ascii_case(&r.type_id()))
        {
            ensure!(
                doc.terrain(cell).is_some(),
                tr!(document.building_outside_map)
            );
            nodes.push(Node::new(&r.type_id(), cell)?);
        }
    }
    write(doc, house, &nodes)?;
    Ok(nodes.len() - before)
}

#[cfg(test)]
mod tests;
