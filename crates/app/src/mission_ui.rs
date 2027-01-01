//! Completed mission edits use the document's shared history automatically.
use crate::i18n::tr;
use crate::{editing::Editor, map::MapScene};
use eframe::egui;
use ra2_map_document::{
    document::{Cell, Value},
    mission::{self, Kind},
};
use std::collections::BTreeMap;
use std::sync::Arc;

mod ai_forms;
#[cfg(feature = "smoke-test")]
mod authoring_smoke;
pub(crate) mod choices;
mod forms;
mod trigger_workspace;

// Mission controls share a comfortably clickable height, including secondary
// actions and icon-only buttons. Keep this local rather than enlarging map UI.
const CONTROL_HEIGHT: f32 = 25.;
fn control_spacing(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size = egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT);
    ui.spacing_mut().button_padding = egui::vec2(6., 3.);
}

// Popups get a separate egui style: reapply comfortable hit targets and constrain
// long definition names to the viewport instead of letting menus grow off screen.
fn picker_spacing(ui: &mut egui::Ui) {
    control_spacing(ui);
    ui.set_max_width((ui.ctx().content_rect().width() - 32.).max(160.));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
}

fn mission_status(ui: &mut egui::Ui, message: &str) {
    // Keep the toolbar geometry stable when an edit publishes a status message:
    // inserting a new row could otherwise move a button between press and release.
    ui.add_sized(
        [
            // Reserve a pixel for text rounding so a long status cannot widen the window.
            (ui.available_rect_before_wrap().width().floor() - 1.).max(1.),
            CONTROL_HEIGHT,
        ],
        egui::Label::new(message).truncate(),
    )
    .on_hover_text(message);
}

#[derive(Default)]
struct AuditCache {
    key: Option<(u64, u64, crate::i18n::Language)>,
    definitions: Option<Arc<mission::ExternalDefinitions>>,
    report: Arc<AuditReport>,
}
#[derive(Default)]
struct AuditReport {
    references: Vec<mission::Reference>,
    diagnostics: Vec<mission::Diagnostic>,
}
impl AuditCache {
    fn get(
        &mut self,
        doc: &ra2_map_document::document::MapDocument,
        definitions: &Arc<mission::ExternalDefinitions>,
    ) -> Arc<AuditReport> {
        let key = (doc.id, doc.state_id, crate::i18n::selected_language());
        if self.key != Some(key)
            || self
                .definitions
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, definitions))
        {
            self.report = Arc::new(AuditReport {
                references: mission::references(doc),
                diagnostics: mission::diagnostics(doc, Some(definitions)),
            });
            self.key = Some(key);
            self.definitions = Some(definitions.clone());
        }
        self.report.clone()
    }
}

#[derive(Default)]
pub(crate) struct MissionUi {
    pub(crate) campaign: crate::campaign_ui::CampaignUi,
    pub(crate) base: crate::base_nodes_ui::BaseNodesUi,
    pub open: bool,
    kind: Kind,
    selected: String,
    document: u64,
    state: u64,
    original: BTreeMap<String, Vec<u8>>,
    draft: BTreeMap<String, String>,
    new_id: String,
    new_key: String,
    filter: String,
    message: String,
    audit: AuditCache,
    field_target: Option<String>,
    pick: Option<forms::Pick>,
    rename_id: String,
    clone_dependencies: bool,
    completion: crate::form_edit::EditCompletion,
    edit_error: String,
    trigger: trigger_workspace::TriggerWorkspace,
    classic_layout: bool,
}
impl MissionUi {
    fn mission_tools(&mut self, ui: &mut egui::Ui, editor: &mut Editor, scene: &MapScene) {
        if ui
            .add_enabled(
                !editor.gesture_active() && !self.dirty(),
                egui::Button::new(tr!(mission.add_minimal_mission_example)),
            )
            .on_hover_text(tr!(mission.makes_map_single_player_mission_adds))
            .clicked()
        {
            match editor.edit_document(
                scene,
                crate::i18n::source!(mission.create_minimal_mission_example),
                mission::seed,
            ) {
                Ok(id) => {
                    self.kind = Kind::Trigger;
                    self.selected = id;
                    self.message = tr!(mission.added_elapsed_time_team_reinforcements_set).into();
                    self.load(editor);
                }
                Err(e) => self.message = format!("{e:#}"),
            }
        }
        if ui
            .add_enabled(
                !self.dirty() && !editor.gesture_active(),
                egui::Button::new(tr!(common.undo)),
            )
            .clicked()
        {
            editor.history(false, scene);
            self.load(editor);
        }
        if ui
            .add_enabled(
                !self.dirty() && !editor.gesture_active(),
                egui::Button::new(tr!(common.redo)),
            )
            .clicked()
        {
            editor.history(true, scene);
            self.load(editor);
        }
        if ui.button(tr!(mission.playtest_mission)).clicked() {
            editor.play_options.mission = true;
            self.message = tr!(mission.single_player_playtest_selected_close_window).into();
        }
        if ui
            .add_enabled(
                !self.dirty(),
                egui::Button::new(tr!(mission.campaign_publishing)),
            )
            .clicked()
        {
            self.campaign.open = true;
        }
    }
    pub(crate) fn has_draft(&self) -> bool {
        self.dirty() || self.extra_draft()
    }
    pub(crate) fn allow_leave(&mut self) -> bool {
        if !self.campaign.allow_leave() {
            return false;
        }
        if !self.has_draft() {
            return true;
        }
        self.open = true;
        self.message = tr!(mission.mission_input_incomplete_invalid_finish).into();
        false
    }
    pub(crate) fn navigate(&mut self, editor: &Editor, kind: Kind, id: String) {
        if self.has_draft() {
            self.message = tr!(map.finish_cancel_mission_input_first).into();
            self.open = true;
            return;
        }
        if self.kind != kind || !mission::same_id(kind, &self.selected, &id) {
            self.remember_location();
        }
        self.open = true;
        self.kind = kind;
        self.selected = id;
        self.message.clear();
        self.load(editor);
    }

    #[cfg(feature = "smoke-test")]
    pub(crate) fn select_trigger(&mut self, editor: &Editor, id: String) {
        self.navigate(editor, Kind::Trigger, id);
    }

