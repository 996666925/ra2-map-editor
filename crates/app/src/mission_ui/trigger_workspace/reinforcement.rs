//! UI-only reinforcement plan. The caller creates any waypoint and definitions atomically.
use crate::{
    i18n::{self, tr},
    map::MapScene,
    mission_ui::{choices, control_spacing},
};
use eframe::egui;
use ra2_map_document::{
    document::{Cell, MapDocument},
    mission::{
        self, Kind, authoring,
        schema::{self, ParameterKind},
    },
};
use std::collections::BTreeSet;

#[derive(Default, PartialEq, Eq)]
enum Mode {
    #[default]
    New,
    Existing,
}

struct Member {
    unit: String,
    count: u32,
}

pub(super) struct Wizard {
    pub open: bool,
    name: String,
    owner: String,
    seconds: u32,
    mode: Mode,
    team: String,
    waypoint: String,
    create_waypoint: bool,
    waypoint_cell: Option<Cell>,
    members: Vec<Member>,
    reuse_script: bool,
    script: String,
}
impl Default for Wizard {
    fn default() -> Self {
        Self {
            open: false,
            name: String::new(),
            owner: String::new(),
            seconds: 30,
            mode: Mode::New,
            team: String::new(),
            waypoint: String::new(),
            create_waypoint: false,
            waypoint_cell: None,
            members: vec![Member {
                unit: String::new(),
                count: 1,
            }],
            reuse_script: false,
            script: String::new(),
        }
    }
}

pub(super) struct WizardResult {
    pub spec: authoring::ReinforcementSpec,
    pub new_waypoint: Option<Cell>,
}

pub(super) fn show(
    ctx: &egui::Context,
    doc: &MapDocument,
    scene: &MapScene,
    cell: Option<Cell>,
    state: &mut Wizard,
) -> Option<WizardResult> {
    if !state.open {
        return None;
    }
    let mut open = state.open;
    let mut cancel = false;
    let mut result = None;
    crate::ui_theme::window(
        ctx,
        tr!("增援向导"),
        "reinforcement-wizard",
        egui::vec2(620., 650.),
    )
    .open(&mut open)
    .show(ctx, |ui| {
        control_spacing(ui);
        egui::ScrollArea::vertical()
            .id_salt("reinforcement-wizard-scroll")
            .max_height((ui.available_height() - 48.).max(100.))
            .show(ui, |ui| {
                ui.label(tr!("名称"));
                ui.text_edit_singleline(&mut state.name)
                    .accessible_name(tr!("增援名称"));
                ui.label(tr!("所属方"));
                let mut owners =
                    choices::references(ctx, Kind::House, doc, &scene.mission_definitions)
                        .as_ref()
                        .clone();
                for owner in ["Neutral", "Special"] {
                    if !owners.iter().any(|(id, _)| id == owner) {
                        owners.push((owner.into(), owner.into()));
                    }
                }
                picker(ui, "owner", tr!("所属方"), &mut state.owner, &owners);
                ui.horizontal(|ui| {
                    ui.label(tr!("时间"));
                    let (min, max) = time_range();
                    ui.add(egui::DragValue::new(&mut state.seconds).range(min..=max))
                        .accessible_name(tr!("增援时间"));
                    ui.label(tr!("秒"));
                });
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut state.mode, Mode::New, tr!("新建小队"));
                    ui.selectable_value(&mut state.mode, Mode::Existing, tr!("复用已有小队"));
                });
                ui.separator();
                ui.small(tr!("复用仅支持当前地图中已有完整定义的小队与脚本。"));
                if state.mode == Mode::Existing {
                    let teams = local_choices(ctx, doc, scene, Kind::Team);
                    picker(ui, "team", tr!("小队"), &mut state.team, &teams);
                    if teams.is_empty() {
                        ui.label(tr!("没有可复用的小队，请切换到新建小队。"));
                    }
                    if let Some(team) = local_definition(doc, Kind::Team, &state.team) {
                        team_preview(ui, ctx, doc, scene, &team);
                    }
                } else {
                    new_team_form(ui, ctx, doc, scene, cell, state);
                }
                ui.separator();
                ui.strong(tr!("创建预览"));
                ui.label(tr!("将创建触发器、事件、动作及单次触发标签。"));
                if state.mode == Mode::New {
                    ui.label(tr!("将创建小队与特遣部队。"));
                    if state.reuse_script {
                        let scripts =
                            choices::references(ctx, Kind::Script, doc, &scene.mission_definitions);
                        ui.label(format!(
                            "{}: {}",
                            tr!("复用已有脚本"),
                            selected_label(&state.script, &scripts)
                        ));
                    } else {
                        ui.label(tr!(
                            "将创建默认脚本：移动到航点 0（A），全体成员抵达后推进。"
                        ));
                    }
                    if state.create_waypoint
                        && let (Some(index), Some(at)) = (unused_waypoint(doc), state.waypoint_cell)
                    {
                        ui.label(tr!(
                            "新建入口航点 {index}，格子 ({x}, {y})",
                            index = index,
                            x = at[0],
                            y = at[1]
                        ));
                    }
                } else {
                    let teams =
                        choices::references(ctx, Kind::Team, doc, &scene.mission_definitions);
                    ui.label(format!(
                        "{}: {}",
                        tr!("复用已有小队"),
                        selected_label(&state.team, &teams)
                    ));
                    ui.label(tr!("保留所选小队的脚本、成员、所属方与起始航点。"));
                }
            });
        ui.separator();
        let plan = build_result(doc, state);
        if let Err(message) = &plan {
            ui.colored_label(egui::Color32::YELLOW, *message);
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(plan.is_ok(), egui::Button::new(tr!("创建增援")))
                .clicked()
            {
                result = plan.ok();
            }
            cancel = ui.button(tr!("取消")).clicked();
        });
    });
    if !open || cancel || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.open = false;
        return None;
    }
    if result.is_some() {
        // Keep all inputs and the preview cell so a failed submission can reopen
        // this same plan. The caller owns the transaction and failure handling.
        state.open = false;
    }
    result
}

