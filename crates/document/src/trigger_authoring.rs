//! Trigger-level commands keep definitions, tags and canvas bindings in one transaction.
use super::*;
use crate::document::{Target, Value};
use ra2_map_i18n::{source, tr};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Template {
    #[default]
    Empty,
    TimedVictory,
    Reinforcement,
    EnterCell,
    Destroyed,
    LocalVariable,
}
impl Template {
    pub const ALL: [Self; 6] = [
        Self::Empty,
        Self::TimedVictory,
        Self::Reinforcement,
        Self::EnterCell,
        Self::Destroyed,
        Self::LocalVariable,
    ];
    /// Historical names stored in the map. UI wording can change independently.
    fn default_ini_name(self) -> &'static str {
        match self {
            Self::Empty => "空白触发器",
            Self::TimedVictory => "定时胜利",
            Self::Reinforcement => "定时增援",
            Self::EnterCell => "进入区域",
            Self::Destroyed => "目标被摧毁",
            Self::LocalVariable => "局部变量条件",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => source!(mission.empty_trigger),
            Self::TimedVictory => source!(mission.timed_victory),
            Self::Reinforcement => source!(mission.timed_reinforcements),
            Self::EnterCell => source!(mission.enter_area),
            Self::Destroyed => source!(mission.target_destroyed),
            Self::LocalVariable => source!(mission.local_variable_condition),
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Empty => source!(mission.start_empty_list_events_actions),
            Self::TimedVictory => source!(mission.declare_victory_after_30_seconds_edit),
            Self::Reinforcement => source!(mission.reinforce_existing_team_after_30_seconds),
            Self::EnterCell => source!(mission.trigger_any_country_enters_bound_cell),
            Self::Destroyed => source!(mission.trigger_bound_object_destroyed_add_actions),
            Self::LocalVariable => source!(mission.trigger_local_variable_set_add_actions),
        }
    }
}

pub fn tags(doc: &MapDocument, trigger: &str) -> Vec<String> {
    ids(doc, Kind::Tag)
        .into_iter()
        .filter(|id| {
            csv(&doc.ini_text("Tags", id))
                .get(2)
                .is_some_and(|target| same_id(Kind::Trigger, target, trigger))
        })
        .collect()
}

/// Select an existing House or the built-in neutral House; never invent a missing owner.
pub fn create(doc: &mut MapDocument, template: Template) -> Result<String> {
    doc.atomic(|doc| {
        let owner = ids(doc, Kind::House)
            .first()
            .cloned()
            .unwrap_or_else(|| "Neutral".into());
        let id = next_id(doc, Kind::Trigger);
        super::create(doc, Kind::Trigger, &id, &owner, None)?;
        let mut events = Vec::new();
        let mut actions = Vec::new();
        let event = match template {
            Template::Empty => None,
            Template::TimedVictory | Template::Reinforcement => Some(13),
            Template::EnterCell => Some(1),
            Template::Destroyed => Some(7),
            Template::LocalVariable => Some(36),
        };
        if let Some(opcode) = event {
            let mut row = schema::row(true, opcode).context(tr!(mission.missing_event_schema))?;
            if opcode == 13 {
                row[2] = "30".into();
            }
            if opcode == 1 {
                row[2] = "-1".into();
            }
            if opcode == 36 {
                let variable = if let Some(id) = ids(doc, Kind::Variable).first() {
                    id.clone()
                } else {
                    super::create(doc, Kind::Variable, "0", &owner, None)?;
                    "0".into()
                };
                row[2] = variable;
            }
            events.push(row);
        }
        match template {
            Template::TimedVictory => {
                actions.push(schema::row(false, 67).context(tr!(mission.missing_action_schema))?)
            }
            Template::Reinforcement => {
                let team = ids(doc, Kind::Team)
                    .first()
                    .cloned()
                    .context(tr!(mission.create_reinforcement_team_teams_first_set))?;
                let mut row = schema::row(false, 7).context(tr!(mission.missing_action_schema))?;
                row[2] = team;
                actions.push(row);
            }
            _ => {}
        }
        let name = template.default_ini_name();
        put(
            doc,
            "Triggers",
            &id,
            format!("{owner},<none>,{name},0,1,1,1,0"),
        )?;
        put(doc, "Events", &id, encode_list(&events))?;
        put(doc, "Actions", &id, encode_list(&actions))?;
        for tag in tags(doc, &id) {
            put(doc, "Tags", &tag, format!("0,{name},{id}"))?;
        }
        Ok(id)
    })
}

