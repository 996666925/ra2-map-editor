//! A trigger is edited as one workflow: identity, conditions, actions, then map bindings.
use super::*;
use mission::authoring::{self, Template};
use ra2_map_document::document::MapDocument;
use serde_json::json;

mod browser;
mod classic;
mod difficulty;
mod graph;
mod inline;
mod library;
mod logic;
mod markers;
mod organizer;
mod reinforcement;
mod reuse;

#[derive(Default)]
pub(super) struct TriggerWorkspace {
    classic: classic::State,
    template: Template,
    logic: logic::LogicState,
    organizer: organizer::Organizer,
    copy_options: organizer::CopyOptions,
    graph: graph::GraphState,
    wizard: reinforcement::Wizard,
    inline: Option<inline::Dialog>,
    reuse: reuse::State,
    history: Vec<NavigationPoint>,
    search: String,
    catalog: browser::Catalog,
    sidebar_width: Option<f32>,
    browser_open: bool,
    section: Option<&'static str>,
    continuous: bool,
    owner: String,
    issues_only: bool,
    tag: String,
    replace: bool,
    pub(super) binding: Option<BindingPick>,
    pub(super) deleting: bool,
    pub(super) invalid_name: Option<String>,
}
#[derive(Clone)]
struct NavigationPoint {
    kind: Kind,
    id: String,
    page: Option<&'static str>,
    rows: [usize; 2],
}
#[derive(Clone)]
pub(super) struct BindingPick {
    tag: String,
    object: bool,
    replace: bool,
}

impl MissionUi {
    pub(crate) fn agent_graph_state(
        &mut self,
        doc: &ra2_map_document::document::MapDocument,
    ) -> serde_json::Value {
        let mut state = self.trigger.graph.agent_snapshot(doc);
        let current = self.document == doc.id;
        let form = json!([
            format!("{:?}", self.kind),
            self.selected,
            self.trigger.section,
            self.trigger.logic.selected,
            self.draft,
            self.original,
            self.trigger
                .history
                .iter()
                .map(|n| json!([format!("{:?}", n.kind), n.id, n.page, n.rows]))
                .collect::<Vec<_>>()
        ]);
        state["workspace"] = json!({"document_current":current,"definition":current.then(||json!({"kind":format!("{:?}",self.kind),"id":self.selected.chars().take(96).collect::<String>(),"id_truncated":self.selected.chars().count()>96})),"section":self.trigger.section,"instruction_rows":self.trigger.logic.selected,"dirty":self.dirty(),"inline_open":self.trigger.inline.is_some(),"picking":self.picking(),"back_available":self.can_go_back(),"identity":vera20k_core::util::sha256::sha256_hex(&serde_json::to_vec(&form).unwrap())});
        state["window_open"] = serde_json::json!(self.open);
        state["graph_page_open"] = serde_json::json!(
            self.kind == Kind::Trigger
                && !self.classic_layout
                && self.trigger.section == Some("Graph")
        );
        state
    }
    pub(crate) fn agent_graph_pages(
        &mut self,
        doc: &ra2_map_document::document::MapDocument,
        request: &ra2_map_mcp::contracts::MissionGraphState,
    ) -> anyhow::Result<serde_json::Value> {
        self.trigger.graph.agent_pages(doc, request)
    }
    pub(crate) fn agent_graph_edit(
        &mut self,
        doc: &ra2_map_document::document::MapDocument,
        operation: &ra2_map_mcp::contracts::GraphOperation,
    ) -> anyhow::Result<()> {
        anyhow::ensure!(
            !matches!(operation, ra2_map_mcp::contracts::GraphOperation::Show),
            "Use the editor-owned mission navigation entry point"
        );
        self.trigger.graph.agent_command(doc, operation)?;
        Ok(())
    }

    pub(crate) fn agent_graph_navigation(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        operation: &ra2_map_mcp::contracts::GraphOperation,
    ) -> anyhow::Result<()> {
        use ra2_map_mcp::contracts::GraphOperation;
        anyhow::ensure!(
            !self.has_draft() && self.trigger.inline.is_none() && !self.picking(),
            "Finish mission form inputs, inline creation or map picking before navigation"
        );
        let doc = editor
            .document()
            .ok_or_else(|| anyhow::anyhow!("Open an editable map first"))?;
        let target = match operation {
            GraphOperation::OpenDefinition { .. } | GraphOperation::LocateSource { .. } => {
                Some(self.trigger.graph.agent_target(doc, operation)?)
            }
            _ => None,
        };
        if matches!(operation, GraphOperation::Back) {
            anyhow::ensure!(
                self.document == doc.id && self.can_go_back(),
                "No current-document mission navigation history"
            );
        }
        if matches!(operation, GraphOperation::Hide) {
            self.open = false;
            return Ok(());
        }
        if self.document != doc.id {
            let graph = std::mem::take(&mut self.trigger.graph);
            self.base.stop();
            self.trigger = Default::default();
            self.trigger.graph = graph;
            self.kind = Kind::Trigger;
            self.selected = mission::ids(doc, Kind::Trigger)
                .first()
                .cloned()
                .unwrap_or_default();
            self.load(editor);
        }
        if self.state != editor.document().unwrap().state_id {
            self.load(editor);
        }
        match operation {
            GraphOperation::Show => {
                self.classic_layout = false;
                if self.kind != Kind::Trigger {
                    let id = mission::ids(editor.document().unwrap(), Kind::Trigger)
                        .first()
                        .cloned()
                        .unwrap_or_default();
                    self.navigate(editor, Kind::Trigger, id);
                }
                self.open = true;
                self.trigger.section = Some("Graph");
            }
            GraphOperation::Back => self.back(editor, scene),
            GraphOperation::OpenDefinition { .. } | GraphOperation::LocateSource { .. } => {
                self.open_graph_target(editor, scene, target.unwrap())
            }
            _ => anyhow::bail!("Not a mission workspace navigation operation"),
        }
        Ok(())
    }
    fn open_graph_target(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        target: graph::GraphTarget,
    ) {
        self.open_parameter_definition(editor, scene, target.kind, target.id);
        if target.event.is_none() {
            self.trigger.section = if self.kind == Kind::Trigger {
                Some("Events")
            } else {
                None
            };
        }
        if self.kind == Kind::Trigger
            && let Some(event) = target.event
        {
            self.trigger.section = Some(if event { "Events" } else { "Actions" });
            if let Some(row) = target.row {
                self.trigger.logic.selected[usize::from(!event)] = row;
            }
        }
    }