fn new_team_form(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    doc: &MapDocument,
    scene: &MapScene,
    cell: Option<Cell>,
    state: &mut Wizard,
) {
    ui.label(tr!("起始航点"));
    if ui
        .checkbox(&mut state.create_waypoint, tr!("在当前格新建入口航点"))
        .changed()
        && state.create_waypoint
    {
        state.waypoint_cell = cell;
    }
    if state.create_waypoint {
        if ui
            .add_enabled(cell.is_some(), egui::Button::new(tr!("使用当前选中格")))
            .clicked()
        {
            state.waypoint_cell = cell;
        }
        if state.waypoint_cell.is_none() {
            ui.label(tr!(
                "请先在地图选中一个格子，再使用当前选中格；也可取消勾选并选择已有航点。"
            ));
        }
    } else {
        let waypoints = choices::get(ctx, ParameterKind::Waypoint { letters: false }, doc, scene);
        picker(ui, "waypoint", tr!("航点"), &mut state.waypoint, &waypoints);
        if waypoints.is_empty() {
            ui.label(tr!(
                "地图没有航点；请在地图选中格子并勾选在当前格新建入口航点。"
            ));
        }
    }
    ui.label(tr!("成员类型"));
    let units = choices::get(ctx, ParameterKind::Type("Foot"), doc, scene);
    let mut remove = None;
    for (index, member) in state.members.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            picker(ui, "unit", tr!("成员类型"), &mut member.unit, &units);
            ui.horizontal(|ui| {
                ui.label(tr!("数量"));
                ui.add(egui::DragValue::new(&mut member.count).range(1..=i32::MAX as u32))
                    .accessible_name(tr!("数量"));
                if ui
                    .add_enabled(index > 0, egui::Button::new(tr!("删除")))
                    .clicked()
                {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        state.members.remove(index);
    }
    if ui
        .add_enabled(state.members.len() < 6, egui::Button::new(tr!("添加成员")))
        .clicked()
    {
        state.members.push(Member {
            unit: String::new(),
            count: 1,
        });
    }
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut state.reuse_script, false, tr!("新建默认脚本"));
        ui.selectable_value(&mut state.reuse_script, true, tr!("复用已有脚本"));
    });
    if state.reuse_script {
        let scripts = local_choices(ctx, doc, scene, Kind::Script);
        picker(ui, "script", tr!("脚本"), &mut state.script, &scripts);
    } else if let Some(opcode) = schema::scripts::opcode(3) {
        ui.label(format!(
            "{}: {} · 0 (A)",
            tr!("脚本"),
            i18n::text(opcode.name)
        ));
        ui.small(i18n::text(opcode.hint));
    }
}

