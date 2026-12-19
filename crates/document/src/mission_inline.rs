//! Create a related definition and replace exactly one reference in one transaction.
use super::{Kind, authoring, existing_id, ids, next_id, put, schema, validate_csv_text};
use crate::document::MapDocument;
use anyhow::{Context, Result, bail, ensure};
use ra2_map_i18n::tr;
use std::ops::Range;

/// `index` is the CSV column within a row (including opcode and parameter type).
/// Direct Team fields use `row: None, index: 0`; Tag.Trigger uses `index: 2`.
#[derive(Clone, Debug)]
pub struct Slot {
    pub source_kind: Kind,
    pub source_id: String,
    pub field: String,
    pub row: Option<usize>,
    pub index: usize,
}

#[derive(Clone, Debug)]
pub struct NewDefinition {
    pub kind: Kind,
    pub name: String,
    pub owner: String,
    pub script: Option<String>,
    pub task_force: Option<String>,
    /// Explicit target for a new Tag. Only a Trigger source supplies a fallback.
    pub trigger: Option<String>,
    pub member_type: String,
    pub member_count: u32,
    pub waypoint: u32,
}

struct Binding {
    section: String,
    key: String,
    raw: Vec<u8>,
    token: Range<usize>,
}
impl Binding {
    fn apply(self, doc: &mut MapDocument, id: &str) -> Result<()> {
        let mut raw = self.raw;
        raw.splice(self.token, id.bytes());
        doc.set_ini(&self.section, &self.key, Some(raw))
    }
}

// Offsets into the original byte buffer, never a lossy UTF-8 round trip.
fn tokens(raw: &[u8]) -> Vec<Range<usize>> {
    let mut start = 0;
    let mut result = Vec::new();
    for end in raw
        .iter()
        .enumerate()
        .filter_map(|(i, b)| (*b == b',').then_some(i))
        .chain(std::iter::once(raw.len()))
    {
        let value = &raw[start..end];
        let leading = value.len() - value.trim_ascii_start().len();
        let length = value.trim_ascii().len();
        result.push(start + leading..start + leading + length);
        start = end + 1;
    }
    result
}

fn number<T: std::str::FromStr>(raw: &[u8], range: &Range<usize>) -> Result<T> {
    std::str::from_utf8(&raw[range.clone()])
        .ok()
        .and_then(|s| s.parse().ok())
        .context(tr!(mission.invalid_event_action_count_id_parameter))
}