    fn load(&mut self, editor: &Editor) {
        let Some(doc) = editor.document() else { return };
        self.reset_logic_selection(doc.id);
        self.document = doc.id;
        self.state = doc.state_id;
        self.original = self.read_fields(doc);
        self.draft = self
            .original
            .iter()
            .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
            .collect();
        self.new_id = mission::next_id(doc, self.kind);
        self.field_target = None;
        self.pick = None;
        self.rename_id = mission::next_id(doc, self.kind);
        self.completion = Default::default();
        self.edit_error.clear();
        self.trigger.binding = None;
        self.trigger.deleting = false;
        self.trigger.invalid_name = None;
    }
    pub(crate) fn finish_edit(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edit_inner(ctx, editor, scene, false);
    }
    pub(crate) fn finish_for_save(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edit_inner(ctx, editor, scene, true);
        self.finish_extra(ctx, editor, scene, true);
    }
    fn finish_edit_inner(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        save: bool,
    ) {
        if self.dirty()
            && !editor.gesture_active()
            && self.pick.is_none()
            && self.trigger.binding.is_none()
            && (save
                || !self.open
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            match self.apply_edit(editor, scene) {
                Ok(()) => self.edit_error.clear(),
                Err(error) => {
                    self.edit_error = tr!(common.not_applied_error, error = format!("{:#}", error));
                    self.open = true;
                }
            }
        }
        self.completion.observe(ctx);
    }