    pub(super) fn inline_creation_open(&self) -> bool {
        self.trigger.inline.is_some()
    }
    pub(super) fn begin_inline_creation(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        slot: mission::inline::Slot,
        kind: Kind,
    ) {
        if self.settle_trigger(editor, scene) {
            self.trigger.inline = Some(inline::Dialog::new(editor.document().unwrap(), slot, kind));
        }
    }
    pub(super) fn show_inline_creation(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        let Some(mut dialog) = self.trigger.inline.take() else {
            return;
        };
        let Some(doc) = editor.document() else {
            return;
        };
        match inline::show(ctx, doc, scene, &mut dialog) {
            Some(inline::Response::Cancel) => {}
            Some(inline::Response::Create) => {
                match editor.edit_document(
                    scene,
                    crate::i18n::source!(triggers.create_link_related_definition),
                    |doc| mission::inline::create_and_bind(doc, &dialog.slot, &dialog.spec),
                ) {
                    Ok(id) => {
                        self.kind = dialog.slot.source_kind;
                        self.selected = dialog.slot.source_id.clone();
                        self.load(editor);
                        if let Some(row) = dialog.slot.row {
                            self.trigger.section = Some(if dialog.slot.field == "Events" {
                                "Events"
                            } else {
                                "Actions"
                            });
                            self.trigger.logic.selected
                                [usize::from(dialog.slot.field != "Events")] = row;
                        }
                        self.message =
                            tr!(triggers.related_definition_created_assigned_undo).into();
                        if dialog.edit_after {
                            self.navigate(editor, dialog.spec.kind, id);
                        }
                    }
                    Err(error) => {
                        dialog.error = format!("{error:#}");
                        self.trigger.inline = Some(dialog);
                    }
                }
            }
            None => self.trigger.inline = Some(dialog),
        }
    }
    pub(super) fn preserve_trigger_snippet_bytes(&self, changes: &mut [(String, Vec<u8>)]) {
        if self.kind == Kind::Trigger {
            for (key, bytes) in changes {
                *bytes = self.trigger.logic.preserve_pasted_bytes(key, bytes);
            }
        }
    }
    pub(super) fn reset_logic_selection(&mut self, document: u64) {
        self.trigger.logic.select_record(document, &self.selected);
    }
    pub(super) fn remember_location(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        if self.trigger.history.len() >= 32 {
            self.trigger.history.remove(0);
        }
        self.trigger.history.push(NavigationPoint {
            kind: self.kind,
            id: self.selected.clone(),
            page: self.trigger.section,
            rows: self.trigger.logic.selected,
        });
    }
    pub(super) fn open_parameter_definition(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        kind: Kind,
        id: String,
    ) {
        let doc = editor.document().unwrap();
        let local = mission::ids(doc, kind)
            .into_iter()
            .find(|candidate| mission::same_id(kind, candidate, &id));
        if let Some(local) = local {
            if self.settle_trigger(editor, scene) {
                self.navigate(editor, kind, local);
            }
        } else {
            self.message = if scene.mission_definitions.contains(kind, &id) {
                tr!(
                    mission.source_fixed_definitions_read_add_same,
                    arg0 = crate::i18n::text(kind.label()),
                    arg1 = id,
                    source = scene.mission_definitions.source
                )
            } else {
                tr!(triggers.referenced_definition_not_found_id, id = id)
            };
        }
    }
    pub(crate) fn back(&mut self, editor: &mut Editor, scene: &MapScene) {
        if !self.settle_trigger(editor, scene) {
            return;
        }
        if let Some(point) = self.trigger.history.pop() {
            self.kind = point.kind;
            self.selected = point.id;
            self.load(editor);
            self.trigger.section = point.page;
            self.trigger.logic.selected = point.rows;
        }
    }
    pub(crate) fn can_go_back(&self) -> bool {
        !self.trigger.history.is_empty()
    }
    pub(crate) fn open_map_logic(&mut self, editor: &Editor, kind: Kind, id: String) {
        let Some(doc) = editor.document() else {
            return;
        };
        let tag = if kind == Kind::CellTag {
            doc.ini_text("CellTags", &id)
        } else {
            id.clone()
        };
        if matches!(kind, Kind::Tag | Kind::CellTag)
            && let Some(trigger) = mission::csv(&doc.ini_text("Tags", &tag)).get(2)
            && mission::ids(doc, Kind::Trigger)
                .iter()
                .any(|key| mission::same_id(Kind::Trigger, key, trigger))
        {
            self.navigate(editor, Kind::Trigger, trigger.clone());
        } else {
            self.navigate(editor, kind, id);
        }
    }
    pub(super) fn read_fields(&self, doc: &MapDocument) -> BTreeMap<String, Vec<u8>> {
        let mut fields: BTreeMap<_, _> = mission::fields(doc, self.kind, &self.selected)
            .into_iter()
            .collect();
        if self.kind == Kind::Trigger {
            for tag in authoring::tags(doc, &self.selected) {
                if let Some(raw) = doc.ini_value("Tags", &tag) {
                    fields.insert(format!("Tags/{tag}"), raw);
                }
            }
        }
        fields
    }

    fn settle_trigger(&mut self, editor: &mut Editor, scene: &MapScene) -> bool {
        if self.dirty()
            && let Err(error) = self.apply_edit(editor, scene)
        {
            self.edit_error = format!("{error:#}");
            return false;
        }
        true
    }

    fn trigger_command(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        history_label: &str,
        command: impl FnOnce(&mut MapDocument) -> anyhow::Result<String>,
    ) {
        if editor.gesture_active() || !self.settle_trigger(editor, scene) {
            return;
        }
        // A record commit refreshes Editor::records, not the property form.
        // Only reload a clean selection, and only if this command changed it;
        // unrelated commands must not discard an in-progress property edit.
        let selected_object = editor
            .selected
            .filter(|_| !editor.object_properties_dirty())
            .and_then(|id| {
                editor
                    .document()?
                    .record(id)
                    .cloned()
                    .map(|record| (id, record))
            });
        // Keep the source key in undo history so it follows later language changes.
        match editor.edit_document(scene, history_label, command) {
            Ok(id) => {
                if let Some((object, before)) = selected_object
                    && editor
                        .document()
                        .and_then(|doc| doc.record(object))
                        .is_some_and(|after| after != &before)
                {
                    editor.select(Some(object));
                }
                self.selected = id;
                self.message = crate::i18n::text(history_label).into();
                self.load(editor);
            }
            Err(error) => self.message = format!("{error:#}"),
        }
    }

