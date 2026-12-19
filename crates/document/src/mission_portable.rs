//! Versioned, byte-preserving trigger graphs. No scene bindings or arbitrary INI targets.
//!
//! Every external reference requires explicit consent, even if an identical ID exists
//! in the destination. Import leaves one pending transaction for the caller to commit.
use super::{Kind, MapDocument, identifier, ids, schema};
use anyhow::{Context, Result, bail, ensure};
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const VERSION: u32 = 1;
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_NODES: usize = 1024;
const MAX_FIELDS: usize = 256;
const MAX_VALUE: usize = 64 * 1024;

/// Wire representation independent of the editor's non-serde Kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PortableKind {
    Basic,
    House,
    Trigger,
    Tag,
    CellTag,
    TaskForce,
    Script,
    Team,
    Variable,
    AiTrigger,
    Global,
}
impl From<Kind> for PortableKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Basic => Self::Basic,
            Kind::House => Self::House,
            Kind::Trigger => Self::Trigger,
            Kind::Tag => Self::Tag,
            Kind::CellTag => Self::CellTag,
            Kind::TaskForce => Self::TaskForce,
            Kind::Script => Self::Script,
            Kind::Team => Self::Team,
            Kind::Variable => Self::Variable,
            Kind::AiTrigger => Self::AiTrigger,
            Kind::Global => Self::Global,
        }
    }
}
impl From<PortableKind> for Kind {
    fn from(kind: PortableKind) -> Self {
        match kind {
            PortableKind::Basic => Self::Basic,
            PortableKind::House => Self::House,
            PortableKind::Trigger => Self::Trigger,
            PortableKind::Tag => Self::Tag,
            PortableKind::CellTag => Self::CellTag,
            PortableKind::TaskForce => Self::TaskForce,
            PortableKind::Script => Self::Script,
            PortableKind::Team => Self::Team,
            PortableKind::Variable => Self::Variable,
            PortableKind::AiTrigger => Self::AiTrigger,
            PortableKind::Global => Self::Global,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExternalKind {
    Mission(PortableKind),
    Waypoint { letters: bool },
    Country,
    Type { registry: String },
    Resource { name: String },
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalRef {
    pub kind: ExternalKind,
    pub id: String,
}
#[derive(Clone, Debug, Default)]
pub struct Options {
    pub remaps: BTreeMap<ExternalRef, String>,
    /// Trusted installation catalog supplied by the caller, never by the package.
    /// Catalog membership permits a selection but never implicitly selects it.
    pub external_definitions: super::ExternalDefinitions,
}
pub type ImportOptions = Options;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Allocation {
    pub kind: PortableKind,
    pub source: String,
    pub target: String,
}
#[derive(Clone, Debug)]
pub struct RequirementIssue {
    pub requirement: ExternalRef,
    pub message: String,
}
#[derive(Clone, Debug)]
pub struct Preview {
    pub root: String,
    pub allocations: Vec<Allocation>,
    pub requirements: Vec<ExternalRef>,
    pub unresolved: Vec<ExternalRef>,
    pub issues: Vec<RequirementIssue>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    value: Vec<u8>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    kind: PortableKind,
    id: String,
    fields: Vec<Field>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    version: u32,
    ares: bool,
    root: String,
    nodes: Vec<Node>,
}
#[derive(Clone, Debug)]
struct Edge {
    field: usize,
    column: usize,
    target: ExternalRef,
}
fn local(kind: PortableKind) -> bool {
    matches!(
        kind,
        PortableKind::Trigger
            | PortableKind::Tag
            | PortableKind::Team
            | PortableKind::Script
            | PortableKind::TaskForce
            | PortableKind::Variable
    )
}
fn normalized(kind: PortableKind, id: &str) -> String {
    if kind == PortableKind::Variable {
        id.parse::<u32>()
            .map(|n| n.to_string())
            .unwrap_or_else(|_| id.to_owned())
    } else if matches!(
        kind,
        PortableKind::House | PortableKind::Basic | PortableKind::CellTag
    ) {
        id.to_owned()
    } else {
        id.to_ascii_uppercase()
    }
}
fn token(bytes: &[u8]) -> Result<&str> {
    Ok(std::str::from_utf8(bytes)
        .context(tr!(mission.reference_not_utf_8))?
        .trim())
}
fn absent(value: &str) -> bool {
    value.is_empty()
        || value == "-1"
        || value.eq_ignore_ascii_case("<none>")
        || value.eq_ignore_ascii_case("none")
}
fn columns(value: &[u8]) -> Vec<&[u8]> {
    value.split(|b| *b == b',').collect()
}
fn add(
    edges: &mut Vec<Edge>,
    field: usize,
    column: usize,
    value: &[u8],
    kind: ExternalKind,
) -> Result<()> {
    let id = token(value)?;
    if absent(id) {
        return Ok(());
    }
    if let ExternalKind::Mission(k) = kind {
        if k == PortableKind::Variable {
            ensure!(
                id.parse::<u32>().is_ok_and(|n| n < 100),
                tr!(mission.invalid_local_variable)
            );
        } else if local(k) {
            identifier(id)?;
            ensure!(
                id.len() >= 3,
                tr!(mission.ordinal_short_local_references_cannot)
            );
        }
    }
    edges.push(Edge {
        field,
        column,
        target: ExternalRef {
            kind,
            id: id.into(),
        },
    });
    Ok(())
}
fn parameter(
    edges: &mut Vec<Edge>,
    field: usize,
    column: usize,
    value: &[u8],
    p: schema::ParameterKind,
) -> Result<()> {
    use schema::ParameterKind as P;
    let kind = match p {
        P::Reference(k) => Some(ExternalKind::Mission(k.into())),
        P::Waypoint { letters } => Some(ExternalKind::Waypoint { letters }),
        P::Country => Some(ExternalKind::Country),
        P::Type(registry) => Some(ExternalKind::Type {
            registry: registry.into(),
        }),
        P::Csf => Some(ExternalKind::Resource { name: "csf".into() }),
        P::Sound => Some(ExternalKind::Resource {
            name: "sound".into(),
        }),
        P::Eva => Some(ExternalKind::Resource { name: "eva".into() }),
        P::Theme => Some(ExternalKind::Resource {
            name: "theme".into(),
        }),
        P::Cell128 => bail!(tr!(mission.absolute_cell_operands_not_portable_use)),
        P::Integer {
            min,
            max,
            unit,
            portable,
        } => {
            ensure!(
                portable,
                tr!(
                    mission.opaque_engine_array_operand_cannot_safely,
                    unit = ra2_map_i18n::text(unit)
                )
            );
            let n: i32 = token(value)?
                .parse()
                .context(tr!(mission.invalid_integer_operand))?;
            ensure!(
                (min..=max).contains(&n),
                tr!(mission.integer_operand_out_range)
            );
            None
        }
    };
    if let Some(kind) = kind {
        add(edges, field, column, value, kind)?;
    }
    Ok(())
}
fn mission(k: PortableKind) -> ExternalKind {
    ExternalKind::Mission(k)
}

/// Recompute reference locations from trusted schemas, never from serialized offsets.
fn edges(node: &Node) -> Result<Vec<Edge>> {
    let mut out = Vec::new();
    let kind = node.kind;
    for (i, field) in node.fields.iter().enumerate() {
        let c = columns(&field.value);
        match kind {
            PortableKind::Trigger => match field.name.as_str() {
                "Triggers" => {
                    ensure!(
                        c.len() == 8 && c.iter().all(|v| !v.trim_ascii().is_empty()),
                        tr!(mission.unsupported_trigger_header)
                    );
                    add(&mut out, i, 0, c[0], mission(PortableKind::House))?;
                    add(&mut out, i, 1, c[1], mission(PortableKind::Trigger))?;
                    for value in &c[3..] {
                        token(value)?
                            .parse::<i32>()
                            .context(tr!(mission.invalid_trigger_flag))?;
                    }
                }
                "Events" | "Actions" => {
                    let event = field.name == "Events";
                    // Lossy text is used only for structural parsing. Rewrites always
                    // operate on original byte slices, including ignored legacy bytes.
                    let rows = super::decode_list(&String::from_utf8_lossy(&field.value), event)?;
                    let mut start = 1;
                    for row in rows {
                        let opcode: i32 = row[0].parse()?;
                        let s = schema::opcode(event, opcode)
                            .context(tr!(mission.unknown_opaque_trigger_opcode))?;
                        ensure!(
                            !(matches!(opcode, 40 | 148) && !event),
                            tr!(mission.absolute_rectangle_opaque_eva_ordinal_cannot)
                        );
                        ensure!(
                            row[1].parse::<i32>()? == s.parameter_type,
                            tr!(mission.unsupported_parameter_type)
                        );
                        for p in s.parameters {
                            ensure!(p.index < row.len(), tr!(mission.missing_operand));
                            if !event && matches!(opcode, 84 | 149) && p.index == 2 {
                                add(
                                    &mut out,
                                    i,
                                    start + p.index,
                                    c[start + p.index],
                                    ExternalKind::Resource {
                                        name: "object_group".into(),
                                    },
                                )?;
                            } else {
                                parameter(
                                    &mut out,
                                    i,
                                    start + p.index,
                                    c[start + p.index],
                                    p.kind,
                                )?;
                            }
                        }
                        start += row.len();
                    }
                }
                _ => bail!(tr!(mission.invalid_trigger_field)),
            },
            PortableKind::Tag => {
                ensure!(
                    field.name == "Tags"
                        && c.len() == 3
                        && c.iter().all(|v| !v.trim_ascii().is_empty()),
                    tr!(mission.invalid_tag)
                );
                token(c[0])?
                    .parse::<u32>()
                    .context(tr!(mission.invalid_tag_repeat_mode))?;
                add(&mut out, i, 2, c[2], mission(PortableKind::Trigger))?;
                ensure!(!absent(token(c[2])?), tr!(mission.tag_missing_trigger));
            }
            PortableKind::Variable => {
                ensure!(
                    field.name == "VariableNames" && c.len() == 2,
                    tr!(mission.invalid_variable)
                );
                token(c[1])?
                    .parse::<i32>()
                    .context(tr!(mission.invalid_variable_value))?;
            }
            PortableKind::Team => {
                let target = match field.name.as_str() {
                    "House" => Some(mission(PortableKind::House)),
                    "Script" => Some(mission(PortableKind::Script)),
                    "TaskForce" => Some(mission(PortableKind::TaskForce)),
                    "Tag" => Some(mission(PortableKind::Tag)),
                    "Waypoint" | "TransportWaypoint" => {
                        Some(ExternalKind::Waypoint { letters: true })
                    }
                    "Group" => Some(ExternalKind::Resource {
                        name: "team_group".into(),
                    }),
                    "Name" => None,
                    "Max"
                    | "Priority"
                    | "VeteranLevel"
                    | "TechLevel"
                    | "MindControlDecision"
                    | "Autocreate"
                    | "Full"
                    | "Recruiter"
                    | "Prebuild"
                    | "Reinforce"
                    | "Suicide"
                    | "Aggressive"
                    | "Annoyance"
                    | "GuardSlower"
                    | "LooseRecruit"
                    | "OnTransOnly"
                    | "OnlyTargetHouseEnemy"
                    | "AvoidThreats"
                    | "AreTeamMembersRecruitable"
                    | "IsBaseDefense"
                    | "UseTransportOrigin"
                    | "Whiner"
                    | "Droppod"
                    | "IonImmune"
                    | "TransportsReturnOnUnload"
                    | "Loadable" => None,
                    _ => bail!(tr!(
                        mission.opaque_team_type_field_field,
                        field = field.name
                    )),
                };
                if let Some(target) = target {
                    ensure!(c.len() == 1, tr!(mission.invalid_team_reference));
                    add(&mut out, i, 0, c[0], target)?;
                }
            }
            PortableKind::Script | PortableKind::TaskForce => {
                if matches!(field.name.as_str(), "Name" | "Group") {
                    if field.name == "Group" {
                        add(
                            &mut out,
                            i,
                            0,
                            &field.value,
                            ExternalKind::Resource {
                                name: "team_group".into(),
                            },
                        )?;
                    }
                    continue;
                }
                let index: usize = field
                    .name
                    .parse()
                    .context(tr!(mission.opaque_script_taskforce_field))?;
                let limit = if kind == PortableKind::Script { 50 } else { 6 };
                ensure!(
                    index < limit && field.name == index.to_string() && c.len() == 2,
                    tr!(mission.invalid_script_taskforce_row)
                );
                if kind == PortableKind::TaskForce {
                    ensure!(
                        token(c[0])?.parse::<i32>().is_ok_and(|n| n > 0),
                        tr!(mission.invalid_unit_count)
                    );
                    add(
                        &mut out,
                        i,
                        1,
                        c[1],
                        ExternalKind::Type {
                            registry: "TechnoTypes".into(),
                        },
                    )?;
                } else {
                    let opcode: i32 = token(c[0])?.parse()?;
                    let s = schema::scripts::opcode(opcode)
                        .context(tr!(mission.opaque_script_opcode))?;
                    for p in s.parameters {
                        // The shared Script schema exposes 39/40 as integers, but these
                        // operands are local-variable slots, not scalar quantities.
                        let kind = if matches!(opcode, 39 | 40) {
                            schema::ParameterKind::Reference(Kind::Variable)
                        } else {
                            p.kind
                        };
                        parameter(&mut out, i, p.index, c[p.index], kind)?;
                    }
                }
            }
            _ => bail!(tr!(mission.nonportable_node_kind)),
        }
    }
    Ok(out)
}
impl Package {
    /// Lossy decoding is for the UI title only; serialization retains the original bytes.
    pub fn name(&self) -> String {
        self.nodes
            .iter()
            .find(|n| {
                n.kind == PortableKind::Trigger
                    && normalized(n.kind, &n.id) == normalized(n.kind, &self.root)
            })
            .and_then(|n| n.fields.iter().find(|f| f.name == "Triggers"))
            .and_then(|f| columns(&f.value).get(2).copied())
            .map(|v| String::from_utf8_lossy(v).into_owned())
            .unwrap_or_default()
    }
    pub fn root(&self) -> &str {
        &self.root
    }
    pub fn version(&self) -> u32 {
        self.version
    }
    pub fn export(doc: &MapDocument, trigger: &str) -> Result<Self> {
        let root = find_source(doc, PortableKind::Trigger, trigger)?
            .context(tr!(mission.root_trigger_missing))?;
        let mut package = Self {
            version: VERSION,
            ares: doc.base.reads_ares,
            root: root.clone(),
            nodes: Vec::new(),
        };
        let mut queue = vec![(PortableKind::Trigger, root)];
        let mut seen = BTreeSet::new();
        while let Some((kind, id)) = queue.pop() {
            if !seen.insert((kind, normalized(kind, &id))) {
                continue;
            }
            ensure!(seen.len() <= MAX_NODES, tr!(mission.too_many_package_nodes));
            let node = read_node(doc, kind, &id)?;
            for edge in edges(&node)? {
                if let ExternalKind::Mission(k) = edge.target.kind
                    && local(k)
                {
                    if let Some(id) = find_source(doc, k, &edge.target.id)? {
                        queue.push((k, id));
                    } else {
                        ensure!(
                            k != PortableKind::Variable,
                            tr!(mission.referenced_local_variable_missing)
                        );
                    }
                }
            }
            // Tags are the only inbound edges included. Never include CellTags or objects.
            if kind == PortableKind::Trigger {
                for tag in ids(doc, Kind::Tag) {
                    let candidate = read_node(doc, PortableKind::Tag, &tag)?;
                    if edges(&candidate)?.iter().any(|e| {
                        e.target.kind == mission(PortableKind::Trigger)
                            && normalized(kind, &e.target.id) == normalized(kind, &id)
                    }) {
                        queue.push((PortableKind::Tag, tag));
                    }
                }
            }
            package.nodes.push(node);
        }
        package.validate()?;
        Ok(package)
    }
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let bytes = serde_json::to_vec(self)?;
        ensure!(
            bytes.len() <= MAX_BYTES,
            tr!(mission.package_exceeds_size_limit)
        );
        Ok(bytes)
    }
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_BYTES,
            tr!(mission.package_exceeds_size_limit)
        );
        let package: Self =
            serde_json::from_slice(bytes).context(tr!(mission.invalid_portable_json))?;
        package.validate()?;
        Ok(package)
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            tr!(mission.unsupported_package_version)
        );
        ensure!(
            !self.nodes.is_empty() && self.nodes.len() <= MAX_NODES,
            tr!(mission.invalid_node_count)
        );
        let mut seen = BTreeSet::new();
        let mut size = 0usize;
        for node in &self.nodes {
            ensure!(local(node.kind), tr!(mission.nonportable_node_kind));
            identifier(&node.id)?;
            if node.kind == PortableKind::Variable {
                ensure!(
                    node.id.parse::<u32>().is_ok_and(|n| n < 100),
                    tr!(mission.invalid_variable_slot)
                );
            } else {
                ensure!(node.id.len() >= 3, tr!(mission.invalid_node_id));
            }
            ensure!(
                seen.insert((node.kind, normalized(node.kind, &node.id))),
                tr!(mission.duplicate_node_id)
            );
            ensure!(
                !node.fields.is_empty() && node.fields.len() <= MAX_FIELDS,
                tr!(mission.invalid_field_count)
            );
            let mut names = BTreeSet::new();
            for field in &node.fields {
                ensure!(
                    names.insert(field.name.to_ascii_lowercase()),
                    tr!(mission.duplicate_field)
                );
                crate::ini_edit::validate_target("PORTABLE", &field.name)?;
                ensure!(
                    field.value.len() <= MAX_VALUE
                        && !field.value.iter().any(|b| matches!(b, 0 | b'\n' | b'\r')),
                    tr!(mission.unsafe_oversized_field_bytes)
                );
                size += field.value.len() + field.name.len();
                ensure!(size <= MAX_BYTES, tr!(mission.package_exceeds_size_limit));
            }
            let required: &[&str] = match node.kind {
                PortableKind::Trigger => &["Triggers", "Events", "Actions"],
                PortableKind::Tag => &["Tags"],
                PortableKind::Variable => &["VariableNames"],
                PortableKind::Team => &["Name", "House", "Script", "TaskForce"],
                PortableKind::Script | PortableKind::TaskForce => &["Name"],
                _ => unreachable!(),
            };
            ensure!(
                required
                    .iter()
                    .all(|k| node.fields.iter().any(|f| f.name == *k)),
                tr!(mission.required_field_missing)
            );
            edges(node)?;
            if matches!(node.kind, PortableKind::Script | PortableKind::TaskForce) {
                let rows: BTreeSet<usize> = node
                    .fields
                    .iter()
                    .filter_map(|f| f.name.parse().ok())
                    .collect();
                ensure!(
                    rows.iter().copied().eq(0..rows.len()),
                    tr!(mission.noncontiguous_script_taskforce_rows)
                );
            }
        }
        ensure!(
            seen.contains(&(
                PortableKind::Trigger,
                normalized(PortableKind::Trigger, &self.root)
            )),
            tr!(mission.root_missing)
        );
        // A malicious payload cannot smuggle disconnected records into a legitimate package.
        let mut reached = BTreeSet::new();
        let mut queue = vec![(
            PortableKind::Trigger,
            normalized(PortableKind::Trigger, &self.root),
        )];
        while let Some(key) = queue.pop() {
            if !reached.insert(key.clone()) {
                continue;
            }
            let node = self
                .nodes
                .iter()
                .find(|n| (n.kind, normalized(n.kind, &n.id)) == key)
                .unwrap();
            for edge in edges(node)? {
                if let ExternalKind::Mission(k) = edge.target.kind {
                    let target = (k, normalized(k, &edge.target.id));
                    if seen.contains(&target) {
                        queue.push(target);
                    } else {
                        ensure!(
                            k != PortableKind::Variable,
                            tr!(mission.local_variable_definition_missing)
                        );
                    }
                }
            }
            if key.0 == PortableKind::Trigger {
                for tag in self.nodes.iter().filter(|n| n.kind == PortableKind::Tag) {
                    if edges(tag)?.iter().any(|e| {
                        e.target.kind == mission(PortableKind::Trigger)
                            && normalized(key.0, &e.target.id) == key.1
                    }) {
                        queue.push((tag.kind, normalized(tag.kind, &tag.id)));
                    }
                }
            }
        }
        ensure!(
            reached.len() == seen.len(),
            tr!(mission.disconnected_package_records)
        );
        Ok(())
    }
    pub fn preview(&self, doc: &MapDocument, options: &Options) -> Result<Preview> {
        self.validate()?;
        ensure!(
            self.ares == doc.base.reads_ares,
            tr!(mission.source_destination_ini_dialect_differs)
        );
        let mut reserved = occupied(doc);
        for kind in [Kind::Team, Kind::Script, Kind::TaskForce, Kind::AiTrigger] {
            reserved.extend(
                options
                    .external_definitions
                    .candidates(doc, kind)
                    .into_iter()
                    .map(|(id, _)| id.to_ascii_uppercase()),
            );
        }
        let mut variables = variable_slots(doc)?;
        let mut allocations = Vec::new();
        for node in &self.nodes {
            let target = if node.kind == PortableKind::Variable {
                let slot = (0..100)
                    .find(|n| !variables.contains(n))
                    .context(tr!(mission.no_free_local_variable_slots))?;
                variables.insert(slot);
                slot.to_string()
            } else {
                let target = (1u32..=1_000_000)
                    .map(|n| format!("PKG{n:07}"))
                    .find(|id| !reserved.contains(&id.to_ascii_uppercase()))
                    .context(tr!(mission.no_free_package_ids))?;
                reserved.insert(target.to_ascii_uppercase());
                target
            };
            allocations.push(Allocation {
                kind: node.kind,
                source: node.id.clone(),
                target,
            });
        }
        let mut requirements = BTreeSet::new();
        for node in &self.nodes {
            for edge in edges(node)? {
                let internal = match edge.target.kind {
                    ExternalKind::Mission(k) => allocations.iter().any(|a| {
                        a.kind == k && normalized(k, &a.source) == normalized(k, &edge.target.id)
                    }),
                    _ => false,
                };
                if !internal {
                    requirements.insert(edge.target);
                }
            }
        }
        let requirements: Vec<_> = requirements.into_iter().collect();
        let unresolved: Vec<_> = requirements
            .iter()
            .filter(|r| {
                options
                    .remaps
                    .get(*r)
                    .is_none_or(|v| !valid_remap(doc, options, r, v))
            })
            .cloned()
            .collect();
        let root = allocations
            .iter()
            .find(|a| {
                a.kind == PortableKind::Trigger
                    && normalized(a.kind, &a.source) == normalized(a.kind, &self.root)
            })
            .unwrap()
            .target
            .clone();
        let issues = unresolved
            .iter()
            .map(|requirement| RequirementIssue {
                requirement: requirement.clone(),
                message: if options.remaps.contains_key(requirement) {
                    tr!(mission.selected_target_invalid_missing_destination).into()
                } else {
                    tr!(mission.explicit_target_selection_required_same_name).into()
                },
            })
            .collect();
        Ok(Preview {
            root,
            allocations,
            requirements,
            unresolved,
            issues,
        })
    }
    pub fn import(&self, doc: &mut MapDocument, options: &Options) -> Result<String> {
        let preview = self.preview(doc, options)?;
        ensure!(
            preview.unresolved.is_empty(),
            tr!(
                mission.unresolved_external_requirements,
                requirements = format!("{:?}", preview.unresolved)
            )
        );
        doc.atomic(|doc| {
            for (node, allocation) in self.nodes.iter().zip(&preview.allocations) {
                let mut fields = node.fields.clone();
                for edge in edges(node)? {
                    let internal = match edge.target.kind {
                        ExternalKind::Mission(k) => preview.allocations.iter().find(|a| {
                            a.kind == k
                                && normalized(k, &a.source) == normalized(k, &edge.target.id)
                        }),
                        _ => None,
                    };
                    let replacement = internal
                        .map(|a| &a.target)
                        .or_else(|| options.remaps.get(&edge.target))
                        .context(tr!(mission.missing_remap))?;
                    let field = &mut fields[edge.field];
                    let mut c: Vec<Vec<u8>> = columns(&field.value)
                        .into_iter()
                        .map(<[u8]>::to_vec)
                        .collect();
                    c[edge.column] = replacement.as_bytes().to_vec();
                    field.value = c.join(&b',');
                }
                let kind: Kind = node.kind.into();
                if kind.section_definition() {
                    super::register(doc, kind, &allocation.target)?;
                }
                for field in fields {
                    let (section, key) = if kind.section_definition() {
                        (allocation.target.as_str(), field.name.as_str())
                    } else {
                        (field.name.as_str(), allocation.target.as_str())
                    };
                    doc.set_ini(section, key, Some(field.value))?;
                }
            }
            Ok(preview.root)
        })
    }
}
fn find_source(doc: &MapDocument, kind: PortableKind, id: &str) -> Result<Option<String>> {
    let k: Kind = kind.into();
    let mut found = Vec::new();
    for (_, key, value) in doc.physical_ini_entries(k.registry()) {
        let candidate = if k.section_definition() {
            token(&value)?.to_owned()
        } else {
            key
        };
        if normalized(kind, &candidate) == normalized(kind, id) {
            found.push(candidate);
        }
    }
    ensure!(found.len() <= 1, tr!(mission.ambiguous_source_id));
    Ok(found.into_iter().next())
}
fn read_node(doc: &MapDocument, kind: PortableKind, id: &str) -> Result<Node> {
    let k: Kind = kind.into();
    let mut fields = Vec::new();
    let sections = if k.section_definition() {
        vec![id]
    } else if k == Kind::Trigger {
        vec!["Triggers", "Events", "Actions"]
    } else {
        vec![k.registry()]
    };
    for section in sections {
        let bodies = doc
            .base
            .raw
            .lines
            .iter()
            .filter(|line| {
                line.section.eq_ignore_ascii_case(section)
                    && doc.base.raw.bytes[line.bytes.clone()]
                        .trim_ascii_start()
                        .starts_with(b"[")
            })
            .count();
        ensure!(bodies <= 1, tr!(mission.duplicate_source_section));
        let entries = doc.physical_ini_entries(section);
        let mut seen = BTreeSet::new();
        for (_, key, value) in entries {
            if !k.section_definition() && normalized(kind, &key) != normalized(kind, id) {
                continue;
            }
            ensure!(
                seen.insert(key.to_ascii_uppercase()),
                tr!(mission.duplicate_source_field)
            );
            fields.push(Field {
                name: if k.section_definition() {
                    key
                } else {
                    section.into()
                },
                value,
            });
        }
    }
    Ok(Node {
        kind,
        id: id.into(),
        fields,
    })
}
fn occupied(doc: &MapDocument) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for section in doc.ini_section_names() {
        out.insert(section.to_ascii_uppercase());
        for (_, key, value) in doc.ini_entries(&section) {
            // Include orphan Events/Actions keys and registry values, not just ids().
            out.insert(key.to_ascii_uppercase());
            // Reserve even dangling references, so a new ID cannot accidentally
            // make pre-existing destination logic point at an imported object.
            for part in columns(&value) {
                if let Ok(value) = token(part) {
                    out.insert(value.to_ascii_uppercase());
                }
            }
        }
    }
    out
}
fn variable_slots(doc: &MapDocument) -> Result<BTreeSet<u32>> {
    let mut out = BTreeSet::new();
    for (_, key, _) in doc.ini_entries("VariableNames") {
        let n: u32 = key
            .parse()
            .context(tr!(mission.ambiguous_destination_variable_slot))?;
        ensure!(
            n < 100 && out.insert(n),
            tr!(mission.ambiguous_destination_variables)
        );
    }
    // Reserve referenced-but-undefined slots too: importing must not give existing
    // destination logic a new meaning merely by filling a formerly empty slot.
    for id in ids(doc, Kind::Trigger) {
        for (section, event) in [("Events", true), ("Actions", false)] {
            let rows = super::decode_list(&doc.ini_text(section, &id), event)
                .context(tr!(mission.cannot_establish_destination_variable_usage))?;
            for row in rows {
                let opcode = schema::opcode(event, row[0].parse()?)
                    .context(tr!(mission.opaque_destination_opcode))?;
                ensure!(
                    row[1].parse::<i32>()? == opcode.parameter_type,
                    tr!(mission.opaque_destination_parameter_type)
                );
                for p in opcode.parameters {
                    if let schema::ParameterKind::Reference(k) = p.kind
                        && matches!(k, Kind::Team | Kind::Tag | Kind::Trigger)
                    {
                        let value = row
                            .get(p.index)
                            .context(tr!(mission.missing_destination_reference))?;
                        ensure!(
                            absent(value) || value.len() >= 3,
                            tr!(mission.destination_ordinal_mission_references)
                        );
                    }
                    if p.kind == schema::ParameterKind::Reference(Kind::Variable) {
                        let value = row
                            .get(p.index)
                            .context(tr!(mission.missing_destination_variable))?;
                        if !absent(value) {
                            let n: u32 = value.parse()?;
                            ensure!(n < 100, tr!(mission.invalid_destination_variable_slot));
                            out.insert(n);
                        }
                    }
                }
            }
        }
    }
    for id in ids(doc, Kind::Script) {
        for (_, key, value) in doc.ini_entries(&id) {
            if key.parse::<usize>().is_err() {
                continue;
            }
            let c = columns(&value);
            ensure!(c.len() == 2, tr!(mission.opaque_destination_script_row));
            let opcode: i32 = token(c[0])?.parse()?;
            ensure!(
                schema::scripts::opcode(opcode).is_some(),
                tr!(mission.opaque_destination_script_opcode)
            );
            ensure!(
                !matches!(opcode, 17 | 18),
                tr!(mission.destination_script_uses_registry_ordinal)
            );
            if matches!(opcode, 39 | 40) {
                let n: u32 = token(c[1])?.parse()?;
                ensure!(n < 100, tr!(mission.invalid_destination_script_variable));
                out.insert(n);
            }
        }
    }
    Ok(out)
}
fn valid_remap(doc: &MapDocument, options: &Options, reference: &ExternalRef, value: &str) -> bool {
    if value.is_empty()
        || value.len() > 64
        || value.trim() != value
        || !value.is_ascii()
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b',' | b';' | b'[' | b']' | b'='))
    {
        return false;
    }
    match &reference.kind {
        ExternalKind::Mission(k) => {
            let kind: Kind = (*k).into();
            // Global slots are engine-owned, not copied; selecting one is explicit consent.
            if kind == Kind::Global {
                return value
                    .parse::<usize>()
                    .is_ok_and(|n| n < crate::campaign::GLOBAL_COUNT);
            }
            if kind == Kind::House && matches!(value, "Neutral" | "Special") {
                return true;
            }
            if local(*k) && (value.len() < 3 || identifier(value).is_err()) {
                return false;
            }
            match find_source(doc, *k, value) {
                Ok(Some(_)) => true,
                Ok(None) => {
                    options.external_definitions.error.is_none()
                        && options.external_definitions.contains(kind, value)
                }
                Err(_) => false,
            }
        }
        ExternalKind::Waypoint { letters } => {
            schema::waypoint_index(value, *letters).is_some_and(|n| {
                doc.record_iter()
                    .any(|(_, r)| r.section == "Waypoints" && r.key.parse::<u32>().ok() == Some(n))
            })
        }
        ExternalKind::Country => value.parse::<i32>().is_ok_and(|n| n >= -1),
        // Installation-owned resources are not available in MapDocument. The explicit
        // choice acknowledges this requirement; the UI can supply installation catalogs.
        ExternalKind::Type { .. } => !absent(value) && value.len() <= 24,
        ExternalKind::Resource { name } => match name.as_str() {
            "team_group" | "object_group" => value.parse::<i32>().is_ok(),
            "csf" => !absent(value) && value.len() <= 31,
            _ => !absent(value),
        },
    }
}
#[cfg(test)]
#[path = "mission_portable/tests.rs"]
mod tests;