pub fn ensure_tag(doc: &mut MapDocument, trigger: &str) -> Result<String> {
    ensure!(
        ids(doc, Kind::Trigger)
            .iter()
            .any(|id| same_id(Kind::Trigger, id, trigger)),
        tr!(mission.trigger_does_not_exist)
    );
    if let Some(tag) = tags(doc, trigger).first() {
        return Ok(tag.clone());
    }
    let tag = next_id(doc, Kind::Tag);
    put(doc, "Tags", &tag, format!("0,{trigger},{trigger}"))?;
    Ok(tag)
}

/// Changes only the requested trigger header columns; `None` leaves bytes untouched.
#[derive(Clone, Debug, Default)]
pub struct BatchEdit {
    pub owner: Option<String>,
    pub enabled: Option<bool>,
    pub difficulties: Option<[bool; 3]>,
    /// Group path without brackets, e.g. `A.B`. An empty path removes the group prefix.
    pub group: Option<String>,
}

fn owner_exists(doc: &MapDocument, owner: &str) -> Result<()> {
    validate_csv_text(owner, tr!(common.house))?;
    ensure!(
        matches!(owner, "Neutral" | "Special")
            || ids(doc, Kind::House).iter().any(|id| id == owner),
        tr!(mission.house_does_not_exist_owner, owner = owner)
    );
    Ok(())
}

fn header(
    doc: &mut MapDocument,
    trigger: &str,
    edit: impl FnOnce(&mut Vec<Vec<u8>>) -> Result<()>,
) -> Result<()> {
    let raw = doc
        .ini_value("Triggers", trigger)
        .context(tr!(mission.trigger_does_not_exist))?;
    let mut columns: Vec<Vec<u8>> = raw.split(|b| *b == b',').map(<[u8]>::to_vec).collect();
    ensure!(
        columns.len() >= 7,
        tr!(mission.incomplete_trigger_header_trigger, trigger = trigger)
    );
    edit(&mut columns)?;
    doc.set_ini("Triggers", trigger, Some(columns.join(&b',')))
}

/// One savepoint for the whole selection; callers decide when to commit history.
pub fn batch_edit(doc: &mut MapDocument, triggers: &[String], patch: &BatchEdit) -> Result<()> {
    doc.atomic(|doc| {
        if let Some(owner) = &patch.owner {
            owner_exists(doc, owner)?;
        }
        if let Some(group) = &patch.group
            && !group.is_empty()
        {
            validate_csv_text(group, tr!(common.group))?;
            ensure!(
                !group.contains(['[', ']'])
                    && group
                        .split('.')
                        .all(|part| !part.is_empty() && part.trim() == part),
                tr!(mission.use_group_path_without_square_brackets)
            );
        }
        let targets = triggers
            .iter()
            .map(|trigger| existing_id(doc, Kind::Trigger, trigger))
            .collect::<Result<Vec<_>>>()?;
        for trigger in targets {
            header(doc, &trigger, |columns| {
                if let Some(owner) = &patch.owner {
                    columns[0] = owner.as_bytes().to_vec();
                }
                if let Some(enabled) = patch.enabled {
                    columns[3] = if enabled { b"0" } else { b"1" }.to_vec();
                }
                if let Some(difficulties) = patch.difficulties {
                    for (column, enabled) in columns[4..7].iter_mut().zip(difficulties) {
                        *column = if enabled { b"1" } else { b"0" }.to_vec();
                    }
                }
                if let Some(group) = &patch.group {
                    let name = &columns[2];
                    let end = if name.starts_with(b"[") {
                        name.iter().position(|b| *b == b']').map_or(0, |i| i + 1)
                    } else {
                        0
                    };
                    columns[2] = if group.is_empty() {
                        name[end..].to_vec()
                    } else {
                        [b"[", group.as_bytes(), b"]", &name[end..]].concat()
                    };
                }
                Ok(())
            })?;
        }
        Ok(())
    })
}