    pub(super) fn trigger_workspace(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) -> Option<Cell> {
        if let Some(result) = reinforcement::show(
            ui.ctx(),
            editor.document().unwrap(),
            scene,
            cell,
            &mut self.trigger.wizard,
        ) {
            let previous = self.selected.clone();
            self.trigger_command(
                editor,
                scene,
                crate::i18n::source!(triggers.create_reinforcement_mission),
                |doc| {
                    doc.atomic(|doc| {
                        if let Some(at) = result.new_waypoint {
                            doc.waypoint(result.spec.waypoint, at)?;
                        }
                        authoring::create_reinforcement(doc, &result.spec)
                    })
                },
            );
            if self.selected != previous {
                self.trigger.section = Some("Actions");
            } else {
                self.trigger.wizard.open = true;
            }
        }
        let mut jump = None;
        let height = ui.available_height().max(220.);
        if ui.available_width() < 760. {
            self.trigger_jump_bar(ui);
            let needs_creation = self.selected.is_empty()
                && !matches!(self.trigger.section, Some("Reuse" | "Graph"));
            let was_open = self.trigger.browser_open || needs_creation;
            let before = self.selected.clone();
            let response = egui::CollapsingHeader::new(tr!(triggers.triggers_templates))
                .id_salt("trigger-sidebar-narrow")
                .open(Some(was_open))
                .show(ui, |ui| {
                    let height = ui.available_height().max(200.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), height),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            self.trigger_sidebar(ui, editor, scene, height);
                        },
                    );
                });
            if response.header_response.clicked() {
                self.trigger.browser_open = !was_open;
            }
            if self.selected != before {
                self.trigger.browser_open = false;
            }
            if !was_open || self.selected != before {
                jump = self.trigger_detail(ui, editor, scene, cell);
            }
        } else {
            let max_width = (ui.available_width() - 400.0).clamp(260.0, 480.0);
            let width = self
                .trigger
                .sidebar_width
                .unwrap_or(320.0)
                .clamp(260.0, max_width);
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        self.trigger_sidebar(ui, editor, scene, height);
                    },
                );
                let (rect, response) =
                    ui.allocate_exact_size(egui::vec2(6.0, height), egui::Sense::drag());
                let response = response
                    .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                    .on_hover_text(tr!(triggers.drag_resize_list_double_click_reset))
                    .accessible_name(tr!(triggers.resize_trigger_list));
                let color = if response.hovered() || response.dragged() {
                    ui.visuals().selection.stroke.color
                } else {
                    ui.visuals().widgets.noninteractive.bg_stroke.color
                };
                ui.painter().line_segment(
                    [rect.center_top(), rect.center_bottom()],
                    egui::Stroke::new(1.0, color),
                );
                if response.dragged() {
                    self.trigger.sidebar_width =
                        Some((width + ui.input(|i| i.pointer.delta().x)).clamp(260.0, max_width));
                }
                if response.double_clicked() {
                    self.trigger.sidebar_width = None;
                }
                let width = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        self.trigger_jump_bar(ui);
                        ui.set_width((width - 16.).max(240.));
                        jump = self.trigger_detail(ui, editor, scene, cell);
                    },
                );
            });
        }
        jump
    }

    fn trigger_jump_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            for (key, label) in [
                ("Events", tr!(triggers.events)),
                ("Actions", tr!(triggers.actions)),
                ("Bindings", tr!(triggers.map_bindings)),
                ("Settings", tr!(triggers.settings_diagnostics)),
                ("Copy", tr!(triggers.copy_difficulties)),
                ("Graph", tr!(triggers.reference_graph)),
                ("Reuse", tr!(triggers.reuse_templates)),
            ] {
                if ui
                    .selectable_label(self.trigger.section.unwrap_or("Events") == key, label)
                    .clicked()
                {
                    self.trigger.section = Some(key);
                    self.trigger.browser_open = false;
                }
            }
        });
    }

    fn trigger_sidebar(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        height: f32,
    ) {
        let top = ui.cursor().top();
        let total = mission::ids(editor.document().unwrap(), Kind::Trigger).len();
        ui.horizontal(|ui| {
            ui.strong(tr!(triggers.trigger));
            ui.weak(total.to_string());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.selected.is_empty(),
                        egui::Button::new(tr!(triggers.reveal_current)),
                    )
                    .clicked()
                {
                    self.trigger.search.clear();
                    self.trigger.owner.clear();
                    self.trigger.issues_only = false;
                    self.trigger.organizer.reveal_current = true;
                }
            });
        });
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 70.0).max(80.0);
            ui.add(
                crate::ui_theme::search(
                    &mut self.trigger.search,
                    tr!(triggers.search_name_id_event_action),
                )
                .desired_width(width),
            )
            .accessible_name(tr!(triggers.search_triggers));
            let filter_label = if self.trigger.owner.is_empty() && !self.trigger.issues_only {
                tr!(common.filter).to_owned()
            } else {
                format!("{} •", tr!(common.filter))
            };
            ui.menu_button(filter_label, |ui| {
                control_spacing(ui);
                let owners = mission::ids(editor.document().unwrap(), Kind::House);
                egui::ComboBox::from_id_salt("trigger-owner-filter")
                    .selected_text(if self.trigger.owner.is_empty() {
                        tr!(triggers.all_houses)
                    } else {
                        &self.trigger.owner
                    })
                    .width(200.0)
                    .show_ui(ui, |ui| {
                        crate::mission_ui::picker_spacing(ui);
                        ui.selectable_value(
                            &mut self.trigger.owner,
                            String::new(),
                            tr!(triggers.all_houses),
                        );
                        for owner in owners {
                            ui.selectable_value(&mut self.trigger.owner, owner.clone(), &owner);
                        }
                        ui.selectable_value(&mut self.trigger.owner, "Neutral".into(), "Neutral");
                    });
                crate::ui_theme::check(
                    ui,
                    &mut self.trigger.issues_only,
                    tr!(triggers.errors_warnings),
                );
                if ui.button(tr!(triggers.clear_filter)).clicked() {
                    self.trigger.search.clear();
                    self.trigger.owner.clear();
                    self.trigger.issues_only = false;
                    ui.close();
                }
            });
        });
        let create_width = ui
            .painter()
            .layout_no_wrap(
                tr!(triggers.add_trigger_button).into(),
                egui::TextStyle::Button.resolve(ui.style()),
                ui.visuals().text_color(),
            )
            .size()
            .x
            + 2.0 * ui.spacing().button_padding.x;
        let create = ui
            .horizontal(|ui| {
                egui::ComboBox::from_id_salt("trigger-template")
                    .selected_text(crate::i18n::text(self.trigger.template.label()))
                    .width((ui.available_width() - create_width - 16.0).max(70.0))
                    .show_ui(ui, |ui| {
                        crate::mission_ui::picker_spacing(ui);
                        for template in Template::ALL {
                            ui.selectable_value(
                                &mut self.trigger.template,
                                template,
                                crate::i18n::text(template.label()),
                            )
                            .on_hover_text(crate::i18n::text(template.hint()));
                        }
                    });
                ui.add_enabled(
                    !editor.gesture_active(),
                    egui::Button::new(tr!(triggers.add_trigger_button))
                        .min_size(egui::vec2(create_width, CONTROL_HEIGHT)),
                )
                .on_hover_text(crate::i18n::text(self.trigger.template.hint()))
                .clicked()
            })
            .inner;
        if create {
            let template = self.trigger.template;
            if template == Template::Reinforcement {
                if self.settle_trigger(editor, scene) {
                    self.trigger.wizard.open = true;
                }
            } else {
                let group = mission::csv(
                    &editor
                        .document()
                        .unwrap()
                        .ini_text("Triggers", &self.selected),
                )
                .get(2)
                .and_then(|name| name.strip_prefix('['))
                .and_then(|name| name.split_once(']'))
                .map(|(path, _)| path.to_owned());
                self.trigger_command(
                    editor,
                    scene,
                    crate::i18n::source!(triggers.create_trigger),
                    |doc| {
                        doc.atomic(|doc| {
                            let id = authoring::create(doc, template)?;
                            if let Some(group) = group {
                                authoring::batch_edit(
                                    doc,
                                    std::slice::from_ref(&id),
                                    &authoring::BatchEdit {
                                        group: Some(group),
                                        ..Default::default()
                                    },
                                )?;
                            }
                            Ok(id)
                        })
                    },
                );
            }
            self.trigger.search.clear();
            self.trigger.owner.clear();
            self.trigger.issues_only = false;
        }
        let doc = editor.document().unwrap();
        let report = self.audit.get(doc, &scene.mission_definitions);
        let catalog = self.trigger.catalog.get(doc, &report);
        let query = self.trigger.search.trim().to_lowercase();
        let entries: Vec<_> = catalog
            .iter()
            .filter(|entry| {
                (query.is_empty() || entry.search.contains(&query))
                    && (self.trigger.owner.is_empty() || entry.owner == self.trigger.owner)
                    && (!self.trigger.issues_only || entry.issues > 0)
            })
            .map(|entry| (entry.id.clone(), entry.label.clone()))
            .collect();
        ui.small(tr!(
            triggers.showing_shown_total,
            shown = entries.len(),
            total = catalog.len()
        ));
        let available = (height - (ui.cursor().top() - top)).max(CONTROL_HEIGHT);
        let chosen = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), available),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    organizer::choose(
                        ui,
                        doc,
                        &entries,
                        &mut self.trigger.organizer,
                        &self.selected,
                        !self.trigger.search.trim().is_empty()
                            || !self.trigger.owner.is_empty()
                            || self.trigger.issues_only,
                        catalog.len(),
                    )
                },
            )
            .inner;
        if let Some(id) = chosen
            && self.settle_trigger(editor, scene)
        {
            self.remember_location();
            self.selected = id;
            self.load(editor);
            self.trigger.browser_open = false;
            self.message.clear();
        }
        if self.trigger.organizer.request_batch {
            self.trigger.section = Some("Batch");
            self.trigger.organizer.request_batch = false;
        }
    }

    fn trigger_detail(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) -> Option<Cell> {
        if self.trigger.section == Some("Reuse") {
            self.trigger_reuse_page(ui, editor, scene);
            return None;
        }
        // The graph describes the whole map, not the identity of the selected trigger.
        // Do not spend its viewport height on the per-trigger name/owner form.
        if self.trigger.section == Some("Graph") {
            self.trigger_graph_page(ui, editor, scene);
            return None;
        }
        if self.selected.is_empty()
            || !mission::ids(editor.document().unwrap(), Kind::Trigger).contains(&self.selected)
        {
            ui.heading(tr!(triggers.create_trigger_wizard));
            ui.label(tr!(triggers.value_1_choose_template_left_create_trigger));
            ui.label(tr!(triggers.value_2_set_events_add_actions_order));
            ui.label(tr!(triggers.value_3_cell_object_events_bind_targets));
            return None;
        }
        let compact = ui.available_width() < 600.;
        if !compact {
            ui.horizontal_wrapped(|ui| {
                ui.heading(tr!(triggers.trigger_settings));
                ui.weak(&self.selected);
                if ui.button(tr!(triggers.duplicate_trigger)).clicked() {
                    let id = self.selected.clone();
                    self.trigger_command(
                        editor,
                        scene,
                        crate::i18n::source!(triggers.copy_trigger),
                        |doc| authoring::duplicate(doc, &id),
                    );
                }
            });
        }
        let mut cancel_compact = false;
        if !self.edit_error.is_empty() {
            ui.colored_label(crate::ui_theme::ERROR, &self.edit_error);
        }
        if !compact {
            ui.horizontal_wrapped(|ui| {
                ui.small(tr!(triggers.changes_apply_automatically_undo_redo));
                let cancel = ui.button(tr!(common.cancel_current_input));
                self.completion.cancel_button(&cancel);
                if cancel.clicked() {
                    self.load(editor);
                }
            });
        }
        ui.push_id("trigger-identity", |ui| {
            let raw = self.draft.entry("Triggers".into()).or_default();
            let mut fields = mission::csv(raw);
            if fields.len() >= 8 {
                let before = fields.clone();
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr!(common.name)).on_hover_text(&self.selected);
                    let cancel_width = if compact {
                        ui.painter()
                            .layout_no_wrap(
                                tr!(common.cancel_current_input).into(),
                                egui::TextStyle::Button.resolve(ui.style()),
                                ui.visuals().text_color(),
                            )
                            .size()
                            .x
                            + 2. * ui.spacing().button_padding.x
                            + ui.spacing().item_spacing.x
                    } else {
                        0.
                    };
                    let mut name = self
                        .trigger
                        .invalid_name
                        .clone()
                        .unwrap_or_else(|| fields[2].clone());
                    if ui
                        .add(
                            egui::TextEdit::singleline(&mut name).desired_width(
                                (ui.available_width() - 50. - cancel_width).max(120.),
                            ),
                        )
                        .accessible_name(tr!(triggers.trigger_name))
                        .changed()
                    {
                        if name.is_empty() || name.contains([',', ';', '\r', '\n', '\0']) {
                            self.trigger.invalid_name = Some(name);
                        } else {
                            fields[2] = name;
                            self.trigger.invalid_name = None;
                        }
                    }
                    if compact {
                        let cancel = ui.button(tr!(common.cancel_current_input));
                        self.completion.cancel_button(&cancel);
                        cancel_compact = cancel.clicked();
                    }
                });
                if !compact || self.trigger.section == Some("Settings") {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr!(common.house));
                        let choices = choices::references(
                            ui.ctx(),
                            Kind::House,
                            editor.document().unwrap(),
                            &scene.mission_definitions,
                        );
                        let mut owners = choices.as_ref().clone();
                        for owner in ["Neutral", "Special"] {
                            if !owners.iter().any(|(id, _)| id == owner) {
                                owners.push((owner.into(), owner.into()));
                            }
                        }
                        crate::completion::picker(
                            ui,
                            ui.make_persistent_id("owner"),
                            &mut fields[0],
                            &owners,
                            tr!(triggers.trigger_house),
                        );
                        binary_flag(ui, &mut fields[3], tr!(common.enable), true);
                    });
                }
                if fields != before {
                    *raw = fields.join(",");
                }
                if self.trigger.invalid_name.is_some() {
                    ui.colored_label(
                        crate::ui_theme::ERROR,
                        tr!(triggers.name_required_cannot_contain_commas),
                    );
                }
            } else {
                ui.colored_label(
                    crate::ui_theme::WARNING,
                    tr!(triggers.incomplete_trigger_header_edit_raw_data),
                );
                if compact {
                    let cancel = ui.button(tr!(common.cancel_current_input));
                    self.completion.cancel_button(&cancel);
                    cancel_compact = cancel.clicked();
                }
            }
        });
        if cancel_compact {
            self.load(editor);
        }
        ui.separator();
        let mut jump = None;
        let page = self.trigger.section.unwrap_or("Events");
        if page == "Batch" {
            egui::ScrollArea::vertical()
                .id_salt("trigger-batch-page")
                .max_height(ui.available_height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::CollapsingHeader::new(tr!(triggers.batch_color_markers))
                        .id_salt("batch-trigger-colors")
                        .show(ui, |ui| {
                            let selected = self.trigger.organizer.selected.clone();
                            if let Some(command) =
                                markers::show(ui, editor.document().unwrap(), &selected)
                            {
                                self.apply_marker_command(editor, scene, command);
                            }
                        });
                    if let Some((ids, patch)) = organizer::batch(
                        ui,
                        editor.document().unwrap(),
                        &mut self.trigger.organizer,
                    ) {
                        let current = self.selected.clone();
                        self.trigger_command(
                            editor,
                            scene,
                            crate::i18n::source!(triggers.batch_edit_triggers),
                            |doc| {
                                authoring::batch_edit(doc, &ids, &patch)?;
                                Ok(current)
                            },
                        );
                    }
                });
        } else if page == "Copy" {
            egui::ScrollArea::vertical()
                .id_salt("trigger-copy-page")
                .max_height(ui.available_height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if let Some(request) = organizer::copy_options(
                        ui,
                        editor.document().unwrap(),
                        scene,
                        &self.selected,
                        &mut self.trigger.copy_options,
                    ) {
                        let id = self.selected.clone();
                        self.trigger_command(
                            editor,
                            scene,
                            crate::i18n::source!(triggers.copy_trigger),
                            |doc| match request {
                                organizer::CopyRequest::MigratedVariant(preview) => {
                                    mission::difficulty::apply(doc, &preview)
                                }
                                organizer::CopyRequest::Copy { dependencies } => {
                                    authoring::duplicate_with_dependencies(doc, &id, dependencies)
                                }
                                organizer::CopyRequest::Variant {
                                    difficulty,
                                    dependencies,
                                } => {
                                    authoring::duplicate_variant(doc, &id, difficulty, dependencies)
                                }
                            },
                        );
                    }
                });
        } else if page == "Bindings" {
            egui::ScrollArea::vertical()
                .id_salt("trigger-bindings-page")
                .max_height(ui.available_height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    jump = self.trigger_bindings(ui, editor, scene, cell);
                });
        } else if page == "Settings" {
            egui::ScrollArea::vertical()
                .id_salt("trigger-settings-page")
                .max_height(ui.available_height())
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    egui::CollapsingHeader::new(tr!(triggers.color_markers))
                        .id_salt("single-trigger-colors")
                        .show(ui, |ui| {
                            let selected = [self.selected.clone()].into_iter().collect();
                            if let Some(command) =
                                markers::show(ui, editor.document().unwrap(), &selected)
                            {
                                self.apply_marker_command(editor, scene, command);
                            }
                        });
                    self.trigger_advanced(ui, editor, scene);
                    self.trigger_diagnostics(ui, editor, scene);
                    for key in ["Events", "Actions"] {
                        egui::CollapsingHeader::new(key).show(ui, |ui| {
                            ui.text_edit_multiline(self.draft.entry(key.into()).or_default())
                                .accessible_name(format!(
                                    "{key} {}",
                                    tr!(common.raw_text_including_count)
                                ));
                        });
                    }
                });
        } else {
            let event = page != "Actions";
            let target = logic::show(
                ui,
                event,
                self.draft
                    .entry(if event { "Events" } else { "Actions" }.into())
                    .or_default(),
                editor.document().unwrap(),
                scene,
                &mut self.pick,
                &mut self.trigger.logic,
            );
            if let Some(target) = target {
                match target {
                    logic::Target::Definition(kind, id) => {
                        self.open_parameter_definition(editor, scene, kind, id)
                    }
                    logic::Target::Create(kind, row, index) => {
                        let slot = mission::inline::Slot {
                            source_kind: Kind::Trigger,
                            source_id: self.selected.clone(),
                            field: if event { "Events" } else { "Actions" }.into(),
                            row: Some(row),
                            index,
                        };
                        self.begin_inline_creation(editor, scene, slot, kind);
                    }
                    logic::Target::Waypoint(number) => {
                        jump = editor
                            .document()
                            .unwrap()
                            .record_iter()
                            .find(|(_, r)| r.section == "Waypoints" && r.key == number.to_string())
                            .and_then(|(_, r)| r.cell());
                    }
                }
            }
        }
        if self.trigger.organizer.closed {
            self.trigger.organizer.closed = false;
            self.trigger.section = Some("Events");
        }
        jump
    }

    fn apply_marker_command(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        command: markers::Command,
    ) {
        let current = self.selected.clone();
        self.trigger_command(editor, scene, command.history_label(), |doc| {
            command.apply(doc)?;
            Ok(current)
        });
    }

    fn trigger_graph_page(&mut self, ui: &mut egui::Ui, editor: &mut Editor, scene: &MapScene) {
        if let Some(target) = graph::show(ui, editor.document().unwrap(), &mut self.trigger.graph) {
            self.open_graph_target(editor, scene, target);
        }
    }

    fn trigger_reuse_page(&mut self, ui: &mut egui::Ui, editor: &mut Editor, scene: &MapScene) {
        let has_current =
            mission::ids(editor.document().unwrap(), Kind::Trigger).contains(&self.selected);
        let action = egui::ScrollArea::vertical()
            .id_salt("trigger-reuse-page")
            .max_height(ui.available_height())
            .auto_shrink([false, false])
            .show(ui, |ui| {
                reuse::show(
                    ui,
                    editor.document().unwrap(),
                    scene,
                    &mut self.trigger.reuse,
                    has_current,
                )
            })
            .inner;
        if let Some(action) = action {
            self.reuse_action(editor, scene, action);
        }
    }

    fn reuse_action(&mut self, editor: &mut Editor, scene: &MapScene, action: reuse::Action) {
        if !self.settle_trigger(editor, scene) {
            return;
        }
        let result = (|| -> anyhow::Result<()> {
            match action {
                reuse::Action::Import(package, options) => {
                    let id = editor.edit_document(
                        scene,
                        crate::i18n::source!(triggers.import_trigger_logic_package),
                        |doc| package.import(doc, &options),
                    )?;
                    self.selected = id;
                    self.load(editor);
                    self.trigger.section = Some("Events");
                    self.message = tr!(triggers.logic_package_imported_undo_restores_entire).into();
                }
                reuse::Action::SaveTemplate(name) => {
                    let package = mission::portable::Package::export(
                        editor.document().unwrap(),
                        &self.selected,
                    )?;
                    self.trigger.reuse.save(&name, &package)?;
                }
                reuse::Action::Export => {
                    let package = mission::portable::Package::export(
                        editor.document().unwrap(),
                        &self.selected,
                    )?;
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(tr!(triggers.trigger_logic_package), &["r2logic"])
                        .set_file_name("trigger.r2logic")
                        .save_file()
                    {
                        library::export_file(&path, &package.to_bytes()?)?;
                        self.trigger.reuse.message = tr!(triggers.logic_package_exported).into();
                    }
                }
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.trigger.reuse.message = format!("{error:#}");
        }
    }

    fn trigger_advanced(&mut self, ui: &mut egui::Ui, editor: &mut Editor, scene: &MapScene) {
        egui::CollapsingHeader::new(tr!(triggers.advanced_settings_raw_data))
            .id_salt(("trigger-advanced", &self.selected))
            .show(ui, |ui| {
                let raw = self.draft.entry("Triggers".into()).or_default();
                let mut fields = mission::csv(raw);
                if fields.len() >= 8 {
                    let before = fields.clone();
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr!(triggers.difficulty));
                        for (index, label) in [
                            (4, tr!(common.easy)),
                            (5, tr!(common.normal)),
                            (6, tr!(common.hard)),
                        ] {
                            binary_flag(ui, &mut fields[index], label, false);
                        }
                        binary_flag(ui, &mut fields[7], tr!(triggers.transfer_capture), false);
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label(tr!(common.linked_trigger));
                        let choices = choices::references(
                            ui.ctx(),
                            Kind::Trigger,
                            editor.document().unwrap(),
                            &scene.mission_definitions,
                        );
                        crate::completion::reference(
                            ui,
                            ui.make_persistent_id("linked-trigger"),
                            &mut fields[1],
                            &choices,
                            tr!(common.linked_trigger),
                            180.,
                        );
                    });
                    if fields != before {
                        *raw = fields.join(",");
                    }
                }
                ui.label(tr!(triggers.raw_trigger_data));
                ui.text_edit_singleline(raw)
                    .accessible_name(tr!(triggers.raw_trigger_data));
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr!(common.target_id));
                    ui.text_edit_singleline(&mut self.rename_id)
                        .accessible_name(tr!(triggers.target_trigger_id));
                    if ui.button(tr!(common.rename_migrate_references)).clicked() {
                        let (old, new) = (self.selected.clone(), self.rename_id.clone());
                        self.trigger_command(
                            editor,
                            scene,
                            crate::i18n::source!(triggers.rename_trigger),
                            |doc| {
                                mission::graph::rename(doc, Kind::Trigger, &old, &new)?;
                                Ok(new)
                            },
                        );
                    }
                });
                if ui.button(tr!(triggers.delete_trigger_menu)).clicked() {
                    self.trigger.deleting = true;
                }
                if self.trigger.deleting {
                    ui.colored_label(
                        crate::ui_theme::WARNING,
                        tr!(triggers.delete_trigger_unused_tags_existing_map),
                    );
                    ui.horizontal(|ui| {
                        if ui.button(tr!(triggers.confirm_trigger_deletion)).clicked() {
                            let id = self.selected.clone();
                            self.trigger_command(
                                editor,
                                scene,
                                crate::i18n::source!(triggers.delete_trigger),
                                |doc| {
                                    authoring::delete(doc, &id)?;
                                    Ok(mission::ids(doc, Kind::Trigger)
                                        .first()
                                        .cloned()
                                        .unwrap_or_default())
                                },
                            );
                        }
                        if ui.button(tr!(triggers.keep_trigger)).clicked() {
                            self.trigger.deleting = false;
                        }
                    });
                }
            });
    }

    fn trigger_bindings(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) -> Option<Cell> {
        ui.strong(tr!(triggers.value_3_repetition_map_bindings));
        ui.small(tr!(triggers.cells_objects_link_triggers_through_tags));
        let tags = authoring::tags(editor.document().unwrap(), &self.selected);
        if !tags.contains(&self.trigger.tag) {
            self.trigger.tag = tags.first().cloned().unwrap_or_default();
        }
        if tags.is_empty() {
            if ui.button(tr!(triggers.create_linked_tag)).clicked() {
                let id = self.selected.clone();
                self.trigger_command(
                    editor,
                    scene,
                    crate::i18n::source!(triggers.create_trigger_tag),
                    |doc| {
                        authoring::ensure_tag(doc, &id)?;
                        Ok(id)
                    },
                );
            }
            return None;
        }
        let mut jump = None;
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!(triggers.attached_tag));
            egui::ComboBox::from_id_salt("trigger-active-tag")
                .selected_text(&self.trigger.tag)
                .show_ui(ui, |ui| {
                    crate::mission_ui::picker_spacing(ui);
                    for tag in &tags {
                        ui.selectable_value(&mut self.trigger.tag, tag.clone(), tag);
                    }
                });
            let key = format!("Tags/{}", self.trigger.tag);
            if let Some(raw) = self.draft.get_mut(&key) {
                let mut fields = mission::csv(raw);
                if fields.len() >= 3 {
                    let before = fields.clone();
                    let label = repeat_label(&fields[0]);
                    egui::ComboBox::from_id_salt("trigger-repeat")
                        .selected_text(label)
                        .show_ui(ui, |ui| {
                            crate::mission_ui::picker_spacing(ui);
                            for (token, label) in [
                                ("0", tr!(triggers.once)),
                                ("1", tr!(triggers.wait_all_attached_objects)),
                                ("2", tr!(triggers.repeating)),
                            ] {
                                ui.selectable_value(&mut fields[0], token.into(), label);
                            }
                        });
                    if fields != before {
                        *raw = fields.join(",");
                    }
                }
            }
        });
        crate::ui_theme::check(
            ui,
            &mut self.trigger.replace,
            tr!(triggers.replace_existing_bindings),
        );
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr!(triggers.pick_cell_bind)).clicked()
                && self.settle_trigger(editor, scene)
            {
                self.trigger.binding = Some(BindingPick {
                    tag: self.trigger.tag.clone(),
                    object: false,
                    replace: self.trigger.replace,
                });
            }
            if ui.button(tr!(triggers.pick_object_bind)).clicked()
                && self.settle_trigger(editor, scene)
            {
                self.trigger.binding = Some(BindingPick {
                    tag: self.trigger.tag.clone(),
                    object: true,
                    replace: self.trigger.replace,
                });
            }
            if ui
                .add_enabled(
                    cell.is_some(),
                    egui::Button::new(tr!(triggers.bind_current_cell)),
                )
                .clicked()
            {
                let (id, tag, replace) = (
                    self.selected.clone(),
                    self.trigger.tag.clone(),
                    self.trigger.replace,
                );
                self.trigger_command(
                    editor,
                    scene,
                    crate::i18n::source!(triggers.bind_trigger_cell),
                    |doc| {
                        authoring::bind(doc, &tag, cell.unwrap(), None, replace)?;
                        Ok(id)
                    },
                );
            }
            if let Some(object) = editor.selected
                && ui
                    .add_enabled(
                        !editor.object_properties_dirty(),
                        egui::Button::new(tr!(triggers.bind_selected_object)),
                    )
                    .clicked()
            {
                let (id, tag, replace) = (
                    self.selected.clone(),
                    self.trigger.tag.clone(),
                    self.trigger.replace,
                );
                self.trigger_command(
                    editor,
                    scene,
                    crate::i18n::source!(triggers.bind_trigger_object),
                    |doc| {
                        authoring::bind(doc, &tag, cell.unwrap_or([0, 0]), Some(object), replace)?;
                        Ok(id)
                    },
                );
            }
        });
        if self.trigger.binding.is_some() && editor.object_properties_dirty() {
            self.trigger.binding = None;
            self.message = tr!(triggers.finish_cancel_object_property_edit_before).into();
        }
        let report = self
            .audit
            .get(editor.document().unwrap(), &scene.mission_definitions);
        let bindings: Vec<_> = report
            .references
            .iter()
            .filter(|r| {
                r.from.0 == Kind::CellTag
                    && r.to.0 == Kind::Tag
                    && tags
                        .iter()
                        .any(|tag| mission::same_id(Kind::Tag, tag, &r.to.1))
            })
            .collect();
        ui.small(tr!(triggers.count_bindings, count = bindings.len()));
        egui::CollapsingHeader::new(tr!(triggers.view_bindings_locate_targets))
            .id_salt(("trigger-bindings", &self.selected))
            .show(ui, |ui| {
                for reference in bindings {
                    ui.horizontal_wrapped(|ui| {
                        let target = if reference.from.1.starts_with('@') {
                            reference
                                .from
                                .1
                                .strip_prefix('@')
                                .and_then(|s| s.split(':').next())
                                .and_then(|s| s.parse().ok())
                                .and_then(|id| editor.document().unwrap().record(id))
                                .map(|r| {
                                    format!("{} {}", crate::labels::field(&r.section), r.type_id())
                                })
                                .unwrap_or_else(|| tr!(common.objects).into())
                        } else {
                            tr!(triggers.cell).into()
                        };
                        let coordinates = reference
                            .cell
                            .map(|at| format!("({}, {})", at[0], at[1]))
                            .unwrap_or_default();
                        let label = format!("{target} {coordinates} → {}", reference.to.1);
                        if ui.link(label).clicked() {
                            jump = reference.cell;
                        }
                        let object = reference
                            .from
                            .1
                            .strip_prefix('@')
                            .and_then(|s| s.split(':').next())
                            .and_then(|s| s.parse::<u64>().ok());
                        let can_unbind = object.is_none_or(|id| {
                            editor.selected != Some(id) || !editor.object_properties_dirty()
                        });
                        if ui
                            .add_enabled(can_unbind, egui::Button::new(tr!(triggers.unbind)))
                            .on_disabled_hover_text(tr!(
                                mission.finish_cancel_mission_property_input_finish
                            ))
                            .clicked()
                        {
                            let reference = reference.clone();
                            let id = self.selected.clone();
                            self.trigger_command(
                                editor,
                                scene,
                                crate::i18n::source!(triggers.remove_trigger_binding),
                                |doc| {
                                    if !reference.from.1.starts_with('@') {
                                        doc.set_ini("CellTags", &reference.from.1, None)?;
                                    } else {
                                        let object = object.context(tr!(
                                            triggers.invalid_object_reference_format
                                        ))?;
                                        let record = doc
                                            .record(object)
                                            .context(tr!(common.object_does_not_exist))?;
                                        let column = match record.section.as_str() {
                                            "Structures" => 6,
                                            "Infantry" => 8,
                                            "Units" | "Aircraft" => 7,
                                            _ => anyhow::bail!(tr!(
                                                triggers.object_does_not_support_tags
                                            )),
                                        };
                                        let record = record.patched(&[(column, "None".into())])?;
                                        doc.set(
                                            ra2_map_document::document::Target::Record(object),
                                            Some(Value::Record(record)),
                                        )?;
                                    }
                                    Ok(id)
                                },
                            );
                        }
                    });
                }
            });
        jump
    }

    fn trigger_diagnostics(&mut self, ui: &mut egui::Ui, editor: &mut Editor, scene: &MapScene) {
        let report = self
            .audit
            .get(editor.document().unwrap(), &scene.mission_definitions);
        let tags = authoring::tags(editor.document().unwrap(), &self.selected);
        let diagnostics: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| {
                (d.issue.kind == Kind::Trigger
                    && mission::same_id(Kind::Trigger, &d.issue.id, &self.selected))
                    || (d.issue.kind == Kind::Tag && tags.contains(&d.issue.id))
            })
            .collect();
        egui::CollapsingHeader::new(tr!(
            triggers.trigger_diagnostics_count_items,
            count = diagnostics.len()
        ))
        .id_salt(("trigger-diagnostics", &self.selected))
        .default_open(
            diagnostics
                .iter()
                .any(|d| d.severity == mission::Severity::Error),
        )
        .show(ui, |ui| {
            for diagnostic in diagnostics {
                let color = match diagnostic.severity {
                    mission::Severity::Error => crate::ui_theme::ERROR,
                    mission::Severity::Warning => crate::ui_theme::ACCENT,
                    mission::Severity::Capability => crate::ui_theme::BLUE,
                };
                if ui
                    .link(
                        egui::RichText::new(format!(
                            "[{}] {} · {}",
                            crate::i18n::text(diagnostic.severity.label()),
                            diagnostic.field,
                            diagnostic.issue.message
                        ))
                        .color(color),
                    )
                    .clicked()
                {
                    self.trigger.section = match diagnostic.field.as_str() {
                        "Events" => Some("Events"),
                        "Actions" => Some("Actions"),
                        "Tags" => Some("Bindings"),
                        _ => None,
                    };
                }
            }
        });
        egui::CollapsingHeader::new(tr!(triggers.reference_navigation))
            .id_salt(("trigger-references", &self.selected))
            .show(ui, |ui| {
                let current = (Kind::Trigger, self.selected.clone());
                for reference in report
                    .references
                    .iter()
                    .filter(|r| r.from == current || r.to == current)
                {
                    let target =
                        if reference.from.0 == Kind::Trigger && reference.from.1 == self.selected {
                            &reference.to
                        } else {
                            &reference.from
                        };
                    if ui
                        .link(format!(
                            "{} {} · {}",
                            crate::i18n::text(target.0.label()),
                            target.1,
                            reference.field_label()
                        ))
                        .clicked()
                        && self.settle_trigger(editor, scene)
                    {
                        self.navigate(editor, target.0, target.1.clone());
                        break;
                    }
                }
            });
    }

    pub(crate) fn binding_pick(&self) -> bool {
        self.trigger.binding.is_some()
    }

    pub(super) fn show_binding_pick(&mut self, ctx: &egui::Context) {
        crate::ui_theme::window(
            ctx,
            tr!(triggers.bind_trigger_map),
            "trigger-binding-pick",
            egui::vec2(440., 170.),
        )
        .show(ctx, |ui| {
            control_spacing(ui);
            if let Some(pick) = &self.trigger.binding {
                ui.label(if pick.object {
                    tr!(triggers.click_building_infantry_vehicle_aircraft)
                } else {
                    tr!(triggers.click_cell_bind_return_trigger)
                });
                ui.small(format!("{} → {}", pick.tag, self.selected));
            }
            crate::ui_theme::check(
                ui,
                &mut self.trigger.continuous,
                tr!(triggers.bind_multiple_targets_esc_finish),
            );
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            if ui.button(tr!(triggers.cancel_binding)).clicked()
                || ctx.input(|i| i.key_pressed(egui::Key::Escape))
            {
                self.trigger.binding = None;
            }
        });
    }

    pub(crate) fn bind_canvas(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        at: Cell,
        marker: Option<u64>,
    ) {
        let Some(pick) = self.trigger.binding.clone() else {
            return;
        };
        let Some((document, state)) = editor.document().map(|doc| (doc.id, doc.state_id)) else {
            return;
        };
        if (document, state) != (self.document, self.state) {
            self.message = tr!(triggers.document_changed_return_trigger_start).into();
            self.trigger.binding = None;
            return;
        }
        if pick.object && marker.is_none() {
            self.message = tr!(triggers.click_object_marker_supports_tags).into();
            return;
        }
        if editor.object_properties_dirty() {
            self.message = tr!(triggers.finish_object_property_edit_first).into();
            return;
        }
        let tag = pick.tag.clone();
        let result = editor.edit_document(
            scene,
            crate::i18n::source!(triggers.bind_trigger_map),
            |doc| {
                authoring::bind(
                    doc,
                    &tag,
                    at,
                    if pick.object { marker } else { None },
                    pick.replace,
                )
            },
        );
        match result {
            Ok(()) => {
                if pick.object && marker == editor.selected {
                    // The dirty-property guard above makes reloading safe.
                    editor.select(marker);
                }
                self.load(editor);
                if self.trigger.continuous {
                    self.trigger.binding = Some(pick);
                    self.message = tr!(triggers.target_bound_click_another_target_press).into();
                } else {
                    self.message = tr!(triggers.bound_map_undo_change).into();
                }
            }
            Err(error) => self.message = format!("{error:#}"),
        }
    }
}