fn picker(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    value: &mut String,
    options: &[(String, String)],
) {
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width().min(500.))
        .height(230.)
        .selected_text(selected_label(value, options))
        .show_ui(ui, |ui| {
            crate::mission_ui::picker_spacing(ui);
            let key = ui.scope_id().with("name-filter");
            let mut search = ui.data_mut(|d| d.get_temp::<String>(key).unwrap_or_default());
            ui.add(egui::TextEdit::singleline(&mut search).hint_text(tr!("搜索名称或编号…")))
                .accessible_name(tr!("搜索{arg0}", arg0 = label));
            let lower = search.to_lowercase();
            for (id, label) in options
                .iter()
                .filter(|(_, label)| label.to_lowercase().contains(&lower))
            {
                ui.selectable_value(value, id.clone(), label)
                    .on_hover_text(label);
            }
            ui.data_mut(|d| d.insert_temp(key, search));
        })
        .response
        .accessible_name(label);
}

fn selected_label<'a>(id: &'a str, choices: &'a [(String, String)]) -> &'a str {
    choices
        .iter()
        .find(|(value, _)| value == id)
        .map(|(_, label)| label.as_str())
        .unwrap_or_else(|| if id.is_empty() { tr!("选择…") } else { id })
}

fn local_choices(
    ctx: &egui::Context,
    doc: &MapDocument,
    scene: &MapScene,
    kind: Kind,
) -> Vec<(String, String)> {
    let local: BTreeSet<_> = mission::ids(doc, kind)
        .into_iter()
        .filter(|id| !doc.ini_entries(id).is_empty())
        .collect();
    choices::references(ctx, kind, doc, &scene.mission_definitions)
        .iter()
        .filter(|(id, _)| local.contains(id))
        .cloned()
        .collect()
}

fn team_preview(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    doc: &MapDocument,
    scene: &MapScene,
    team: &str,
) {
    for (key, kind) in [
        ("Script", Kind::Script),
        ("TaskForce", Kind::TaskForce),
        ("House", Kind::House),
    ] {
        let value = doc.ini_text(team, key);
        let id = local_definition(doc, kind, &value).unwrap_or(value);
        let options = choices::references(ctx, kind, doc, &scene.mission_definitions);
        ui.label(format!(
            "{}: {}",
            i18n::text(kind.label()),
            selected_label(&id, &options)
        ));
        if kind == Kind::Script {
            for (_, key, row) in doc
                .ini_entries(&id)
                .into_iter()
                .filter(|(_, key, _)| key.parse::<usize>().is_ok())
            {
                let text = String::from_utf8_lossy(&row);
                let fields = mission::csv(&text);
                let name = fields
                    .first()
                    .and_then(|op| op.parse().ok())
                    .and_then(schema::scripts::opcode);
                ui.small(format!(
                    "{key}: {} · {}",
                    name.map_or(fields[0].as_str(), |op| i18n::text(op.name)),
                    fields.get(1).map_or("", String::as_str)
                ));
            }
        }
        if kind == Kind::TaskForce {
            for (_, _, row) in doc
                .ini_entries(&id)
                .into_iter()
                .filter(|(_, key, _)| key.parse::<usize>().is_ok())
            {
                let fields = mission::csv(&String::from_utf8_lossy(&row));
                if let [count, unit, ..] = fields.as_slice() {
                    ui.label(format!(
                        "{count} × {} ({unit})",
                        scene.catalog.object_label(unit)
                    ));
                } else {
                    ui.monospace(String::from_utf8_lossy(&row).into_owned());
                }
            }
        }
    }
    let token = doc.ini_text(team, "Waypoint");
    let index = schema::waypoint_index(&token, true);
    ui.label(format!(
        "{}: {}",
        tr!("起始航点"),
        index.map_or(token.clone(), |i| format!("{i} ({token})"))
    ));
}

fn valid_text(value: &str) -> bool {
    !value.trim().is_empty()
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, ',' | ';'))
}

fn local_definition(doc: &MapDocument, kind: Kind, id: &str) -> Option<String> {
    if !valid_text(id) {
        return None;
    }
    mission::ids(doc, kind).into_iter().find(|candidate| {
        mission::same_id(kind, candidate, id) && !doc.ini_entries(candidate).is_empty()
    })
}

fn time_range() -> (u32, u32) {
    schema::opcode(true, 13)
        .and_then(|op| op.parameters.iter().find(|p| p.index == 2))
        .and_then(|p| match p.kind {
            ParameterKind::Integer { min, max, .. } => Some((min.max(0) as u32, max as u32)),
            _ => None,
        })
        .unwrap_or((0, (i32::MAX / 15) as u32))
}