pub fn duplicate(doc: &mut MapDocument, trigger: &str) -> Result<String> {
    duplicate_with_dependencies(doc, trigger, false)
}

/// Copy tags independently in both modes; optionally clone the outgoing local graph.
pub fn duplicate_with_dependencies(
    doc: &mut MapDocument,
    trigger: &str,
    dependencies: bool,
) -> Result<String> {
    doc.atomic(|doc| {
        let trigger = existing_id(doc, Kind::Trigger, trigger)?;
        copy_safety::preflight(doc)?;
        let id = next_id(doc, Kind::Trigger);
        let copies = graph::copy(doc, Kind::Trigger, &trigger, &id, dependencies)?;
        copy_safety::audit_copies(doc, &copies)?;
        ensure_tag(doc, &id)?;
        header(doc, &id, |columns| {
            columns[2].extend_from_slice(b" (Copy)");
            Ok(())
        })?;
        Ok(id)
    })
}

/// Difficulty affects only header flags and the name, never global variable operands.
pub fn duplicate_variant(
    doc: &mut MapDocument,
    trigger: &str,
    difficulty: usize,
    dependencies: bool,
) -> Result<String> {
    doc.atomic(|doc| {
        let suffix: &[u8] = match difficulty {
            0 => b" (Easy)",
            1 => b" (Normal)",
            2 => b" (Hard)",
            _ => anyhow::bail!(tr!(mission.difficulty_0_easy_1_normal_2)),
        };
        let id = duplicate_with_dependencies(doc, trigger, dependencies)?;
        let mut difficulties = [false; 3];
        difficulties[difficulty] = true;
        batch_edit(
            doc,
            std::slice::from_ref(&id),
            &BatchEdit {
                difficulties: Some(difficulties),
                ..BatchEdit::default()
            },
        )?;
        header(doc, &id, |columns| {
            columns[2].extend_from_slice(suffix);
            Ok(())
        })?;
        Ok(id)
    })
}

#[derive(Clone, Debug)]
pub struct ReinforcementSpec {
    pub name: String,
    pub owner: String,
    pub seconds: u32,
    /// Existing team to reference unchanged; `None` builds a new dependency chain.
    pub team: Option<String>,
    pub waypoint: u32,
    pub members: Vec<(u32, String)>,
    pub script: Option<String>,
}

