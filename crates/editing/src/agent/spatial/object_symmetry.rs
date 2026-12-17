//! Strict explicit object symmetry for unpublished spatial candidates.
use super::*;
use crate::editing::{Editor, SymmetryMode, symmetry};
use ra2_map_mcp::contracts::{SymmetryConfiguration, SymmetryMode as ContractMode};

fn axes(configuration: SymmetryConfiguration) -> (SymmetryMode, i16) {
    match configuration.mode {
        ContractMode::Off => (SymmetryMode::Off, 0),
        ContractMode::Horizontal => (SymmetryMode::Horizontal, configuration.horizontal_offset),
        ContractMode::Vertical => (SymmetryMode::Vertical, configuration.vertical_offset),
    }
}

pub(super) fn reflected_cell(
    scene: &MapScene,
    at: Cell,
    configuration: SymmetryConfiguration,
) -> Result<Cell> {
    Editor::validate_symmetry_configuration(scene, configuration)?;
    let (mode, offset) = axes(configuration);
    if mode == SymmetryMode::Off {
        return Ok(at);
    }
    let target = symmetry::mirror_cell(scene, at, mode, offset)
        .context("Object cell cannot map completely across the symmetry axis")?;
    Ok(target)
}

pub(super) fn reflected_record(
    record: &Record,
    at: Cell,
    configuration: SymmetryConfiguration,
) -> Result<Record> {
    let (mode, _) = axes(configuration);
    symmetry::mirror_record(record, at, mode)
}

pub(super) fn reflected_facing(
    record: &Record,
    source: &Record,
    configuration: SymmetryConfiguration,
) -> Result<Record> {
    let (mode, _) = axes(configuration);
    symmetry::reflected_facing(record, source, mode)
}

pub(super) fn find_counterpart(
    doc: &MapDocument,
    scene: &MapScene,
    source_id: u64,
    configuration: SymmetryConfiguration,
    mapping: &[ObjectIdentityPair],
    aliases: &BTreeMap<String, u64>,
) -> Result<Option<u64>> {
    let source = doc.record(source_id).context("Object no longer exists")?;
    let Some(at) = source.cell() else {
        bail!("Object has no spatial cell")
    };
    let target = reflected_cell(scene, at, configuration)?;
    if target == at {
        return Ok(None);
    }
    let specified = mapping
        .iter()
        .filter_map(|pair| {
            let from = identity(&pair.object_id, aliases).ok()?;
            let to = identity(&pair.counterpart_id, aliases).ok()?;
            (from == source_id)
                .then_some(to)
                .or_else(|| (to == source_id).then_some(from))
        })
        .collect::<BTreeSet<_>>();
    ensure!(
        specified.len() <= 1,
        "Duplicate counterpart mappings for object {source_id}"
    );
    if let Some(&id) = specified.first() {
        let record = doc
            .record(id)
            .context("Mapped counterpart no longer exists")?;
        ensure!(
            id != source_id && record.section == source.section && record.cell() == Some(target),
            "Mapped counterpart {id} does not match reflected object {source_id} at {target:?}"
        );
        return Ok(Some(id));
    }
    let matches = doc
        .record_iter()
        .filter_map(|(id, candidate)| {
            (id != source_id
                && candidate.section == source.section
                && candidate.type_id() == source.type_id()
                && candidate.cell() == Some(target))
            .then_some(id)
        })
        .collect::<Vec<_>>();
    ensure!(
        matches.len() <= 1,
        "Ambiguous counterpart for object {source_id} at {target:?}; provide counterpart_mapping with exact object identities"
    );
    Ok(matches.first().copied())
}

pub(super) fn validate_mapping(
    mapping: &[ObjectIdentityPair],
    aliases: &BTreeMap<String, u64>,
) -> Result<()> {
    let mut used = BTreeSet::new();
    let mut pairs = BTreeSet::new();
    for pair in mapping {
        let source = identity(&pair.object_id, aliases)?;
        let target = identity(&pair.counterpart_id, aliases)?;
        ensure!(
            source != target,
            "Counterpart mapping contains a self identity"
        );
        ensure!(
            used.insert(source) && used.insert(target),
            "Counterpart mappings must be disjoint one-to-one pairs"
        );
        let key = if source < target {
            (source, target)
        } else {
            (target, source)
        };
        ensure!(
            pairs.insert(key),
            "Counterpart mapping contains a duplicate pair"
        );
    }
    Ok(())
}