    fn apply_edit(&mut self, editor: &mut Editor, scene: &MapScene) -> anyhow::Result<()> {
        let doc = editor
            .document()
            .ok_or_else(|| anyhow::anyhow!(tr!(common.no_map)))?;
        anyhow::ensure!(
            self.document == doc.id && self.state == doc.state_id,
            tr!(mission.document_changed_cancel_input_edit_again)
        );
        anyhow::ensure!(
            self.trigger.invalid_name.is_none(),
            tr!(mission.trigger_name_required_cannot_contain_commas)
        );
        let mut changes = draft_changes(&self.original, &self.draft);
        self.preserve_trigger_snippet_bytes(&mut changes);
        // A newly added empty field is only a UI placeholder. Keep it visible
        // until the user fills it, even if another field commits first.
        let placeholders: Vec<_> = self
            .draft
            .iter()
            .filter(|(key, value)| value.is_empty() && !self.original.contains_key(*key))
            .map(|(key, _)| (key.clone(), String::new()))
            .collect();
        editor.edit_document(
            scene,
            crate::i18n::source!(mission.change_mission_fields),
            |doc| {
                let ordinary: Vec<_> = changes
                    .iter()
                    .filter(|(key, _)| self.kind != Kind::Trigger || !key.starts_with("Tags/"))
                    .cloned()
                    .collect();
                mission::write_fields(doc, self.kind, &self.selected, &ordinary)?;
                for (key, value) in &changes {
                    if self.kind == Kind::Trigger
                        && let Some(tag) = key.strip_prefix("Tags/")
                    {
                        doc.set_ini("Tags", tag, Some(value.clone()))?;
                    }
                }
                Ok(())
            },
        )?;
        // Keep UI-only IDs, filters and list state while refreshing the baseline.
        let doc = editor.document().unwrap();
        self.state = doc.state_id;
        self.original = self.read_fields(doc);
        self.draft = self
            .original
            .iter()
            .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
            .chain(placeholders)
            .collect();
        self.message = tr!(mission.changes_applied_automatically_undo_save).into();
        Ok(())
    }
    fn dirty(&self) -> bool {
        self.trigger.invalid_name.is_some()
            || self.original.keys().any(|k| !self.draft.contains_key(k))
            || self.draft.iter().any(|(k, v)| {
                self.original
                    .get(k)
                    .map_or(!v.is_empty(), |b| String::from_utf8_lossy(b) != v.as_str())
            })
    }
    pub(crate) fn picking(&self) -> bool {
        self.open && (self.pick.is_some() || self.trigger.binding.is_some() || self.base.active)
    }
    pub(crate) fn pick_canvas(&mut self, editor: &Editor, at: Cell, marker: Option<u64>) {
        let Some(pick) = self.pick.clone() else {
            return;
        };
        let Some(doc) = editor.document() else { return };
        if (doc.id, doc.state_id) != (self.document, self.state) {
            self.message = tr!(mission.document_changed_reload_before_picking).into();
            self.pick = None;
            return;
        }
        // A badge or sprite can extend over an unrelated cell. A cross-layer
        // pick may resolve only a unique target at the hit record's own cell.
        let pick_record = |waypoint: bool| {
            if !editor.layers[if waypoint { 2 } else { 1 }] {
                return None;
            }
            let cell = if let Some(id) = marker {
                let record = doc.record(id)?;
                if (record.section == "Waypoints") == waypoint {
                    return Some(record);
                }
                record.cell()?
            } else {
                at
            };
            let mut candidates = editor
                .marker_geometry()
                .iter()
                .filter(|m| m.waypoint == waypoint && m.cell == cell);
            let candidate = candidates.next()?;
            if candidates.next().is_some() {
                return None;
            }
            doc.record(candidate.id)
        };
        let result = (|| -> anyhow::Result<String> {
            match pick.kind {
                mission::schema::ParameterKind::Waypoint { letters } => {
                    let r = pick_record(true).ok_or_else(|| {
                        anyhow::anyhow!(tr!(mission.click_unambiguous_waypoint_waypoint_marker))
                    })?;
                    Ok(if letters {
                        mission::schema::waypoint_token(r.key.parse()?)?
                    } else {
                        r.key.clone()
                    })
                }
                mission::schema::ParameterKind::Type(section) => {
                    let r = pick_record(false).ok_or_else(|| {
                        anyhow::anyhow!(tr!(mission.click_unambiguous_object_object_marker))
                    })?;
                    anyhow::ensure!(
                        section != "Foot"
                            || matches!(r.section.as_str(), "Infantry" | "Units" | "Aircraft"),
                        tr!(mission.task_force_members_infantry_vehicles)
                    );
                    Ok(r.type_id())
                }
                mission::schema::ParameterKind::Cell128 => {
                    anyhow::ensure!(at[0] < 128, tr!(mission.legacy_cell_parameter_x_less_than));
                    Ok((u32::from(at[1]) * 128 + u32::from(at[0])).to_string())
                }
                _ => anyhow::bail!(tr!(mission.parameter_cannot_picked_canvas)),
            }
        })();
        match result {
            Ok(token) => {
                if let Some(value) = self.draft.get_mut(&pick.key) {
                    if let Some(i) = pick.row {
                        if let Ok(mut rows) = mission::decode_list(value, pick.key == "Events")
                            && let Some(field) = rows.get_mut(i).and_then(|r| r.get_mut(pick.index))
                        {
                            *field = token;
                            *value = mission::encode_list(&rows);
                        }
                    } else if pick.key == "Waypoint" {
                        *value = token;
                    } else {
                        let mut fields = mission::csv(value);
                        if let Some(f) = fields.get_mut(pick.index) {
                            *f = token;
                            *value = fields.join(",");
                        }
                    }
                }
                self.pick = None;
                self.message = tr!(mission.parameter_selected_applies_automatically).into();
            }
            Err(e) => self.message = format!("{e:#}"),
        }
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
        directory: &std::path::Path,
    ) -> Option<Cell> {
        if editor.document().is_some_and(|doc| self.document == doc.id) {
            self.finish_edit(ctx, editor, scene);
            self.finish_extra(ctx, editor, scene, false);
        }
        self.campaign.show(ctx, editor, directory);
        if !self.open {
            return None;
        }
        let Some(doc) = editor.document() else {
            self.open = false;
            return None;
        };
        if self.document != doc.id {
            self.base.stop();
            self.trigger = Default::default();
            self.kind = Kind::Trigger;
            self.selected = mission::ids(doc, Kind::Trigger)
                .first()
                .cloned()
                .unwrap_or_default();
            self.load(editor);
        }
        if self.state != doc.state_id && !self.dirty() {
            self.load(editor);
        }
        self.show_inline_creation(ctx, editor, scene);
        if self.base.active {
            self.base.panel(ctx, editor, scene);
            return None;
        }
        if self.trigger.binding.is_some() {
            self.show_binding_pick(ctx);
            return None;
        }
        if self.pick.is_some() {
            crate::ui_theme::window(
                ctx,
                tr!(mission.pick_mission_parameter),
                "mission-pick",
                egui::vec2(460., 180.),
            )
            .show(ctx, |ui| {
                control_spacing(ui);
                ui.label(tr!(mission.click_waypoint_marker_object_target_cell));
                if ui.button(tr!(mission.cancel_picking)).clicked()
                    || ctx.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.pick = None;
                }
            });
            return None;
        }
        let mut open = true;
        let mut jump = None;
        crate::ui_theme::window(
            ctx,
            tr!(common.mission_editor),
            "mission-authoring",
            egui::vec2(1180., 800.),
        )
        .open(&mut open)
        .resizable(true)
        .show(ctx, |ui| {
            control_spacing(ui);
            if self.inline_creation_open() || self.extra_draft() {
                ui.disable();
            }
            let compact_navigation = ui.available_width() < 700.;
            ui.spacing_mut().item_spacing.x = 3.;
            let mut requested_kind = None;
            if compact_navigation {
                ui.horizontal_wrapped(|ui| {
                    ui.menu_button(crate::i18n::text(self.kind.label()), |ui| {
                        control_spacing(ui);
                        for kind in Kind::ALL {
                            if ui
                                .add_enabled(
                                    !self.dirty(),
                                    crate::ui_theme::workspace_tab(
                                        crate::i18n::text(kind.label()),
                                        self.kind == kind,
                                    ),
                                )
                                .clicked()
                            {
                                requested_kind = Some(kind);
                                ui.close();
                            }
                        }
                    })
                    .response
                    .accessible_name(tr!(mission.mission_category));
                    self.classic_button(ui);
                    if ui
                        .add_enabled(self.can_go_back(), egui::Button::new(tr!(mission.go_back)))
                        .clicked()
                    {
                        self.back(editor, scene);
                    }
                    ui.menu_button(tr!(mission.mission_tools), |ui| {
                        self.mission_tools(ui, editor, scene);
                    });
                    mission_status(ui, &self.message);
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    for kind in Kind::ALL {
                        if ui
                            .add_enabled(
                                !self.dirty(),
                                crate::ui_theme::workspace_tab(
                                    crate::i18n::text(kind.label()),
                                    self.kind == kind,
                                ),
                            )
                            .clicked()
                        {
                            requested_kind = Some(kind);
                        }
                    }
                });
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    self.classic_button(ui);
                    if ui
                        .add_enabled(self.can_go_back(), egui::Button::new(tr!(mission.go_back)))
                        .clicked()
                    {
                        self.back(editor, scene);
                    }
                    if ui.available_width() < 600. {
                        ui.menu_button(tr!(mission.mission_tools), |ui| {
                            self.mission_tools(ui, editor, scene);
                        });
                    } else {
                        self.mission_tools(ui, editor, scene);
                    }
                    mission_status(ui, &self.message);
                });
            }
            if let Some(kind) = requested_kind {
                self.kind = kind;
                self.selected = mission::ids(editor.document().unwrap(), kind)
                    .first()
                    .cloned()
                    .unwrap_or_default();
                self.message.clear();
                self.load(editor);
            }
            ui.separator();
            if self.kind == Kind::Trigger {
                jump = if self.classic_layout {
                    self.show_classic(ui, editor, scene)
                } else {
                    self.trigger_workspace(ui, editor, scene, cell)
                };
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("mission-body")
                .auto_shrink([false, false])
                .max_height((ui.available_height() - 45.).max(120.))
                .show(ui, |ui| {
                    if ui.available_width() < 900. {
                        egui::CollapsingHeader::new(tr!(
                            mission.records_header,
                            arg0 = self.selected
                        ))
                        .id_salt("mission-record-list")
                        .default_open(self.selected.is_empty())
                        .show(ui, |ui| self.record_list(ui, editor, scene, cell));
                        ui.separator();
                        self.record_form(ui, editor, scene, cell);
                    } else {
                        let width = (ui.available_width() * 0.25).clamp(190., 250.);
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(
                                egui::vec2(width, 0.),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| self.record_list(ui, editor, scene, cell),
                            );
                            ui.separator();
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), 0.),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| self.record_form(ui, editor, scene, cell),
                            );
                        });
                    }
                    ui.separator();
                    ui.label(tr!(mission.references_click_navigate_object_cell));
                    let report = self
                        .audit
                        .get(editor.document().unwrap(), &scene.mission_definitions);
                    let current = (self.kind, self.selected.clone());
                    for r in report
                        .references
                        .iter()
                        .filter(|r| r.from == current || r.to == current)
                    {
                        let target = if r.from == (self.kind, self.selected.clone()) {
                            &r.to
                        } else {
                            &r.from
                        };
                        let fixed = scene.mission_definitions.contains(target.0, &target.1)
                            && !mission::ids(editor.document().unwrap(), target.0)
                                .iter()
                                .any(|id| mission::same_id(target.0, id, &target.1));
                        let source = if fixed {
                            scene.mission_definitions.source.as_str()
                        } else {
                            tr!(common.map)
                        };
                        if ui
                            .add_enabled(
                                !self.dirty(),
                                egui::Link::new(format!(
                                    "{} {} / {} → {} {} · {source}",
                                    crate::i18n::text(r.from.0.label()),
                                    r.from.1,
                                    r.field_label(),
                                    crate::i18n::text(r.to.0.label()),
                                    r.to.1
                                )),
                            )
                            .clicked()
                        {
                            if r.cell.is_some() {
                                jump = r.cell;
                            } else if fixed {
                                self.message = tr!(
                                    mission.source_fixed_definitions_read_add_same,
                                    arg0 = crate::i18n::text(target.0.label()),
                                    arg1 = target.1,
                                    source = source
                                );
                            } else {
                                self.kind = target.0;
                                self.selected = mission::ids(editor.document().unwrap(), target.0)
                                    .into_iter()
                                    .find(|id| mission::same_id(target.0, id, &target.1))
                                    .unwrap_or_else(|| target.1.clone());
                                self.load(editor);
                            }
                        }
                    }
                    ui.separator();
                    egui::CollapsingHeader::new(tr!(mission.reference_capability_diagnostics))
                        .id_salt("mission-diagnostics")
                        .default_open(true)
                        .show(ui, |ui| {
                            let count = |severity| {
                                report
                                    .diagnostics
                                    .iter()
                                    .filter(|d| d.severity == severity)
                                    .count()
                            };
                            ui.label(tr!(
                                mission.errors_warnings_capability_notes,
                                arg0 = count(mission::Severity::Error),
                                arg1 = count(mission::Severity::Warning),
                                arg2 = count(mission::Severity::Capability)
                            ));
                            for diagnostic in &report.diagnostics {
                                let issue = &diagnostic.issue;
                                let color = match diagnostic.severity {
                                    mission::Severity::Error => crate::ui_theme::ERROR,
                                    mission::Severity::Warning => crate::ui_theme::WARNING,
                                    mission::Severity::Capability => crate::ui_theme::BLUE,
                                };
                                if ui
                                    .add_enabled(
                                        !self.dirty(),
                                        egui::Link::new(
                                            egui::RichText::new(tr!(
                                                mission.severity_kind_id_field_message,
                                                severity =
                                                    crate::i18n::text(diagnostic.severity.label()),
                                                kind = crate::i18n::text(issue.kind.label()),
                                                id = issue.id,
                                                field = diagnostic.field,
                                                message = issue.message
                                            ))
                                            .color(color),
                                        ),
                                    )
                                    .clicked()
                                {
                                    if issue.id.starts_with('@') {
                                        jump = issue.cell;
                                    } else {
                                        self.kind = issue.kind;
                                        self.selected = issue.id.clone();
                                        self.load(editor);
                                        self.field_target = Some(diagnostic.field.clone());
                                        if issue.cell.is_some() {
                                            jump = issue.cell;
                                        }
                                    }
                                }
                            }
                        });
                });
            if !scene.mission_resources.errors.is_empty() {
                egui::CollapsingHeader::new(tr!(mission.mission_asset_catalog_not_loaded))
                    .id_salt("mission-asset-errors")
                    .show(ui, |ui| {
                        for error in &scene.mission_resources.errors {
                            ui.small(error);
                        }
                    });
            }
            ui.small(tr!(mission.capability_notes_refer_pinned_vera20k_source));
        });
        self.finish_edit(ctx, editor, scene);
        if self.extra_draft() && !open {
            self.open = true;
        } else if !self.edit_error.is_empty() && !open {
            self.message = self.edit_error.clone();
            self.open = true;
        } else {
            self.open = open;
        }
        jump
    }
    fn record_list(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) {
        let doc = editor.document().unwrap();
        let ids = if self.kind == Kind::AiTrigger {
            scene
                .mission_definitions
                .candidates(doc, self.kind)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        } else {
            mission::ids(doc, self.kind)
        };
        crate::ui_theme::section(ui, tr!(mission.records), "");
        ui.add(
            crate::ui_theme::search(&mut self.filter, tr!(mission.find_id))
                .desired_width(f32::INFINITY),
        )
        .accessible_name(tr!(mission.find_id));
        for id in &ids {
            if !id.to_lowercase().contains(&self.filter.to_lowercase()) {
                continue;
            }
            if ui
                .add_enabled_ui(!self.dirty(), |ui| {
                    ui.add_sized(
                        [ui.available_width(), 28.],
                        egui::Button::new(id)
                            .truncate()
                            .selected(self.selected == *id),
                    )
                })
                .inner
                .on_hover_text(id)
                .clicked()
            {
                self.selected = id.clone();
                self.message.clear();
                self.load(editor);
            }
        }
        if !matches!(self.kind, Kind::Basic | Kind::Global) {
            ui.separator();
            ui.label(if self.kind == Kind::CellTag {
                tr!(mission.new_tags_use_selected_cell_coordinates)
            } else {
                tr!(mission.new_id)
            });
            ui.add(egui::TextEdit::singleline(&mut self.new_id).desired_width(f32::INFINITY));
            if ui
                .add_enabled(
                    !editor.gesture_active() && !self.dirty(),
                    egui::Button::new(tr!(common.new)),
                )
                .clicked()
            {
                let kind = self.kind;
                let new_id = self.new_id.clone();
                let result = editor.edit_document(
                    scene,
                    crate::i18n::source!(mission.new_mission_record),
                    |doc| {
                        let owner = mission::ids(doc, Kind::House)
                            .first()
                            .cloned()
                            .unwrap_or_else(|| "Americans".into());
                        mission::create(doc, kind, &new_id, &owner, cell)
                    },
                );
                match result {
                    Ok(()) => {
                        self.selected = if self.kind == Kind::CellTag {
                            mission::cell_key(editor.document().unwrap(), cell.unwrap()).unwrap()
                        } else {
                            self.new_id.clone()
                        };
                        self.message.clear();
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        }
    }
    fn record_form(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) {
        ui.style_mut().spacing.text_edit_width = ui.available_width().min(220.);

        ui.heading(format!(
            "{}  {}",
            crate::i18n::text(self.kind.label()),
            self.selected
        ));
        if self.selected.is_empty() {
            ui.label(tr!(mission.select_create_record));
            return;
        }
        if self.kind == Kind::AiTrigger
            && editor
                .document()
                .unwrap()
                .ini_value("AITriggerTypes", &self.selected)
                .is_none()
            && let Some((_, raw)) = scene
                .mission_definitions
                .ai_trigger_rows
                .iter()
                .find(|(id, _)| mission::same_id(Kind::AiTrigger, id, &self.selected))
        {
            ui.label(tr!(
                mission.fixed_definition,
                arg0 = scene.mission_definitions.source
            ));
            egui::CollapsingHeader::new(tr!(mission.view_fixed_ai_trigger))
                .id_salt("fixed-ai-trigger")
                .show(ui, |ui| {
                    ui.label(raw);
                });
            if ui
                .add_enabled(
                    !self.dirty() && !editor.gesture_active(),
                    egui::Button::new(tr!(mission.copy_fixed_definition_map_override)),
                )
                .clicked()
            {
                let selected = self.selected.clone();
                let raw = raw.as_bytes().to_vec();
                let result = editor.edit_document(
                    scene,
                    crate::i18n::source!(mission.override_fixed_ai_trigger),
                    |doc| doc.set_ini("AITriggerTypes", &selected, Some(raw)),
                );
                match result {
                    Ok(()) => {
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        }
        if self.kind == Kind::House {
            ui.small(tr!(mission.starting_credits_use_native_map_units));
            if ui
                .add_enabled(
                    !self.dirty() && !editor.gesture_active(),
                    egui::Button::new(tr!(mission.edit_base_nodes_visually)),
                )
                .clicked()
            {
                self.base.start(self.selected.clone());
                editor.base_nodes_visible = true;
            }
        }
        if self.kind == Kind::Global {
            ui.label(tr!(mission.fixed_ids_0_49_editor_comments));
        }
        if self.kind == Kind::TaskForce {
            ui.small(tr!(mission.value_0_5_count_type_id_groups));
        }
        if self.kind == Kind::Script {
            ui.small(tr!(mission.value_0_49_action_id_integer_parameter));
        }
        if self.kind == Kind::Tag {
            ui.small(tr!(mission.repeat_0_once_1_wait_all));
        }
        let stale = editor.document().unwrap().state_id != self.state;
        if stale {
            ui.colored_label(
                crate::ui_theme::WARNING,
                tr!(mission.document_changed_cancel_input_edit_again),
            );
        }
        ui.small(tr!(mission.changes_apply_automatically_enter_moving));
        if !self.edit_error.is_empty() {
            ui.colored_label(crate::ui_theme::WARNING, &self.edit_error);
        }
        ui.horizontal_wrapped(|ui| {
            let cancel = ui.button(if self.dirty() {
                tr!(common.cancel_current_input)
            } else {
                tr!(mission.reload)
            });
            self.completion.cancel_button(&cancel);
            if cancel.clicked() {
                self.load(editor);
            }
            if !matches!(self.kind, Kind::Basic | Kind::Global)
                && ui
                    .add_enabled(
                        !editor.gesture_active() && !self.dirty(),
                        egui::Button::new(tr!(mission.delete_record)),
                    )
                    .clicked()
            {
                let kind = self.kind;
                let selected = self.selected.clone();
                match editor.edit_document(
                    scene,
                    crate::i18n::source!(mission.delete_mission_record),
                    |doc| mission::delete(doc, kind, &selected),
                ) {
                    Ok(()) => {
                        self.selected = mission::ids(editor.document().unwrap(), self.kind)
                            .first()
                            .cloned()
                            .unwrap_or_default();
                        self.load(editor);
                        self.message.clear();
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        });
        if matches!(
            self.kind,
            Kind::Trigger
                | Kind::Tag
                | Kind::Team
                | Kind::Script
                | Kind::TaskForce
                | Kind::AiTrigger
        ) {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!(common.target_id));
                ui.text_edit_singleline(&mut self.rename_id);
                crate::ui_theme::check(
                    ui,
                    &mut self.clone_dependencies,
                    tr!(mission.copy_map_dependencies),
                );
                if ui
                    .add_enabled(
                        !self.dirty() && !editor.gesture_active(),
                        egui::Button::new(tr!(mission.copy_record)),
                    )
                    .clicked()
                {
                    let kind = self.kind;
                    let selected = self.selected.clone();
                    let target = self.rename_id.clone();
                    let clone_dependencies = self.clone_dependencies;
                    match editor.edit_document(
                        scene,
                        crate::i18n::source!(mission.copy_mission_graph),
                        |doc| {
                            mission::graph::copy(doc, kind, &selected, &target, clone_dependencies)
                        },
                    ) {
                        Ok(records) => {
                            self.selected = self.rename_id.clone();
                            self.message = tr!(
                                mission.copied_definitions_map_objects_cells_still,
                                arg0 = records.len()
                            );
                            self.load(editor);
                        }
                        Err(e) => self.message = format!("{e:#}"),
                    }
                }
                if ui
                    .add_enabled(
                        !self.dirty() && !editor.gesture_active(),
                        egui::Button::new(tr!(common.rename_migrate_references)),
                    )
                    .clicked()
                {
                    let kind = self.kind;
                    let selected = self.selected.clone();
                    let target = self.rename_id.clone();
                    match editor.edit_document(
                        scene,
                        crate::i18n::source!(mission.rename_mission_record_migrate_references),
                        |doc| mission::graph::rename(doc, kind, &selected, &target),
                    ) {
                        Ok(()) => {
                            self.selected = self.rename_id.clone();
                            self.message =
                                tr!(mission.cross_table_cell_object_references_migrated).into();
                            self.load(editor);
                        }
                        Err(e) => self.message = format!("{e:#}"),
                    }
                }
            });
            ui.small(tr!(mission.copy_rename_use_target_id_above));
        }
        if matches!(self.kind, Kind::Script | Kind::TaskForce) {
            forms::slots(
                ui,
                self.kind,
                &mut self.draft,
                editor.document().unwrap(),
                scene,
                &mut self.pick,
                &mut self.message,
            );
        }
        let mut keys: Vec<_> = self.draft.keys().cloned().collect();
        if self.kind == Kind::Trigger {
            keys.sort_by_key(|key| match key.as_str() {
                "Triggers" => 0,
                "Events" => 1,
                _ => 2,
            });
        }
        let mut new_related = None;
        let mut open_related = None;
        for key in keys {
            if matches!(self.kind, Kind::Script | Kind::TaskForce) && key.parse::<usize>().is_ok() {
                continue;
            }
            let locate = self.field_target.as_ref() == Some(&key);
            let field = ui.push_id(&key, |ui| {
                if locate {
                    ui.colored_label(
                        crate::ui_theme::WARNING,
                        tr!(mission.diagnostic_field_key, key = key),
                    );
                }
                let value = self.draft.get_mut(&key).unwrap();
                if self.kind == Kind::Global {
                    ui.label(tr!(mission.editor_comment));
                    ui.text_edit_singleline(value);
                } else if self.kind == Kind::Basic
                    && super::campaign_ui::basic_field(ui, &key, value, scene)
                {
                } else if self.kind == Kind::AiTrigger && key == "AITriggerTypesEnable" {
                    ai_forms::enable(ui, value);
                } else if self.kind == Kind::AiTrigger && key == "AITriggerTypes" {
                    ai_forms::form(ui, value, editor.document().unwrap(), scene);
                } else if self.kind == Kind::Trigger && matches!(key.as_str(), "Events" | "Actions")
                {
                    list_editor(
                        ui,
                        &key,
                        value,
                        editor.document().unwrap(),
                        scene,
                        &mut self.pick,
                    );
                } else if self.kind == Kind::Trigger && key == "Triggers" {
                    csv_form(
                        ui,
                        value,
                        &[
                            (tr!(common.house), Some(Kind::House)),
                            (tr!(common.linked_trigger), Some(Kind::Trigger)),
                            (tr!(common.name), None),
                            (tr!(mission.disabled_0_1), None),
                            (tr!(common.easy), None),
                            (tr!(common.normal), None),
                            (tr!(common.hard), None),
                            (tr!(mission.transfer_capture), None),
                        ],
                        editor.document().unwrap(),
                        &scene.mission_definitions,
                    );
                } else if self.kind == Kind::Tag {
                    csv_form(
                        ui,
                        value,
                        &[
                            (tr!(mission.repeat_mode), None),
                            (tr!(common.name), None),
                            (tr!(triggers.trigger), Some(Kind::Trigger)),
                        ],
                        editor.document().unwrap(),
                        &scene.mission_definitions,
                    );
                } else {
                    if self.kind == Kind::Team && key == "Waypoint" {
                        let p = mission::schema::Parameter {
                            index: 0,
                            label: tr!(common.starting_waypoint),
                            kind: mission::schema::ParameterKind::Waypoint { letters: true },
                        };
                        if forms::parameter(ui, p, value, editor.document().unwrap(), scene) {
                            self.pick = Some(forms::Pick {
                                key: key.clone(),
                                row: None,
                                index: 0,
                                kind: p.kind,
                            });
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            let label = crate::labels::field(&key);
                            ui.label(label).on_hover_text(&key);
                            reference_input(
                                ui,
                                label,
                                reference_kind(&key),
                                value,
                                editor.document().unwrap(),
                                &scene.mission_definitions,
                            );
                        });
                    }
                }
            });
            if self.kind == Kind::Team {
                let target = match key.as_str() {
                    "Script" => Some(Kind::Script),
                    "TaskForce" => Some(Kind::TaskForce),
                    "Tag" => Some(Kind::Tag),
                    _ => None,
                };
                if let Some(kind) = target {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(tr!(
                                mission.create_kind,
                                kind = crate::i18n::text(kind.label())
                            ))
                            .clicked()
                        {
                            new_related = Some((
                                mission::inline::Slot {
                                    source_kind: self.kind,
                                    source_id: self.selected.clone(),
                                    field: key.clone(),
                                    row: None,
                                    index: 0,
                                },
                                kind,
                            ));
                        }
                        if let Some(value) = self
                            .draft
                            .get(&key)
                            .filter(|value| !value.is_empty() && value.as_str() != "<none>")
                            && ui.button(tr!(common.open_referenced_definition)).clicked()
                        {
                            open_related = Some((kind, value.clone()));
                        }
                    });
                }
            }
            if locate {
                field.response.scroll_to_me(Some(egui::Align::Center));
                self.field_target = None;
            }
        }
        if let Some((slot, kind)) = new_related {
            self.begin_inline_creation(editor, scene, slot, kind);
        }
        if let Some((kind, id)) = open_related {
            self.open_parameter_definition(editor, scene, kind, id);
            return;
        }
        if self.kind.section_definition() {
            ui.horizontal_wrapped(|ui| {
                ui.text_edit_singleline(&mut self.new_key)
                    .accessible_name(tr!(mission.new_field_name));
                if ui.button(tr!(common.add_field)).clicked() && !self.new_key.is_empty() {
                    self.draft.entry(self.new_key.clone()).or_default();
                    self.new_key.clear();
                }
            });
            ui.small(tr!(mission.clear_field_finish_input_remove_untouched));
        }
        if self.dirty() {
            ui.small(tr!(mission.editing_finish_cancel_input_before_switching));
        }
        if self.kind == Kind::Tag {
            if let Some(at) = cell
                && ui
                    .add_enabled(
                        !self.dirty() && !editor.gesture_active(),
                        egui::Button::new(tr!(
                            mission.attach_selected_cell,
                            arg0 = at[0],
                            arg1 = at[1]
                        )),
                    )
                    .on_disabled_hover_text(tr!(mission.finish_cancel_mission_input_finish_current))
                    .clicked()
            {
                let selected = self.selected.clone();
                match editor.edit_document(
                    scene,
                    crate::i18n::source!(mission.attach_cell_tag),
                    |doc| mission::bind_cell(doc, at, &selected),
                ) {
                    Ok(()) => {
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
            if let Some(id) = editor.selected
                && ui
                    .add_enabled(
                        !self.dirty()
                            && !editor.gesture_active()
                            && !editor.object_properties_dirty(),
                        egui::Button::new(tr!(mission.attach_selected_object)),
                    )
                    .on_disabled_hover_text(
                        tr!(mission.finish_cancel_mission_property_input_finish),
                    )
                    .clicked()
            {
                let selected = self.selected.clone();
                let result = editor.edit_document(
                    scene,
                    crate::i18n::source!(mission.attach_object_tag),
                    |doc| {
                        let r =
                            doc.records().get(&id).cloned().ok_or_else(|| {
                                anyhow::anyhow!(tr!(common.object_does_not_exist))
                            })?;
                        let col = match r.section.as_str() {
                            "Structures" => 6,
                            "Infantry" => 8,
                            "Units" | "Aircraft" => 7,
                            _ => anyhow::bail!(tr!(mission.object_does_not_support_tags)),
                        };
                        doc.set(
                            crate::document::Target::Record(id),
                            Some(Value::Record(r.patched(&[(col, selected)])?)),
                        )
                    },
                );
                match result {
                    Ok(()) => {
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        }
    }
}
fn reference_kind(key: &str) -> Option<Kind> {
    match key {
        "House" | "Player" => Some(Kind::House),
        "Script" => Some(Kind::Script),
        "TaskForce" => Some(Kind::TaskForce),
        "Trigger" => Some(Kind::Trigger),
        "Tag" => Some(Kind::Tag),
        _ => None,
    }
}

// The parent scopes each input by its INI key or its CSV column index.
fn reference_input(
    ui: &mut egui::Ui,
    label: &str,
    kind: Option<Kind>,
    value: &mut String,
    doc: &ra2_map_document::document::MapDocument,
    definitions: &Arc<mission::ExternalDefinitions>,
) {
    let width = (ui.available_width() - if kind.is_some() { 84. } else { 0. }).clamp(70., 220.);
    let choices = kind
        .map(|kind| choices::references(ui.ctx(), kind, doc, definitions))
        .unwrap_or_default();
    crate::completion::reference(
        ui,
        ui.make_persistent_id("reference-text"),
        value,
        &choices,
        label,
        width,
    );
    if kind.is_some() {
        egui::ComboBox::from_id_salt("reference-choice")
            .selected_text(tr!(common.select))
            .width(70.)
            .show_ui(ui, |ui| {
                for (id, label) in choices.iter() {
                    ui.selectable_value(value, id.clone(), label);
                }
            });
    }
}
fn csv_form(
    ui: &mut egui::Ui,
    value: &mut String,
    columns: &[(&str, Option<Kind>)],
    doc: &ra2_map_document::document::MapDocument,
    definitions: &Arc<mission::ExternalDefinitions>,
) {
    let mut fields = mission::csv(value);
    let mut changed = false;
    for (i, &(label, kind)) in columns.iter().enumerate().take(fields.len()) {
        let before = fields[i].clone();
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized([96., 28.], egui::Label::new(label).halign(egui::Align::Min))
                    .on_hover_text(label);
                reference_input(ui, label, kind, &mut fields[i], doc, definitions);
            });
        });
        changed |= before != fields[i];
    }
    if changed {
        *value = fields.join(",");
    }
    egui::CollapsingHeader::new(tr!(mission.raw_csv))
        .id_salt("raw-csv")
        .show(ui, |ui| {
            ui.text_edit_singleline(value)
                .accessible_name(tr!(mission.raw_csv));
        });
}
fn list_editor(
    ui: &mut egui::Ui,
    key: &str,
    value: &mut String,
    doc: &ra2_map_document::document::MapDocument,
    scene: &MapScene,
    pick: &mut Option<forms::Pick>,
) {
    let event = key == "Events";
    if let Ok(mut rows) = mission::decode_list(value, event) {
        let before = rows.clone();
        let count = rows.len();
        let mut remove = None;
        let mut movement = None;
        let mut copy = None;
        if rows.is_empty() {
            ui.weak(if event {
                tr!(common.no_events_yet_add_event_below)
            } else {
                tr!(mission.no_actions_yet_add_action_below)
            });
        }
        for (i, row) in rows.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                egui::Frame::new()
                    .fill(crate::ui_theme::SURFACE)
                    .inner_margin(10)
                    .corner_radius(5)
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 2.).max(180.));
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!("{}.", i + 1));
                            let current = row[0].parse().unwrap_or(-1);
                            let title = mission::schema::opcode(event, current).map_or_else(
                                || format!("{} {}", tr!(common.raw_id), row[0]),
                                |s| format!("{} · {}", s.id, crate::i18n::text(s.name)),
                            );
                            if let Some(opcode) =
                                trigger_workspace::opcode_picker(ui, event, &title, Some(current))
                                && opcode != current
                            {
                                *row = mission::schema::row(event, opcode).unwrap();
                            }
                            if ui
                                .add_enabled(
                                    i > 0,
                                    egui::Button::new("↑")
                                        .min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                                )
                                .on_hover_text(tr!(common.move_up))
                                .clicked()
                            {
                                movement = Some((i, i - 1));
                            }
                            if ui
                                .add_enabled(
                                    i + 1 < count,
                                    egui::Button::new("↓")
                                        .min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                                )
                                .on_hover_text(tr!(common.move_down))
                                .clicked()
                            {
                                movement = Some((i, i + 1));
                            }
                            if ui
                                .add_enabled(count < 40, egui::Button::new(tr!(common.copy)))
                                .clicked()
                            {
                                copy = Some(i);
                            }
                            if crate::ui_theme::close_button(ui, tr!(common.remove_item))
                                .on_hover_text(tr!(common.remove_item))
                                .clicked()
                            {
                                remove = Some(i);
                            }
                        });
                        if let Some(spec) =
                            mission::schema::opcode(event, row[0].parse().unwrap_or(-1))
                        {
                            if row[1].parse::<i32>().ok() == Some(spec.parameter_type) {
                                ui.small(crate::i18n::text(spec.hint));
                                for parameter in spec.parameters {
                                    if let Some(v) = row.get_mut(parameter.index)
                                        && forms::parameter(ui, *parameter, v, doc, scene)
                                    {
                                        *pick = Some(forms::Pick {
                                            key: key.into(),
                                            row: Some(i),
                                            index: parameter.index,
                                            kind: parameter.kind,
                                        });
                                    }
                                }
                            } else {
                                ui.colored_label(
                                    crate::ui_theme::WARNING,
                                    tr!(mission.parameter_type_differs_verified_schema),
                                );
                                if ui.button(tr!(common.reset_standard_parameters)).clicked() {
                                    *row = mission::schema::row(event, spec.id).unwrap();
                                }
                            }
                        } else {
                            ui.weak(tr!(mission.unknown_extension_instruction_all_original));
                        }
                        egui::CollapsingHeader::new(tr!(common.all_raw_fields))
                            .id_salt("raw-fields")
                            .show(ui, |ui| {
                                for (col, token) in row.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        ui.label(tr!(common.field_col, col = col));
                                        ui.text_edit_singleline(token)
                                            .accessible_name(tr!(common.field_col, col = col));
                                    });
                                }
                            });
                    });
            });
        }
        if let Some(i) = remove {
            rows.remove(i);
        }
        if let Some((a, b)) = movement
            && a < rows.len()
            && b < rows.len()
        {
            rows.swap(a, b);
        }
        if let Some(i) = copy
            && rows.len() < 40
        {
            rows.insert(i + 1, rows[i].clone());
        }
        ui.add_enabled_ui(rows.len() < 40, |ui| {
            ui.push_id("add-opcode", |ui| {
                if let Some(opcode) = trigger_workspace::opcode_picker(
                    ui,
                    event,
                    if event {
                        tr!(common.add_event)
                    } else {
                        tr!(common.add_action)
                    },
                    None,
                ) {
                    rows.push(mission::schema::row(event, opcode).unwrap());
                }
            });
        });
        if rows != before {
            *value = mission::encode_list(&rows);
        }
    } else {
        ui.colored_label(
            crate::ui_theme::WARNING,
            tr!(mission.extended_unrecognized_fields_found_raw_text),
        );
    }
    egui::CollapsingHeader::new(tr!(common.raw_text_including_count))
        .id_salt("raw-list")
        .show(ui, |ui| {
            ui.text_edit_singleline(value)
                .accessible_name(tr!(common.raw_text_including_count));
        });
}
/// Include removed slots and recover legacy tokens moved between list keys.
fn draft_changes(
    original: &BTreeMap<String, Vec<u8>>,
    draft: &BTreeMap<String, String>,
) -> Vec<(String, Vec<u8>)> {
    let mut changes = Vec::new();
    for (key, bytes) in original {
        if !draft.contains_key(key) {
            changes.push((key.clone(), Vec::new()));
        } else if String::from_utf8_lossy(bytes) == draft[key] {
            continue;
        }
    }
    for (key, value) in draft {
        if original
            .get(key)
            .is_some_and(|b| String::from_utf8_lossy(b) == value.as_str())
        {
            continue;
        }
        let bytes = if key.parse::<usize>().is_ok() {
            let tokens: Vec<_> = original
                .iter()
                .filter(|(k, _)| k.parse::<usize>().is_ok())
                .flat_map(|(_, v)| v.split(|b| *b == b','))
                .collect();
            value
                .split(',')
                .map(|v| {
                    tokens
                        .iter()
                        .find(|b| String::from_utf8_lossy(b).trim() == v.trim())
                        .map_or_else(|| v.as_bytes().to_vec(), |b| b.to_vec())
                })
                .collect::<Vec<_>>()
                .join(&b',')
        } else {
            preserve_csv(original.get(key).map(Vec::as_slice), value)
        };
        changes.push((key.clone(), bytes));
    }
    changes
}
/// Editing a known CSV column must not transcode an untouched legacy-byte tail.
fn preserve_csv(original: Option<&[u8]>, draft: &str) -> Vec<u8> {
    let Some(original) = original else {
        return draft.as_bytes().to_vec();
    };
    let raw: Vec<_> = original.split(|b| *b == b',').collect();
    let edited: Vec<_> = draft.split(',').collect();
    if raw.len() != edited.len() {
        return edited
            .iter()
            .map(|b| {
                raw.iter()
                    .find(|a| String::from_utf8_lossy(a).trim() == b.trim())
                    .map_or_else(|| b.as_bytes().to_vec(), |a| a.to_vec())
            })
            .collect::<Vec<_>>()
            .join(&b',');
    }
    raw.iter()
        .zip(edited)
        .map(|(a, b)| {
            if String::from_utf8_lossy(a).trim() == b.trim() {
                a.to_vec()
            } else {
                raw.iter()
                    .find(|candidate| String::from_utf8_lossy(candidate).trim() == b.trim())
                    .map_or_else(|| b.as_bytes().to_vec(), |candidate| candidate.to_vec())
            }
        })
        .collect::<Vec<_>>()
        .join(&b',')
}
#[cfg(test)]
mod tests;