fn binary_flag(ui: &mut egui::Ui, token: &mut String, label: &str, invert: bool) {
    let mut checked = (token != "0") != invert;
    if crate::ui_theme::check(ui, &mut checked, label).changed() {
        *token = if checked != invert { "1" } else { "0" }.into();
    }
}
fn repeat_label(token: &str) -> &str {
    match token {
        "0" => tr!(triggers.once),
        "1" => tr!(triggers.wait_all_attached_objects),
        "2" => tr!(triggers.repeating),
        _ => token,
    }
}
#[cfg(test)]
fn matches_search(doc: &MapDocument, id: &str, query: &str) -> bool {
    browser::search_text(doc, id).contains(&query.trim().to_lowercase())
}
/// The same searchable catalog is used when adding and changing an instruction.
pub(super) fn opcode_picker(
    ui: &mut egui::Ui,
    event: bool,
    title: &str,
    current: Option<i32>,
) -> Option<i32> {
    let mut selected = None;
    let input_id = ui.make_persistent_id("opcode-query-input");
    let response = egui::ComboBox::from_id_salt("opcode-picker")
        .selected_text(title)
        .width(if current.is_none() && ui.available_width() < 580. {
            140.
        } else {
            220.
        })
        .height(300.)
        .show_ui(ui, |ui| {
            crate::mission_ui::picker_spacing(ui);
            let filter_id = ui.make_persistent_id("opcode-search");
            let mut filter =
                ui.data_mut(|data| data.get_temp::<String>(filter_id).unwrap_or_default());
            ui.add(
                crate::ui_theme::search(
                    &mut filter,
                    tr!(triggers.search_name_id_parameter_description),
                )
                .id(input_id)
                .desired_width(f32::INFINITY),
            )
            .accessible_name(if event {
                tr!(triggers.search_events)
            } else {
                tr!(triggers.search_actions)
            });
            let common: &[i32] = if event {
                &[13, 1, 7, 36, 37, 8, 14]
            } else {
                &[7, 80, 67, 68, 11, 56, 57, 53, 54, 22]
            };
            let mut specs: Vec<_> = mission::schema::opcodes(event).collect();
            specs.sort_by_key(|spec| (!common.contains(&spec.id), spec.id));
            let accept = !filter.trim().is_empty() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut last_group = None;
            let mut matches = 0;
            for spec in specs
                .into_iter()
                .filter(|spec| opcode_matches(spec, &filter))
            {
                let group = common.contains(&spec.id);
                if last_group != Some(group) {
                    ui.weak(if group {
                        tr!(triggers.common)
                    } else {
                        tr!(triggers.all_instructions)
                    });
                    last_group = Some(group);
                }
                matches += 1;
                if accept && matches == 1 {
                    selected = Some(spec.id);
                }
                if ui
                    .selectable_label(
                        current == Some(spec.id),
                        format!("{} · {}", spec.id, crate::i18n::text(spec.name)),
                    )
                    .on_hover_text(crate::i18n::text(spec.hint))
                    .clicked()
                {
                    selected = Some(spec.id);
                }
            }
            if matches == 0 {
                ui.weak(tr!(triggers.no_matching_instructions));
            }
            ui.data_mut(|data| data.insert_temp(filter_id, filter));
        });
    if response.response.clicked() && response.inner.is_some() {
        ui.memory_mut(|memory| memory.request_focus(input_id));
    }
    response.response.accessible_name(title);
    if selected.is_some() {
        egui::Popup::close_all(ui.ctx());
    }
    selected
}
fn opcode_matches(spec: &mission::schema::Opcode, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    format!(
        "{} {} {} {} {} {}",
        spec.id,
        spec.name,
        crate::i18n::text(spec.name),
        spec.hint,
        crate::i18n::text(spec.hint),
        spec.parameters
            .iter()
            .map(|p| crate::i18n::text(p.label))
            .collect::<Vec<_>>()
            .join(" ")
    )
    .to_lowercase()
    .contains(&query)
}