pub fn create_reinforcement(doc: &mut MapDocument, spec: &ReinforcementSpec) -> Result<String> {
    doc.atomic(|doc| {
        validate_csv_text(&spec.name, tr!(common.name))?;
        owner_exists(doc, &spec.owner)?;
        let time = schema::opcode(true, 13)
            .context(tr!(mission.missing_event_schema))?
            .parameters
            .iter()
            .find(|p| p.index == 2)
            .context(tr!(mission.missing_time_schema))?;
        if let Some(error) = schema::parameter_error(doc, time.kind, &spec.seconds.to_string()) {
            anyhow::bail!(tr!(mission.time_error, error = error));
        }
        let waypoint = schema::waypoint_token(spec.waypoint)?;
        if let Some(error) = schema::parameter_error(
            doc,
            schema::ParameterKind::Waypoint { letters: true },
            &waypoint,
        ) {
            anyhow::bail!(tr!(mission.entry_waypoint_error, error = error));
        }
        let team = if let Some(team) = &spec.team {
            existing_id(doc, Kind::Team, team)?
        } else {
            ensure!(
                (1..=6).contains(&spec.members.len()),
                tr!(mission.choose_1_6_member_types)
            );
            for (count, unit) in &spec.members {
                ensure!(
                    *count > 0 && *count <= i32::MAX as u32,
                    tr!(mission.member_count_between_1_max, max = i32::MAX)
                );
                ensure!(
                    !unit.is_empty()
                        && unit.len() <= 24
                        && unit
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                    tr!(mission.member_type_contain_1_24_ascii)
                );
            }
            let script = if let Some(script) = &spec.script {
                existing_id(doc, Kind::Script, script)?
            } else {
                let script = next_id(doc, Kind::Script);
                super::create(doc, Kind::Script, &script, &spec.owner, None)?;
                put(doc, &script, "Name", &spec.name)?;
                script
            };
            let task = next_id(doc, Kind::TaskForce);
            super::create(doc, Kind::TaskForce, &task, &spec.owner, None)?;
            put(doc, &task, "Name", &spec.name)?;
            for (index, (count, unit)) in spec.members.iter().enumerate() {
                put(doc, &task, &index.to_string(), format!("{count},{unit}"))?;
            }
            let team = next_id(doc, Kind::Team);
            super::create(doc, Kind::Team, &team, &spec.owner, None)?;
            // The generic factory selects the first entries. Always replace both edges.
            put(doc, &team, "Script", script)?;
            put(doc, &team, "TaskForce", task)?;
            put(doc, &team, "Waypoint", &waypoint)?;
            put(doc, &team, "Name", &spec.name)?;
            team
        };
        let id = next_id(doc, Kind::Trigger);
        super::create(doc, Kind::Trigger, &id, &spec.owner, None)?;
        header(doc, &id, |columns| {
            columns[2] = spec.name.as_bytes().to_vec();
            Ok(())
        })?;
        let mut event = schema::row(true, 13).context(tr!(mission.missing_event_schema))?;
        event[2] = spec.seconds.to_string();
        let mut action = schema::row(false, 7).context(tr!(mission.missing_action_schema))?;
        action[2] = team;
        put(doc, "Events", &id, encode_list(&[event]))?;
        put(doc, "Actions", &id, encode_list(&[action]))?;
        for tag in tags(doc, &id) {
            put(doc, "Tags", &tag, format!("0,{},{}", spec.name, id))?;
        }
        Ok(id)
    })
}

/// Remove only unused tags. Object/cell bindings and incoming trigger links block deletion.
pub fn delete(doc: &mut MapDocument, trigger: &str) -> Result<()> {
    doc.atomic(|doc| {
        for tag in tags(doc, trigger) {
            super::delete(doc, Kind::Tag, &tag)?;
        }
        super::delete(doc, Kind::Trigger, trigger)
    })
}

fn unbound(value: &str) -> bool {
    value.is_empty()
        || value.eq_ignore_ascii_case("none")
        || value.eq_ignore_ascii_case("<none>")
        || value == "-1"
}

pub fn bind(
    doc: &mut MapDocument,
    tag: &str,
    at: Cell,
    object: Option<u64>,
    replace: bool,
) -> Result<()> {
    ensure!(
        ids(doc, Kind::Tag).iter().any(|id| id == tag),
        tr!(mission.missing_tag_label)
    );
    if let Some(id) = object {
        let record = doc.record(id).context(tr!(common.object_does_not_exist))?;
        let column = match record.section.as_str() {
            "Structures" => 6,
            "Infantry" => 8,
            "Units" | "Aircraft" => 7,
            _ => anyhow::bail!(tr!(mission.object_does_not_support_tags_select)),
        };
        let fields = csv(&String::from_utf8_lossy(&record.value));
        let old = fields
            .get(column)
            .context(tr!(mission.object_no_tag_field))?;
        ensure!(
            replace || unbound(old) || same_id(Kind::Tag, old, tag),
            tr!(mission.object_tag_old_select_option_replace, old = old)
        );
        let record = record.patched(&[(column, tag.into())])?;
        doc.set(Target::Record(id), Some(Value::Record(record)))
    } else {
        let key = cell_key(doc, at)?;
        let old = doc.ini_text("CellTags", &key);
        ensure!(
            replace || unbound(&old) || same_id(Kind::Tag, &old, tag),
            tr!(mission.cell_tag_old_select_option_replace, old = old)
        );
        bind_cell(doc, at, tag)
    }
}

#[cfg(test)]
#[path = "trigger_authoring/tests.rs"]
mod tests;
