use super::*;
use crate::i18n::tr;
use mission::schema::{self, ParameterKind as P};

#[derive(Clone)]
pub(super) struct Pick {
    pub key: String,
    pub row: Option<usize>,
    pub index: usize,
    pub kind: P,
}

/// Raw text remains available for extensions and unlisted operands.
pub(super) fn parameter(
    ui: &mut egui::Ui,
    p: schema::Parameter,
    value: &mut String,
    doc: &ra2_map_document::document::MapDocument,
    scene: &MapScene,
) -> bool {
    let mut pick = false;
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(crate::i18n::text(p.label));
        if let P::Integer { min, max, unit, .. } = p.kind {
            label.on_hover_text(format!("{min}–{max} {}", crate::i18n::text(unit)));
        }
        let choices = choices::get(ui.ctx(), p.kind, doc, scene);
        let mut resource_choices = None;
        match p.kind {
            P::Integer { unit, .. } => {
                ui.small(
                    if unit == crate::i18n::source!(mission.seconds_15_logic_frames_s) {
                        tr!(common.seconds)
                    } else {
                        crate::i18n::text(unit)
                    },
                );
            }
            P::Waypoint { .. } => {
                pick = ui.button(tr!(mission.pick_map)).clicked();
            }
            P::Type(_) => {
                pick = ui.button(tr!(mission.pick_object_map)).clicked();
            }
            P::Reference(_) | P::Country => {}
            P::Csf | P::Sound | P::Eva | P::Theme => {
                let key = match p.kind {
                    P::Csf => "Csf",
                    P::Sound => "Sound",
                    P::Eva => "Eva",
                    _ => "Theme",
                };
                if let Some(items) = scene.mission_resources.choices.get(key) {
                    resource_choices = Some(items.as_slice());
                }
            }
            P::Cell128 => {
                pick = ui.button(tr!(mission.pick_cell_map)).clicked();
            }
        }
        let choices = resource_choices.unwrap_or(choices.as_slice());
        crate::completion::reference(
            ui,
            ui.make_persistent_id(("parameter", p.index)),
            value,
            choices,
            crate::i18n::text(p.label),
            155.,
        );
        if !choices.is_empty() {
            egui::ComboBox::from_id_salt(p.index)
                .selected_text(tr!(common.choose))
                .width(90.)
                .height(220.)
                .show_ui(ui, |ui| {
                    crate::mission_ui::picker_spacing(ui);
                    // Persistent egui field, separate per operand, keeps large CSF
                    // catalogs searchable without attaching state to document data.
                    let id = ui.scope_id().with("filter");
                    let mut filter = ui.data_mut(|d| d.get_temp::<String>(id).unwrap_or_default());
                    ui.add(
                        egui::TextEdit::singleline(&mut filter)
                            .hint_text(tr!(common.search_name_id))
                            .desired_width(f32::INFINITY),
                    )
                    .accessible_name(tr!(common.search_field, arg0 = crate::i18n::text(p.label)));
                    let lower = filter.to_lowercase();
                    for (token, label) in choices
                        .iter()
                        .filter(|(_, label)| label.to_lowercase().contains(&lower))
                        .take(250)
                    {
                        ui.selectable_value(value, token.clone(), label)
                            .on_hover_text(label);
                    }
                    ui.data_mut(|d| d.insert_temp(id, filter));
                })
                .response
                .accessible_name(crate::i18n::text(p.label));
        }
    });
    if let P::Type(section) = p.kind {
        let valid = scene.catalog.object_types.iter().any(|(key, ids)| {
            (section.is_empty()
                || section == key
                || section == "Foot" && matches!(key.as_str(), "Infantry" | "Units" | "Aircraft"))
                && ids.iter().any(|id| id.eq_ignore_ascii_case(value))
        });
        if !valid {
            ui.colored_label(
                egui::Color32::YELLOW,
                tr!(mission.type_not_found_current_rules_raw),
            );
        }
    }
    if let Some(error) = schema::parameter_error(doc, p.kind, value) {
        ui.colored_label(egui::Color32::LIGHT_RED, error);
    }
    pick
}