fn binding(doc: &MapDocument, slot: &Slot, kind: Kind) -> Result<Binding> {
    let source = existing_id(doc, slot.source_kind, &slot.source_id)?;
    let (section, key, column) = match slot.source_kind {
        Kind::Trigger if matches!(slot.field.as_str(), "Events" | "Actions") => {
            let row = slot
                .row
                .context(tr!(mission.event_action_slot_no_row_number))?;
            let raw = doc
                .ini_value(&slot.field, &source)
                .context(tr!(mission.event_action_list_does_not_exist))?;
            let columns = tokens(&raw);
            let count: usize = number(&raw, &columns[0])?;
            ensure!(
                count <= 40 && row < count,
                tr!(mission.event_action_row_no_longer_valid)
            );
            let event = slot.field == "Events";
            let mut cursor = 1;
            let mut selected = None;
            for current in 0..count {
                ensure!(
                    cursor + 1 < columns.len(),
                    tr!(mission.truncated_event_action_record)
                );
                let opcode: i32 = number(&raw, &columns[cursor])?;
                let parameter_type: i32 = number(&raw, &columns[cursor + 1])?;
                let length = if event {
                    if parameter_type == 2 { 4 } else { 3 }
                } else {
                    8
                };
                ensure!(
                    cursor + length <= columns.len(),
                    tr!(mission.truncated_event_action_record)
                );
                if current == row {
                    let schema = schema::opcode(event, opcode)
                        .context(tr!(mission.cannot_create_definition_inline_unknown))?;
                    ensure!(
                        parameter_type == schema.parameter_type,
                        tr!(mission.parameter_type_does_not_match_schema)
                    );
                    ensure!(
                        slot.index < length
                            && schema.parameters.iter().any(|p| p.index == slot.index
                                && p.kind == schema::ParameterKind::Reference(kind)),
                        tr!(mission.slot_does_not_reference_selected_definition)
                    );
                    selected = Some(columns[cursor + slot.index].clone());
                }
                cursor += length;
            }
            // Uninterpreted trailing fields and operands remain byte-for-byte intact.
            return Ok(Binding {
                section: slot.field.clone(),
                key: source,
                raw,
                token: selected.context(tr!(mission.event_action_slot_no_longer_valid))?,
            });
        }
        Kind::Team if slot.row.is_none() && slot.index == 0 => {
            let expected = match slot.field.as_str() {
                "Script" => Kind::Script,
                "TaskForce" => Kind::TaskForce,
                "Tag" => Kind::Tag,
                _ => bail!(tr!(mission.unsupported_team_reference_field)),
            };
            ensure!(kind == expected, tr!(mission.team_field_does_not_match_new));
            let raw = doc.ini_value(&source, &slot.field).unwrap_or_default();
            let token = tokens(&raw);
            ensure!(
                token.len() == 1,
                tr!(mission.team_reference_contain_single_id)
            );
            return Ok(Binding {
                section: source,
                key: slot.field.clone(),
                raw,
                token: token[0].clone(),
            });
        }
        Kind::Tag if slot.field == "Trigger" && slot.row.is_none() && slot.index == 2 => {
            ensure!(
                kind == Kind::Trigger,
                tr!(mission.triggers_created_tag_trigger)
            );
            ("Tags".to_owned(), source, 2)
        }
        _ => bail!(tr!(mission.slot_does_not_support_inline_creation)),
    };
    let raw = doc
        .ini_value(&section, &key)
        .context(tr!(mission.reference_field_does_not_exist))?;
    let columns = tokens(&raw);
    let token = columns
        .get(column)
        .context(tr!(mission.reference_field_truncated))?
        .clone();
    Ok(Binding {
        section,
        key,
        raw,
        token,
    })
}

fn waypoint(doc: &MapDocument, index: u32) -> Result<String> {
    let token = schema::waypoint_token(index)?;
    ensure!(
        doc.record_iter().any(|(_, r)| r.section == "Waypoints"
            && r.key.parse::<u32>().ok() == Some(index)
            && r.cell().is_some_and(|cell| doc.contains_cell(cell))),
        tr!(mission.waypoint_does_not_exist_lies_outside)
    );
    Ok(token)
}

fn member(spec: &NewDefinition) -> Result<()> {
    ensure!(spec.member_count > 0, tr!(mission.member_count_positive));
    ensure!(
        !spec.member_type.is_empty()
            && spec.member_type.len() <= 24
            && spec
                .member_type
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        tr!(mission.member_type_contain_1_24_ascii)
    );
    Ok(())
}

fn script(doc: &mut MapDocument, spec: &NewDefinition) -> Result<String> {
    let id = next_id(doc, Kind::Script);
    super::create(doc, Kind::Script, &id, &spec.owner, None)?;
    put(doc, &id, "Name", &spec.name)?;
    put(doc, &id, "0", format!("3,{}", spec.waypoint))?;
    Ok(id)
}

fn task_force(doc: &mut MapDocument, spec: &NewDefinition) -> Result<String> {
    let id = next_id(doc, Kind::TaskForce);
    super::create(doc, Kind::TaskForce, &id, &spec.owner, None)?;
    put(doc, &id, "Name", &spec.name)?;
    put(
        doc,
        &id,
        "0",
        format!("{},{}", spec.member_count, spec.member_type),
    )?;
    Ok(id)
}

