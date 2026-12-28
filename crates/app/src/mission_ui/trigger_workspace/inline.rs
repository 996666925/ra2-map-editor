//! Create a referenced definition without losing the originating field.
use super::*;
use mission::inline::{NewDefinition, Slot};

pub(super) struct Dialog {
    pub slot: Slot,
    pub spec: NewDefinition,
    document: (u64, u64),
    pub error: String,
    pub edit_after: bool,
}
impl Dialog {
    pub fn new(doc: &MapDocument, slot: Slot, kind: Kind) -> Self {
        let owner = if slot.source_kind == Kind::Trigger {
            mission::csv(&doc.ini_text("Triggers", &slot.source_id))
                .first()
                .cloned()
        } else {
            Some(doc.ini_text(&slot.source_id, "House"))
        }
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Neutral".into());
        let waypoint = doc
            .record_iter()
            .filter(|(_, r)| r.section == "Waypoints")
            .filter_map(|(_, r)| r.key.parse::<u32>().ok())
            .min()
            .unwrap_or(0);
        let trigger = (slot.source_kind == Kind::Trigger).then(|| slot.source_id.clone());
        Self {
            slot,
            spec: NewDefinition {
                kind,
                name: tr!(triggers.new_kind, kind = crate::i18n::text(kind.label())),
                owner,
                script: None,
                task_force: None,
                member_type: String::new(),
                member_count: 1,
                waypoint,
                trigger,
            },
            document: (doc.id, doc.state_id),
            error: String::new(),
            edit_after: false,
        }
    }
}
pub(super) fn supported(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Team | Kind::Script | Kind::TaskForce | Kind::Variable | Kind::Trigger | Kind::Tag
    )
}
pub(super) enum Response {
    Cancel,
    Create,
}
pub(super) fn show(
    ctx: &egui::Context,
    doc: &MapDocument,
    scene: &MapScene,
    state: &mut Dialog,
) -> Option<Response> {
    let mut open = true;
    let mut response = None;
    crate::ui_theme::window(
        ctx,
        tr!(triggers.create_related_definition),
        "new-linked-definition",
        egui::vec2(530., 580.),
    )
    .open(&mut open)
    .show(ctx, |ui| {
        control_spacing(ui);
        let current = state.document == (doc.id, doc.state_id);
        ui.label(format!(
            "{} · {}",
            crate::i18n::text(state.spec.kind.label()),
            state.slot.source_id
        ));
        ui.small(tr!(triggers.assigns_new_definition_original_parameter));
        if !current {
            ui.colored_label(
                crate::ui_theme::WARNING,
                tr!(triggers.map_changed_cancel_reopen_dialog),
            );
        }
        egui::ScrollArea::vertical()
            .max_height((ui.available_height() - 108.).max(110.))
            .show(ui, |ui| {
                ui.label(tr!(common.name));
                ui.text_edit_singleline(&mut state.spec.name)
                    .accessible_name(tr!(triggers.related_definition_name));
                if matches!(state.spec.kind, Kind::Team | Kind::Trigger) {
                    let mut owners =
                        choices::references(ctx, Kind::House, doc, &scene.mission_definitions)
                            .as_ref()
                            .clone();
                    for owner in ["Neutral", "Special"] {
                        if !owners.iter().any(|(id, _)| id == owner) {
                            owners.push((owner.into(), owner.into()));
                        }
                    }
                    pick(
                        ui,
                        "linked-owner",
                        tr!(common.house),
                        &mut state.spec.owner,
                        &owners,
                    );
                }
                if state.spec.kind == Kind::Team {
                    optional_reference(ui, doc, scene, Kind::Script, &mut state.spec.script);
                    optional_reference(ui, doc, scene, Kind::TaskForce, &mut state.spec.task_force);
                }
                if state.spec.kind == Kind::Script || state.spec.kind == Kind::Team {
                    let waypoints = choices::get(
                        ctx,
                        mission::schema::ParameterKind::Waypoint { letters: false },
                        doc,
                        scene,
                    );
                    let mut value = state.spec.waypoint.to_string();
                    pick(
                        ui,
                        "linked-waypoint",
                        tr!(common.starting_waypoint),
                        &mut value,
                        &waypoints,
                    );
                    if let Ok(n) = value.parse() {
                        state.spec.waypoint = n;
                    }
                    if state.spec.kind == Kind::Script || state.spec.script.is_none() {
                        ui.small(tr!(triggers.new_script_moves_selected_waypoint_edit));
                    }
                }
                if state.spec.kind == Kind::TaskForce
                    || state.spec.kind == Kind::Team && state.spec.task_force.is_none()
                {
                    let types = choices::get(
                        ctx,
                        mission::schema::ParameterKind::Type("Foot"),
                        doc,
                        scene,
                    );
                    pick(
                        ui,
                        "linked-unit",
                        tr!(common.member_type),
                        &mut state.spec.member_type,
                        &types,
                    );
                    ui.horizontal(|ui| {
                        ui.label(tr!(common.count));
                        ui.add(egui::DragValue::new(&mut state.spec.member_count).range(1..=1000))
                            .accessible_name(tr!(triggers.member_count));
                    });
                }
                if state.spec.kind == Kind::Tag {
                    let options =
                        choices::references(ctx, Kind::Trigger, doc, &scene.mission_definitions);
                    let value = state.spec.trigger.get_or_insert_with(String::new);
                    pick(ui, "linked-trigger", tr!(triggers.trigger), value, &options);
                }
                if state.spec.kind == Kind::Trigger {
                    ui.small(tr!(triggers.creates_empty_trigger_without_adding_victory));
                }
                if !state.error.is_empty() {
                    ui.colored_label(crate::ui_theme::ERROR, &state.error);
                }
            });
        ui.separator();
        crate::ui_theme::check(
            ui,
            &mut state.edit_after,
            tr!(triggers.open_detailed_editor_after_creation),
        );
        ui.small(tr!(triggers.go_back_returns_original_trigger_instruction));
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(current, egui::Button::new(tr!(triggers.create_and_assign)))
                .clicked()
            {
                let needs_member = state.spec.kind == Kind::TaskForce
                    || state.spec.kind == Kind::Team && state.spec.task_force.is_none();
                let valid_member = !needs_member
                    || scene.catalog.object_types.iter().any(|(section, ids)| {
                        matches!(section.as_str(), "Infantry" | "Units" | "Aircraft")
                            && ids
                                .iter()
                                .any(|id| id.eq_ignore_ascii_case(&state.spec.member_type))
                    });
                if valid_member {
                    response = Some(Response::Create);
                } else {
                    state.error = tr!(triggers.choose_member_type_current_rules_catalog).into();
                }
            }
            if ui.button(tr!(common.cancel)).clicked() {
                response = Some(Response::Cancel);
            }
        });
    });
    if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        response = Some(Response::Cancel);
    }
    response
}
fn optional_reference(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    scene: &MapScene,
    kind: Kind,
    value: &mut Option<String>,
) {
    ui.push_id(kind.label(), |ui| {
        let mut create = value.is_none();
        let label = tr!(
            triggers.also_create_kind,
            kind = crate::i18n::text(kind.label())
        );
        if crate::ui_theme::check(ui, &mut create, label).changed() {
            *value = if create { None } else { Some(String::new()) };
        }
        if let Some(value) = value {
            let options = choices::references(ui.ctx(), kind, doc, &scene.mission_definitions);
            let local: Vec<_> = options
                .iter()
                .filter(|(id, _)| mission::ids(doc, kind).contains(id))
                .cloned()
                .collect();
            pick(
                ui,
                "reuse-linked",
                crate::i18n::text(kind.label()),
                value,
                &local,
            );
        }
    });
}
fn pick(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    value: &mut String,
    options: &[(String, String)],
) {
    ui.label(label);
    egui::ComboBox::from_id_salt(id)
        .width(ui.available_width().min(450.))
        .selected_text(
            options
                .iter()
                .find(|(id, _)| id == value)
                .map(|(_, label)| label.as_str())
                .unwrap_or(tr!(common.choose)),
        )
        .show_ui(ui, |ui| {
            crate::mission_ui::picker_spacing(ui);
            let key = ui.scope_id().with("search");
            let mut search = ui.data_mut(|d| d.get_temp::<String>(key).unwrap_or_default());
            ui.text_edit_singleline(&mut search)
                .accessible_name(format!("{}{}", tr!(common.search), label));
            let query = search.to_lowercase();
            for (id, label) in options
                .iter()
                .filter(|(id, label)| format!("{id} {label}").to_lowercase().contains(&query))
            {
                ui.selectable_value(value, id.clone(), label)
                    .on_hover_text(label);
            }
            ui.data_mut(|d| d.insert_temp(key, search));
        })
        .response
        .accessible_name(label);
}