use anyhow::Context as _;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod agent_graph_tests {
    use super::*;
    fn fixture() -> (Editor, MapScene, std::path::PathBuf) {
        let (mut editor, _, root) = crate::test_support::editor();
        let scene = crate::test_support::terrain_scene();
        editor.attach(&scene);
        let doc = editor.document_mut_for_test().unwrap();
        for (id, linked) in [("GRAPH_A", "<none>"), ("GRAPH_B", "<none>")] {
            doc.set_ini(
                "Triggers",
                id,
                Some(format!("Neutral,{linked},{id},0,1,1,1,0").into_bytes()),
            )
            .unwrap();
            doc.set_ini("Events", id, Some(b"0".to_vec())).unwrap();
            doc.set_ini("Actions", id, Some(b"0".to_vec())).unwrap();
        }
        doc.set_ini("VariableNames", "7", Some(b"Ready,0".to_vec()))
            .unwrap();
        let actions =
            mission::encode_list(&[mission::action(22, "GRAPH_B"), mission::action(56, "7")]);
        doc.set_ini("Actions", "GRAPH_A", Some(actions.into_bytes()))
            .unwrap();
        editor.commit(&scene, "Graph test fixture");
        (editor, scene, root)
    }
    #[test]
    fn explicit_graph_show_never_discards_unfinished_mission_fields() {
        use ra2_map_mcp::contracts::GraphOperation;
        let (mut editor, scene, root) = fixture();
        let mut ui = MissionUi::default();
        ui.draft.insert("Name".into(), "Unfinished".into());
        let before = ui.agent_graph_state(editor.document().unwrap());
        let draft = ui.draft.clone();
        assert!(
            ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Show)
                .is_err()
        );
        assert_eq!(ui.agent_graph_state(editor.document().unwrap()), before);
        assert_eq!(ui.draft, draft);
        ui.draft.clear();
        ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Show)
            .unwrap();
        let shown = ui.agent_graph_state(editor.document().unwrap());
        assert_eq!(shown["window_open"], true);
        assert_eq!(shown["graph_page_open"], true);
        assert_eq!(shown["snapshot_id"], before["snapshot_id"]);
        let ctx = egui::Context::default();
        crate::test_support::run_ui(&ctx, egui::RawInput::default(), |_ui| {
            ui.show(&ctx, &mut editor, &scene, None, &root);
        });
        let after_frame = ui.agent_graph_state(editor.document().unwrap());
        assert_eq!(after_frame["graph_page_open"], true);
        assert_eq!(after_frame["snapshot_id"], shown["snapshot_id"]);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn graph_navigation_opens_actual_definition_and_source_row_then_returns_read_only() {
        use ra2_map_mcp::contracts::{
            GraphIdentity, GraphIndex, GraphKind, GraphNode, GraphOperation, GraphPage,
            MissionGraphState,
        };
        let (mut editor, scene, root) = fixture();
        let mut ui = MissionUi::default();
        let bytes = editor.document().unwrap().snapshot().bytes().unwrap();
        let history = editor.document().unwrap().history_token(false);
        ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Show)
            .unwrap();
        let snapshot = ui.agent_graph_state(editor.document().unwrap());
        let pages = ui
            .agent_graph_pages(
                editor.document().unwrap(),
                &MissionGraphState {
                    nodes: None,
                    edges: Some(GraphPage {
                        snapshot_id: snapshot["snapshot_id"].as_str().unwrap().into(),
                        offset: 0,
                        limit: 10,
                    }),
                },
            )
            .unwrap();
        let source = pages["edges_page"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["source"]["row"] == 1)
            .unwrap();
        ui.agent_graph_navigation(
            &mut editor,
            &scene,
            &GraphOperation::OpenDefinition {
                node: GraphNode::Identity(GraphIdentity {
                    kind: GraphKind::Variable,
                    id: "7".into(),
                }),
            },
        )
        .unwrap();
        assert_eq!(ui.kind, Kind::Variable);
        assert_eq!(ui.selected, "7");
        assert!(ui.can_go_back());
        ui.agent_graph_navigation(
            &mut editor,
            &scene,
            &GraphOperation::LocateSource {
                edge: GraphIndex {
                    snapshot_id: snapshot["snapshot_id"].as_str().unwrap().into(),
                    index: source["index"].as_u64().unwrap() as u32,
                },
            },
        )
        .unwrap();
        assert_eq!(ui.kind, Kind::Trigger);
        assert_eq!(ui.selected, "GRAPH_A");
        assert_eq!(ui.trigger.section, Some("Actions"));
        assert_eq!(ui.trigger.logic.selected[1], 1);
        let ctx = egui::Context::default();
        crate::test_support::run_ui(&ctx, egui::RawInput::default(), |_ui| {
            ui.show(&ctx, &mut editor, &scene, None, &root);
        });
        assert_eq!(ui.trigger.section, Some("Actions"));
        assert_eq!(ui.trigger.logic.selected[1], 1);
        ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Back)
            .unwrap();
        assert_eq!(ui.kind, Kind::Variable);
        assert_eq!(ui.selected, "7");
        let before = ui.agent_graph_state(editor.document().unwrap());
        assert!(
            ui.agent_graph_navigation(
                &mut editor,
                &scene,
                &GraphOperation::LocateSource {
                    edge: GraphIndex {
                        snapshot_id: "old".into(),
                        index: 0
                    }
                }
            )
            .is_err()
        );
        assert_eq!(ui.agent_graph_state(editor.document().unwrap()), before);
        ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Show)
            .unwrap();
        assert_eq!(ui.kind, Kind::Trigger);
        assert!(!ui.dirty());
        ui.agent_graph_navigation(
            &mut editor,
            &scene,
            &GraphOperation::OpenDefinition {
                node: GraphNode::Identity(GraphIdentity {
                    kind: GraphKind::Trigger,
                    id: "GRAPH_B".into(),
                }),
            },
        )
        .unwrap();
        assert_eq!(ui.trigger.section, Some("Events"));
        assert_eq!(ui.selected, "GRAPH_B");
        let clean = ui.agent_graph_state(editor.document().unwrap());
        ui.trigger.binding = Some(BindingPick {
            tag: "tag".into(),
            object: true,
            replace: false,
        });
        assert!(
            ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Hide)
                .is_err()
        );
        ui.trigger.binding = None;
        assert_eq!(ui.agent_graph_state(editor.document().unwrap()), clean);
        ui.agent_graph_navigation(&mut editor, &scene, &GraphOperation::Hide)
            .unwrap();
        assert!(!ui.open);
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        assert_eq!(editor.document().unwrap().history_token(false), history);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