/// Leaves a single pending document transaction for the UI to commit or cancel.
/// Validates the source before creating anything; never falls back to a first dependency.
pub fn create_and_bind(doc: &mut MapDocument, slot: &Slot, spec: &NewDefinition) -> Result<String> {
    let binding = binding(doc, slot, spec.kind)?;
    validate_csv_text(&spec.name, tr!(common.name))?;
    validate_csv_text(&spec.owner, tr!(common.house))?;
    ensure!(
        matches!(spec.owner.as_str(), "Neutral" | "Special")
            || ids(doc, Kind::House).contains(&spec.owner),
        tr!(mission.house_does_not_exist)
    );
    let waypoint = if matches!(spec.kind, Kind::Team | Kind::Script) {
        Some(waypoint(doc, spec.waypoint)?)
    } else {
        None
    };
    let (mut selected_script, mut selected_task) = (None, None);
    if spec.kind == Kind::Team {
        selected_script = spec
            .script
            .as_deref()
            .map(|s| existing_id(doc, Kind::Script, s))
            .transpose()?;
        selected_task = spec
            .task_force
            .as_deref()
            .map(|s| existing_id(doc, Kind::TaskForce, s))
            .transpose()?;
    }
    if spec.kind == Kind::TaskForce || (spec.kind == Kind::Team && selected_task.is_none()) {
        member(spec)?;
    }
    let trigger = if spec.kind == Kind::Tag {
        let target = spec
            .trigger
            .as_deref()
            .or_else(|| (slot.source_kind == Kind::Trigger).then_some(slot.source_id.as_str()))
            .context(tr!(mission.select_target_trigger_new_tag))?;
        Some(existing_id(doc, Kind::Trigger, target)?)
    } else {
        None
    };
    // next_id's legacy full-registry fallback must never overwrite variable 0.
    let variable = if spec.kind == Kind::Variable {
        Some(
            (0..100)
                .map(|n| n.to_string())
                .find(|id| {
                    !doc.ini_entries("VariableNames")
                        .iter()
                        .any(|(_, key, _)| key.parse::<u32>().ok() == id.parse::<u32>().ok())
                })
                .context(tr!(mission.all_local_variable_slots_0_99))?,
        )
    } else {
        None
    };

    doc.atomic(move |doc| {
        let id = match spec.kind {
            Kind::Script => script(doc, spec)?,
            Kind::TaskForce => task_force(doc, spec)?,
            Kind::Team => {
                let script = match selected_script {
                    Some(id) => id,
                    None => script(doc, spec)?,
                };
                let task = match selected_task {
                    Some(id) => id,
                    None => task_force(doc, spec)?,
                };
                let id = next_id(doc, Kind::Team);
                super::create(doc, Kind::Team, &id, &spec.owner, None)?;
                put(doc, &id, "Name", &spec.name)?;
                put(doc, &id, "House", &spec.owner)?;
                put(doc, &id, "Script", &script)?;
                put(doc, &id, "TaskForce", &task)?;
                put(
                    doc,
                    &id,
                    "Waypoint",
                    waypoint.as_deref().context(tr!(mission.missing_waypoint))?,
                )?;
                id
            }
            Kind::Variable => {
                let id = variable.context(tr!(mission.no_free_variable_slot))?;
                put(doc, "VariableNames", &id, format!("{},0", spec.name))?;
                id
            }
            Kind::Trigger => {
                let id = authoring::create(doc, authoring::Template::Empty)?;
                put(
                    doc,
                    "Triggers",
                    &id,
                    format!("{},<none>,{},0,1,1,1,0", spec.owner, spec.name),
                )?;
                for tag in authoring::tags(doc, &id) {
                    put(doc, "Tags", &tag, format!("0,{},{}", spec.name, id))?;
                }
                id
            }
            Kind::Tag => {
                let id = next_id(doc, Kind::Tag);
                put(
                    doc,
                    "Tags",
                    &id,
                    format!(
                        "0,{},{}",
                        spec.name,
                        trigger.context(tr!(mission.missing_target_trigger))?
                    ),
                )?;
                id
            }
            _ => bail!(tr!(mission.unsupported_definition_type)),
        };
        binding.apply(doc, &id)?;
        Ok(id)
    })
}

#[cfg(test)]
#[path = "mission_inline/tests.rs"]
mod tests;
