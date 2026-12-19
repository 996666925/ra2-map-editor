//! Explicit, previewed global migration for a newly copied difficulty variant.
//!
//! Wire as `mission::difficulty`. No names, difficulty labels, local variables or
//! numeric conventions imply a global mapping. The caller supplies the installed
//! global catalog; `mission::ids(Global)` is a range, not an existence catalog.
//! Preview owns a sealed plan, bound to the document and its edit revision. Apply
//! is atomic and leaves one pending edit for the caller to commit (or cancel).
use super::copy_safety::{audit_copies, number, rows, tokens};
use super::{Kind, authoring, graph, ids, next_id, references, same_id, schema};
use crate::document::MapDocument;
use anyhow::{Context, Result, ensure};
use ra2_map_i18n::{source, tr};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dependencies {
    Shared,
    Independent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalMapping {
    pub source: u32,
    pub target: u32,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub trigger: String,
    /// 0 = Easy, 1 = Normal, 2 = Hard, matching authoring::duplicate_variant.
    pub difficulty: usize,
    pub dependencies: Dependencies,
    pub mappings: Vec<GlobalMapping>,
    /// Caller-certified IDs from active non-map rules or an explicit user declaration.
    /// Never infer this set from EditorGlobalNames, selected targets, source operands,
    /// or the built-in numeric range. User-declared IDs do not create engine slots.
    pub global_catalog: BTreeSet<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub kind: Kind,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allocation {
    /// None only for a new tag synthesized when the source has no tag.
    pub source: Option<Definition>,
    pub target: Definition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Instruction {
    Event {
        row: usize,
    },
    Action {
        row: usize,
    },
    /// The physical numeric key, not a dense row ordinal (sparse keys survive).
    Script {
        key: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub definition: Definition,
    pub section: String,
    pub key: String,
    pub instruction: Instruction,
    /// Zero-based CSV column within the instruction, including opcode/type.
    pub parameter: usize,
    /// Trimmed operand range in the pre-migration INI value, not the whole file.
    pub bytes: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub location: Location,
    pub source: u32,
    pub target: u32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Blocker {
    /// This operand would need migration, but is in a reused original definition.
    SharedReference(Change),
    /// Cannot inspect an installation-only/missing dependency. Nonidentity
    /// migration must not claim to cover that dependency's globals.
    UnresolvedDependency(Definition),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpaqueInstruction {
    pub definition: Definition,
    pub section: String,
    pub key: String,
    pub instruction: Instruction,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Plan {
    trigger: String,
    allocations: Vec<Allocation>,
    changes: Vec<Change>,
    blockers: Vec<Blocker>,
    opaque: Vec<OpaqueInstruction>,
    unused_mappings: Vec<GlobalMapping>,
}

/// Immutable review artifact. Opaque instructions are retained verbatim, not
/// covered by migration. UI should show both these notices and any blockers.
/// Discard the preview if the active catalog/resource context changes; its owned
/// request is a snapshot, not a live catalog lookup.
#[derive(Clone, Debug)]
pub struct Preview {
    identity: (u64, u64, u64),
    request: Request,
    plan: Plan,
}
impl Preview {
    pub fn trigger(&self) -> &str {
        &self.plan.trigger
    }
    pub fn allocations(&self) -> &[Allocation] {
        &self.plan.allocations
    }
    pub fn changes(&self) -> &[Change] {
        &self.plan.changes
    }
    pub fn blockers(&self) -> &[Blocker] {
        &self.plan.blockers
    }
    pub fn opaque_instructions(&self) -> &[OpaqueInstruction] {
        &self.plan.opaque
    }
    pub fn unused_mappings(&self) -> &[GlobalMapping] {
        &self.plan.unused_mappings
    }
    pub fn can_apply(&self) -> bool {
        self.plan.blockers.is_empty()
    }
}

fn identity(doc: &MapDocument) -> (u64, u64, u64) {
    (doc.id, doc.state_id, doc.edit_revision())
}

/// Dry run; no edits, pending-transaction changes or revision changes on `doc`.
pub fn preview(doc: &MapDocument, request: &Request) -> Result<Preview> {
    let mut fork = doc.fork();
    let plan = build(&mut fork, request)?;
    Ok(Preview {
        identity: identity(doc),
        request: request.clone(),
        plan,
    })
}

/// Explicit confirmation of the sealed preview. Returns the new root trigger ID.
/// Any failure restores all pending edits that predated this command. No commit.
pub fn apply(doc: &mut MapDocument, preview: &Preview) -> Result<String> {
    ensure!(
        identity(doc) == preview.identity,
        tr!(mission.difficulty_migration_preview_expired_preview)
    );
    ensure!(
        preview.can_apply(),
        tr!(mission.migration_affects_shared_dependencies)
    );
    doc.atomic(|doc| {
        let plan = build(doc, &preview.request)?;
        ensure!(
            plan == preview.plan,
            tr!(mission.difficulty_copy_migration_location_changed)
        );
        write_changes(doc, &plan)?;
        Ok(plan.trigger)
    })
}

fn mappings(request: &Request) -> Result<BTreeMap<u32, u32>> {
    ensure!(request.difficulty < 3, tr!(mission.difficulty_0_1_2));
    let in_range = |value: u32| (value as usize) < crate::campaign::GLOBAL_COUNT;
    ensure!(
        request.global_catalog.iter().all(|v| in_range(*v)),
        tr!(mission.global_variable_catalog_contains_out_range)
    );
    let mut result = BTreeMap::new();
    for mapping in &request.mappings {
        ensure!(
            in_range(mapping.source) && in_range(mapping.target),
            tr!(common.global_variable_0_49)
        );
        ensure!(
            request.global_catalog.contains(&mapping.target),
            tr!(
                mission.target_global_variable_target_missing,
                target = mapping.target
            )
        );
        ensure!(
            result.insert(mapping.source, mapping.target).is_none(),
            tr!(
                mission.source_global_variable_source_mapped_more,
                source = mapping.source
            )
        );
    }
    Ok(result)
}

fn definition(kind: Kind, id: &str) -> Definition {
    Definition {
        kind,
        id: id.into(),
    }
}
fn supported(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Trigger | Kind::Tag | Kind::Team | Kind::Script | Kind::TaskForce | Kind::AiTrigger
    )
}

fn build(doc: &mut MapDocument, request: &Request) -> Result<Plan> {
    let mapping = mappings(request)?;
    let source = ids(doc, Kind::Trigger)
        .into_iter()
        .find(|id| same_id(Kind::Trigger, id, &request.trigger))
        .context(tr!(mission.source_trigger_does_not_exist))?;
    super::copy_safety::preflight(doc)?;
    let trigger = next_id(doc, Kind::Trigger);
    // Use the allocation-returning primitive beneath duplicate_variant so the
    // preview can identify source AND destination and enforce the copy boundary.
    let copies = graph::copy(
        doc,
        Kind::Trigger,
        &source,
        &trigger,
        request.dependencies == Dependencies::Independent,
    )?;
    let mut allocations = copies
        .iter()
        .map(|(kind, old, new)| Allocation {
            source: Some(definition(*kind, old)),
            target: definition(*kind, new),
        })
        .collect::<Vec<_>>();
    // graph::copy historically interprets parameter-type edges even for opaque
    // opcodes. Do not permit that to rewrite unknown/non-reference payload here.
    audit_copies(doc, &copies)?;
    if authoring::tags(doc, &trigger).is_empty() {
        let tag = authoring::ensure_tag(doc, &trigger)?;
        allocations.push(Allocation {
            source: None,
            target: definition(Kind::Tag, &tag),
        });
    }
    let mut flags = [false; 3];
    flags[request.difficulty] = true;
    authoring::batch_edit(
        doc,
        std::slice::from_ref(&trigger),
        &authoring::BatchEdit {
            difficulties: Some(flags),
            ..Default::default()
        },
    )?;
    let raw = doc
        .ini_value("Triggers", &trigger)
        .context(tr!(mission.copied_trigger_does_not_exist))?;
    let mut columns = raw
        .split(|b| *b == b',')
        .map(<[u8]>::to_vec)
        .collect::<Vec<_>>();
    ensure!(columns.len() >= 7, tr!(mission.trigger_header_incomplete));
    // Same root presentation as authoring::duplicate_variant, without decoding.
    columns[2].extend_from_slice(
        [
            b" (Copy) (Easy)".as_slice(),
            b" (Copy) (Normal)",
            b" (Copy) (Hard)",
        ][request.difficulty],
    );
    doc.set_ini("Triggers", &trigger, Some(columns.join(&b',')))?;

    let mut plan = Plan {
        trigger: trigger.clone(),
        allocations,
        changes: vec![],
        blockers: vec![],
        opaque: vec![],
        unused_mappings: vec![],
    };
    let mut queue = vec![definition(Kind::Trigger, &trigger)];
    // Include every allocated node, even an edge that the schema cannot inspect.
    queue.extend(plan.allocations.iter().map(|a| a.target.clone()));
    let edges = references(doc);
    let mut seen = BTreeSet::new();
    let mut used = BTreeSet::new();
    while let Some(node) = queue.pop() {
        if !seen.insert((node.kind, node.id.clone())) {
            continue;
        }
        let owned = plan.allocations.iter().any(|a| a.target == node);
        scan(doc, &node, owned, &mapping, &mut used, &mut plan)?;
        for edge in edges.iter().filter(|e| {
            e.from.0 == node.kind && same_id(node.kind, &e.from.1, &node.id) && supported(e.to.0)
        }) {
            if let Some(id) = ids(doc, edge.to.0)
                .into_iter()
                .find(|id| same_id(edge.to.0, id, &edge.to.1))
            {
                queue.push(definition(edge.to.0, &id));
            } else if mapping.iter().any(|(s, t)| s != t) {
                let missing = Blocker::UnresolvedDependency(definition(edge.to.0, &edge.to.1));
                if !plan.blockers.contains(&missing) {
                    plan.blockers.push(missing);
                }
            }
        }
    }
    plan.unused_mappings = request
        .mappings
        .iter()
        .filter(|m| !used.contains(&m.source))
        .cloned()
        .collect();
    Ok(plan)
}

fn scan(
    doc: &MapDocument,
    node: &Definition,
    owned: bool,
    mapping: &BTreeMap<u32, u32>,
    used: &mut BTreeSet<u32>,
    plan: &mut Plan,
) -> Result<()> {
    let mut inspect = |section: &str,
                       key: &str,
                       raw: &[u8],
                       instruction: Instruction,
                       opcode: Option<&schema::Opcode>,
                       fields: &[Range<usize>],
                       compatible: bool|
     -> Result<()> {
        let Some(opcode) = opcode.filter(|_| compatible) else {
            plan.opaque.push(OpaqueInstruction {
                definition: node.clone(),
                section: section.into(),
                key: key.into(),
                instruction,
                reason: source!(mission.unknown_instruction_nonstandard_parameter).into(),
            });
            return Ok(());
        };
        for parameter in opcode
            .parameters
            .iter()
            .filter(|p| p.kind == schema::ParameterKind::Reference(Kind::Global))
        {
            let range = fields
                .get(parameter.index)
                .context(tr!(mission.missing_global_reference_field))?
                .clone();
            let source: u32 = number(raw, &range).with_context(|| {
                tr!(
                    mission.section_key_invalid_global_variable_id,
                    section = section,
                    key = key
                )
            })?;
            ensure!(
                (source as usize) < crate::campaign::GLOBAL_COUNT,
                tr!(
                    mission.section_key_global_variable_id_outside,
                    section = section,
                    key = key
                )
            );
            let Some(&target) = mapping.get(&source) else {
                continue;
            };
            used.insert(source);
            if source == target {
                continue;
            }
            let change = Change {
                location: Location {
                    definition: node.clone(),
                    section: section.into(),
                    key: key.into(),
                    instruction: instruction.clone(),
                    parameter: parameter.index,
                    bytes: range.clone(),
                },
                source,
                target,
                before: raw[range].to_vec(),
                after: target.to_string().into_bytes(),
            };
            if owned {
                plan.changes.push(change);
            } else {
                plan.blockers.push(Blocker::SharedReference(change));
            }
        }
        Ok(())
    };
    match node.kind {
        Kind::Trigger => {
            for (section, event) in [("Events", true), ("Actions", false)] {
                let raw = doc
                    .ini_value(section, &node.id)
                    .context(tr!(mission.missing_trigger_instructions))?;
                for (row, parsed) in rows(&raw, event)?.into_iter().enumerate() {
                    let opcode = schema::opcode(event, parsed.opcode);
                    let compatible =
                        opcode.is_some_and(|op| op.parameter_type == parsed.parameter_type);
                    let instruction = if event {
                        Instruction::Event { row }
                    } else {
                        Instruction::Action { row }
                    };
                    inspect(
                        section,
                        &node.id,
                        &raw,
                        instruction,
                        opcode,
                        &parsed.fields,
                        compatible,
                    )?;
                }
            }
        }
        Kind::Script => {
            for (_, key, raw) in doc
                .ini_entries(&node.id)
                .into_iter()
                .filter(|(_, key, _)| key.parse::<usize>().is_ok())
            {
                let fields = tokens(&raw);
                let opcode = number(&raw, &fields[0])
                    .ok()
                    .and_then(schema::scripts::opcode);
                inspect(
                    &node.id,
                    &key,
                    &raw,
                    Instruction::Script { key: key.clone() },
                    opcode,
                    &fields,
                    fields.len() == 2,
                )?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn write_changes(doc: &mut MapDocument, plan: &Plan) -> Result<()> {
    let mut groups: BTreeMap<(&str, &str), Vec<&Change>> = BTreeMap::new();
    for change in &plan.changes {
        ensure!(
            plan.allocations
                .iter()
                .any(|a| a.target == change.location.definition),
            tr!(mission.shared_original_dependencies_cannot_modified)
        );
        groups
            .entry((&change.location.section, &change.location.key))
            .or_default()
            .push(change);
    }
    for ((section, key), mut changes) in groups {
        let mut raw = doc
            .ini_value(section, key)
            .context(tr!(mission.migration_target_does_not_exist))?;
        changes.sort_by_key(|c| c.location.bytes.start);
        for change in changes.into_iter().rev() {
            let range = change.location.bytes.clone();
            ensure!(
                raw.get(range.clone()) == Some(change.before.as_slice()),
                tr!(mission.migration_operand_changed)
            );
            raw.splice(range, change.after.iter().copied());
        }
        doc.set_ini(section, key, Some(raw))?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "mission_difficulty/tests.rs"]
mod tests;