fn unused_waypoint(doc: &MapDocument) -> Option<u32> {
    let used: BTreeSet<u32> = doc
        .record_iter()
        .filter(|(_, r)| r.section == "Waypoints")
        .filter_map(|(_, r)| r.key.parse().ok())
        .collect();
    (0..=schema::MAX_WAYPOINT_INDEX).find(|index| !used.contains(index))
}

fn build_result(doc: &MapDocument, state: &Wizard) -> Result<WizardResult, &'static str> {
    if !valid_text(&state.name) {
        return Err(tr!("名称不能为空，也不能包含逗号、分号或控制字符"));
    }
    if !valid_text(&state.owner)
        || !(matches!(state.owner.as_str(), "Neutral" | "Special")
            || mission::ids(doc, Kind::House).contains(&state.owner))
    {
        return Err(tr!("请选择有效的所属方。"));
    }
    let (min, max) = time_range();
    if !(min..=max).contains(&state.seconds) {
        return Err(tr!("时间超出允许范围。"));
    }
    let mut spec = authoring::ReinforcementSpec {
        name: state.name.clone(),
        owner: state.owner.clone(),
        seconds: state.seconds,
        team: None,
        waypoint: 0,
        members: Vec::new(),
        script: None,
    };
    if state.mode == Mode::Existing {
        let team = local_definition(doc, Kind::Team, &state.team)
            .ok_or_else(|| tr!("请主动选择地图中已有完整定义的小队。"))?;
        spec.waypoint = schema::waypoint_index(&doc.ini_text(&team, "Waypoint"), true)
            .ok_or_else(|| tr!("所选小队的起始航点无效；请先修正小队或新建小队。"))?;
        if schema::parameter_error(
            doc,
            ParameterKind::Waypoint { letters: false },
            &spec.waypoint.to_string(),
        )
        .is_some()
        {
            return Err(tr!("所选小队的起始航点不存在；请先创建该航点或新建小队。"));
        }
        spec.team = Some(team);
        return Ok(WizardResult {
            spec,
            new_waypoint: None,
        });
    }
    let new_waypoint = if state.create_waypoint {
        let at = state.waypoint_cell.ok_or_else(|| {
            tr!("请先在地图选中一个格子，再使用当前选中格；也可取消勾选并选择已有航点。")
        })?;
        if doc.check_cell(at).is_err() {
            return Err(tr!("选中格不在地图范围内，请重新选择。"));
        }
        if at[0] >= 1000 {
            return Err(tr!("航点横坐标须小于 1000"));
        }
        spec.waypoint =
            unused_waypoint(doc).ok_or_else(|| tr!("没有可用的航点编号，请复用已有航点。"))?;
        Some(at)
    } else {
        spec.waypoint = schema::waypoint_index(&state.waypoint, false)
            .ok_or_else(|| tr!("请选择已有入口航点，或在当前格新建入口航点。"))?;
        if schema::parameter_error(
            doc,
            ParameterKind::Waypoint { letters: false },
            &state.waypoint,
        )
        .is_some()
        {
            return Err(tr!("请选择已有入口航点，或在当前格新建入口航点。"));
        }
        None
    };
    if !(1..=6).contains(&state.members.len())
        || state.members.iter().any(|m| {
            !(1..=i32::MAX as u32).contains(&m.count)
                || m.unit.is_empty()
                || m.unit.len() > 24
                || !m
                    .unit
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        })
    {
        return Err(tr!("请选择 1～6 种成员类型，数量须为 1～2147483647。"));
    }
    spec.members = state
        .members
        .iter()
        .map(|m| (m.count, m.unit.clone()))
        .collect();
    if state.reuse_script {
        spec.script = Some(
            local_definition(doc, Kind::Script, &state.script)
                .ok_or_else(|| tr!("请主动选择地图中已有完整定义的脚本。"))?,
        );
    } else if !(new_waypoint.is_some() && spec.waypoint == 0)
        && schema::parameter_error(doc, ParameterKind::Waypoint { letters: false }, "0").is_some()
    {
        return Err(tr!(
            "默认脚本需要航点 0（A）；请先创建该航点，或复用已有脚本。"
        ));
    }
    Ok(WizardResult { spec, new_waypoint })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ra2_map_document::document::Target;

    fn ready() -> Wizard {
        Wizard {
            name: "Arrival".into(),
            owner: "Neutral".into(),
            waypoint: "0".into(),
            members: vec![Member {
                unit: "E1".into(),
                count: 3,
            }],
            ..Default::default()
        }
    }

    #[test]
    fn empty_map_plans_new_waypoint_without_writing_and_skips_used_ids() {
        let mut doc = ra2_map_document::test_support::document();
        let record = doc
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints")
            .unwrap()
            .0;
        doc.set(Target::Record(record), None).unwrap();
        let bytes = doc.snapshot().bytes().unwrap();
        let revision = doc.edit_revision();
        let mut state = ready();
        state.create_waypoint = true;
        assert!(build_result(&doc, &state).is_err());
        state.waypoint_cell = Some([2, 2]);
        let result = build_result(&doc, &state).unwrap();
        assert_eq!(result.spec.waypoint, 0);
        assert_eq!(result.new_waypoint, Some([2, 2]));
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        assert_eq!(doc.edit_revision(), revision);
        doc.waypoint(0, [2, 2]).unwrap();
        doc.waypoint(2, [2, 2]).unwrap();
        assert_eq!(build_result(&doc, &state).unwrap().spec.waypoint, 1);
        state.waypoint_cell = Some([u16::MAX, u16::MAX]);
        assert!(build_result(&doc, &state).is_err());
    }

    #[test]
    fn empty_map_plan_creates_dependencies_and_waypoint_in_one_undo() {
        let mut doc = ra2_map_document::test_support::document();
        let record = doc
            .record_iter()
            .find(|(_, r)| r.section == "Waypoints")
            .unwrap()
            .0;
        doc.set(Target::Record(record), None).unwrap();
        doc.commit("empty waypoints");
        let bytes = doc.snapshot().bytes().unwrap();
        let mut state = ready();
        state.create_waypoint = true;
        state.waypoint_cell = Some([2, 2]);
        let result = build_result(&doc, &state).unwrap();
        let trigger = doc
            .atomic(|doc| {
                if let Some(at) = result.new_waypoint {
                    doc.waypoint(result.spec.waypoint, at)?;
                }
                authoring::create_reinforcement(doc, &result.spec)
            })
            .unwrap();
        assert!(mission::ids(&doc, Kind::Trigger).contains(&trigger));
        assert!(!mission::ids(&doc, Kind::Team).is_empty());
        assert!(!mission::ids(&doc, Kind::Script).is_empty());
        assert!(!mission::ids(&doc, Kind::TaskForce).is_empty());
        assert!(
            schema::parameter_error(&doc, ParameterKind::Waypoint { letters: false }, "0")
                .is_none()
        );
        doc.commit("reinforcement");
        doc.undo();
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    }

    #[test]
    fn existing_team_requires_explicit_selection_and_uses_its_actual_waypoint() {
        let mut doc = ra2_map_document::test_support::document();
        doc.set_ini("TeamTypes", "0", Some(b"TEAM".to_vec()))
            .unwrap();
        doc.set_ini("TEAM", "Name", Some(b"Existing".to_vec()))
            .unwrap();
        doc.set_ini("TEAM", "Waypoint", Some(b"B".to_vec()))
            .unwrap();
        doc.waypoint(1, [2, 2]).unwrap();
        let mut state = ready();
        state.mode = Mode::Existing;
        state.create_waypoint = true;
        state.waypoint_cell = Some([2, 2]);
        assert!(build_result(&doc, &state).is_err());
        state.team = "TEAM".into();
        let bytes = doc.snapshot().bytes().unwrap();
        let result = build_result(&doc, &state).unwrap();
        assert_eq!(result.spec.team.as_deref(), Some("TEAM"));
        assert_eq!(result.spec.waypoint, 1);
        assert_eq!(result.new_waypoint, None);
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        doc.set_ini("TEAM", "Waypoint", Some(b"C".to_vec()))
            .unwrap();
        assert!(build_result(&doc, &state).is_err());
    }

    #[test]
    fn validation_checks_names_time_members_and_selected_script() {
        let doc = ra2_map_document::test_support::document();
        assert!(build_result(&doc, &ready()).is_ok());
        for name in ["", " ", "bad,name", "bad;name", "bad\nname"] {
            let mut state = ready();
            state.name = name.into();
            assert!(build_result(&doc, &state).is_err());
        }
        let mut state = ready();
        state.seconds = u32::MAX;
        assert!(build_result(&doc, &state).is_err());
        let mut state = ready();
        state.members[0].count = 0;
        assert!(build_result(&doc, &state).is_err());
        let mut state = ready();
        state.members[0].unit = "E1,extra".into();
        assert!(build_result(&doc, &state).is_err());
        let mut state = ready();
        state.reuse_script = true;
        assert!(build_result(&doc, &state).is_err());
    }
}