pub(super) fn slots(
    ui: &mut egui::Ui,
    kind: Kind,
    draft: &mut BTreeMap<String, String>,
    doc: &ra2_map_document::document::MapDocument,
    scene: &MapScene,
    pick: &mut Option<Pick>,
    message: &mut String,
) {
    use schema::scripts::{self, Edit};
    let script = kind == Kind::Script;
    let mut keys: Vec<_> = draft
        .keys()
        .filter_map(|k| k.parse::<usize>().ok().map(|i| (i, k.clone())))
        .collect();
    keys.sort();
    let mut edit = None;
    for (index, key) in keys {
        ui.push_id(&key, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(format!("{}", index + 1));
                if ui.button(tr!(mission.insert)).clicked() {
                    edit = Some(Edit::Insert(index));
                }
                if ui.button(tr!(common.copy)).clicked() {
                    edit = Some(Edit::Copy(index));
                }
                if ui
                    .add(
                        egui::Button::new("↑").min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    edit = Some(Edit::Move(index, index.saturating_sub(1)));
                }
                if ui
                    .add(
                        egui::Button::new("↓").min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                    )
                    .clicked()
                {
                    edit = Some(Edit::Move(index, index + 1));
                }
                if ui.button(tr!(common.delete)).clicked() {
                    edit = Some(Edit::Remove(index));
                }
            });
            let value = draft.get_mut(&key).unwrap();
            let before = value.clone();
            let mut fields = mission::csv(value);
            if fields.len() == 2 {
                if script {
                    egui::ComboBox::from_id_salt("opcode")
                        .selected_text(
                            scripts::opcode(fields[0].parse().unwrap_or(-1)).map_or_else(
                                || tr!(mission.raw_action, arg0 = fields[0]),
                                |s| format!("{} {}", s.id, crate::i18n::text(s.name)),
                            ),
                        )
                        .show_ui(ui, |ui| {
                            crate::mission_ui::picker_spacing(ui);
                            for spec in scripts::opcodes() {
                                if ui
                                    .selectable_label(
                                        fields[0] == spec.id.to_string(),
                                        format!("{} {}", spec.id, crate::i18n::text(spec.name)),
                                    )
                                    .clicked()
                                {
                                    fields = vec![spec.id.to_string(), "0".into()];
                                }
                            }
                        });
                    if let Some(spec) = scripts::opcode(fields[0].parse().unwrap_or(-1)) {
                        ui.small(crate::i18n::text(spec.hint));
                        for p in spec.parameters {
                            if parameter(ui, *p, &mut fields[p.index], doc, scene) {
                                *pick = Some(Pick {
                                    key: key.clone(),
                                    row: None,
                                    index: p.index,
                                    kind: p.kind,
                                });
                            }
                        }
                    }
                } else {
                    let mut count = fields[0].parse::<i32>().unwrap_or(1);
                    ui.horizontal(|ui| {
                        ui.label(tr!(common.count));
                        if crate::form_edit::number(
                            ui,
                            egui::DragValue::new(&mut count).range(1..=i32::MAX),
                            tr!(common.count),
                        )
                        .changed()
                        {
                            fields[0] = count.to_string();
                        }
                    });
                    let p = schema::Parameter {
                        index: 1,
                        label: tr!(common.member_type),
                        kind: P::Type("Foot"),
                    };
                    if parameter(ui, p, &mut fields[1], doc, scene) {
                        *pick = Some(Pick {
                            key: key.clone(),
                            row: None,
                            index: 1,
                            kind: p.kind,
                        });
                    }
                }
                if fields != mission::csv(&before) {
                    *value = fields.join(",");
                }
            }
            egui::CollapsingHeader::new(tr!(mission.raw_row))
                .id_salt("mission-raw-row")
                .show(ui, |ui| {
                    ui.text_edit_singleline(value)
                        .accessible_name(tr!(mission.raw_row));
                });
            ui.separator();
        });
    }
    let len = draft.keys().filter(|k| k.parse::<usize>().is_ok()).count();
    if ui
        .add_enabled(
            len < if script { 50 } else { 6 },
            egui::Button::new(tr!(mission.list_row)),
        )
        .clicked()
    {
        edit = Some(Edit::Insert(len));
    }
    if let Some(edit) = edit
        && let Err(error) = scripts::edit(draft, script, edit)
    {
        *message = format!("{error:#}");
    }
}
