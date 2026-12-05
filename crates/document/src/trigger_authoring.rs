//! Trigger-level commands keep definitions, tags and canvas bindings in one transaction.
use super::*;
use crate::document::{Target, Value};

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
    pub fn label(self) -> &'static str {
        match self {
            Self::Empty => "空白触发器",
            Self::TimedVictory => "定时胜利",
            Self::Reinforcement => "定时增援",
            Self::EnterCell => "进入区域",
            Self::Destroyed => "目标被摧毁",
            Self::LocalVariable => "局部变量条件",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Empty => "从空白开始添加事件和动作。",
            Self::TimedVictory => "经过 30 秒后宣告胜利；可直接修改时间。",
            Self::Reinforcement => "经过 30 秒后调用现有小队增援；使用小队的起始航点。",
            Self::EnterCell => "任意国家进入绑定格子时触发；创建后添加动作并绑定地图。",
            Self::Destroyed => "绑定对象被摧毁时触发；创建后添加动作并绑定对象。",
            Self::LocalVariable => "局部变量置位后触发；创建后添加动作。",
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
            let mut row = schema::row(true, opcode).context("事件 schema 不存在")?;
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
                actions.push(schema::row(false, 67).context("动作 schema 不存在")?)
            }
            Template::Reinforcement => {
                let team = ids(doc, Kind::Team)
                    .first()
                    .cloned()
                    .context("先在小队页面创建增援小队，并设置脚本、成员和起始航点。")?;
                let mut row = schema::row(false, 7).context("动作 schema 不存在")?;
                row[2] = team;
                actions.push(row);
            }
            _ => {}
        }
        put(
            doc,
            "Triggers",
            &id,
            format!("{owner},<none>,{},0,1,1,1,0", template.label()),
        )?;
        put(doc, "Events", &id, encode_list(&events))?;
        put(doc, "Actions", &id, encode_list(&actions))?;
        for tag in tags(doc, &id) {
            put(doc, "Tags", &tag, format!("0,{},{}", template.label(), id))?;
        }
        Ok(id)
    })
}

pub fn ensure_tag(doc: &mut MapDocument, trigger: &str) -> Result<String> {
    ensure!(
        ids(doc, Kind::Trigger)
            .iter()
            .any(|id| same_id(Kind::Trigger, id, trigger)),
        "触发器不存在"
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
    /// FA2sp path without brackets, e.g. `A.B`; empty removes the group prefix.
    pub group: Option<String>,
}

fn text(value: &str, label: &str) -> Result<()> {
    ensure!(
        !value.trim().is_empty()
            && !value
                .chars()
                .any(|c| c.is_control() || matches!(c, ',' | ';')),
        "{label}不能为空，也不能包含逗号、分号或控制字符"
    );
    Ok(())
}

fn owner_exists(doc: &MapDocument, owner: &str) -> Result<()> {
    text(owner, "所属方")?;
    ensure!(
        matches!(owner, "Neutral" | "Special")
            || ids(doc, Kind::House).iter().any(|id| id == owner),
        "所属方不存在：{owner}"
    );
    Ok(())
}

fn existing(doc: &MapDocument, kind: Kind, id: &str) -> Result<String> {
    text(id, kind.label())?;
    let canonical = ids(doc, kind)
        .into_iter()
        .find(|candidate| same_id(kind, candidate, id))
        .with_context(|| format!("{}不存在：{id}", kind.label()))?;
    ensure!(
        !kind.section_definition() || !doc.ini_entries(&canonical).is_empty(),
        "{}定义缺失：{id}",
        kind.label()
    );
    Ok(canonical)
}

fn header(
    doc: &mut MapDocument,
    trigger: &str,
    edit: impl FnOnce(&mut Vec<Vec<u8>>) -> Result<()>,
) -> Result<()> {
    let raw = doc.ini_value("Triggers", trigger).context("触发器不存在")?;
    let mut columns: Vec<Vec<u8>> = raw.split(|b| *b == b',').map(<[u8]>::to_vec).collect();
    ensure!(columns.len() >= 7, "触发器 header 格式不完整：{trigger}");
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
            text(group, "分组")?;
            ensure!(
                !group.contains(['[', ']'])
                    && group
                        .split('.')
                        .all(|part| !part.is_empty() && part.trim() == part),
                "分组须为不含方括号的路径，如 A.B"
            );
        }
        let targets = triggers
            .iter()
            .map(|trigger| existing(doc, Kind::Trigger, trigger))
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
        let trigger = existing(doc, Kind::Trigger, trigger)?;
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
            _ => anyhow::bail!("难度须为 0（简单）、1（普通）或 2（困难）"),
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
        text(&spec.name, "名称")?;
        owner_exists(doc, &spec.owner)?;
        let time = schema::opcode(true, 13)
            .context("事件 schema 不存在")?
            .parameters
            .iter()
            .find(|p| p.index == 2)
            .context("时间 schema 不存在")?;
        if let Some(error) = schema::parameter_error(doc, time.kind, &spec.seconds.to_string()) {
            anyhow::bail!("时间：{error}");
        }
        let waypoint = schema::waypoint_token(spec.waypoint)?;
        if let Some(error) = schema::parameter_error(
            doc,
            schema::ParameterKind::Waypoint { letters: true },
            &waypoint,
        ) {
            anyhow::bail!("入口航点：{error}");
        }
        let team = if let Some(team) = &spec.team {
            existing(doc, Kind::Team, team)?
        } else {
            ensure!(
                (1..=6).contains(&spec.members.len()),
                "成员须有 1～6 种类型"
            );
            for (count, unit) in &spec.members {
                ensure!(
                    *count > 0 && *count <= i32::MAX as u32,
                    "成员数量须为 1～{}",
                    i32::MAX
                );
                ensure!(
                    !unit.is_empty()
                        && unit.len() <= 24
                        && unit
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                    "成员类型须为 1～24 位 ASCII 字母、数字、下划线或连字符"
                );
            }
            let script = if let Some(script) = &spec.script {
                existing(doc, Kind::Script, script)?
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
        let mut event = schema::row(true, 13).context("事件 schema 不存在")?;
        event[2] = spec.seconds.to_string();
        let mut action = schema::row(false, 7).context("动作 schema 不存在")?;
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
    ensure!(ids(doc, Kind::Tag).iter().any(|id| id == tag), "标签不存在");
    if let Some(id) = object {
        let record = doc.record(id).context("对象不存在")?;
        let column = match record.section.as_str() {
            "Structures" => 6,
            "Infantry" => 8,
            "Units" | "Aircraft" => 7,
            _ => anyhow::bail!("该对象不支持标签，请选择建筑、步兵、车辆或飞机。"),
        };
        let fields = csv(&String::from_utf8_lossy(&record.value));
        let old = fields.get(column).context("对象缺少标签字段")?;
        ensure!(
            replace || unbound(old) || same_id(Kind::Tag, old, tag),
            "对象已关联标签 {old}；勾选替换已有绑定后重试。"
        );
        let record = record.patched(&[(column, tag.into())])?;
        doc.set(Target::Record(id), Some(Value::Record(record)))
    } else {
        let key = cell_key(doc, at)?;
        let old = doc.ini_text("CellTags", &key);
        ensure!(
            replace || unbound(&old) || same_id(Kind::Tag, &old, tag),
            "格子已关联标签 {old}；勾选替换已有绑定后重试。"
        );
        bind_cell(doc, at, tag)
    }
}

#[cfg(test)]
#[path = "trigger_authoring/tests.rs"]
mod tests;
