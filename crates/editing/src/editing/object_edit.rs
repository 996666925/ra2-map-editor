//! Object forms patch selected CSV columns and preserve every other byte.
use super::*;
use crate::i18n::tr;
use ra2_map_document::object_properties::{self, Kind};
use ra2_map_document::{startup_garrison, startup_owner};
mod agent_drafts;
mod draft;
pub(crate) mod plan;
pub(crate) use draft::Draft;

impl Editor {
    pub fn check_property_draft(&mut self) -> bool {
        if !self.object_properties_dirty() {
            return true;
        }
        self.status = if self.property_error.is_empty() {
            tr!(editing.finish_property_input_first_correct_invalid).into()
        } else {
            self.property_error.clone()
        };
        false
    }
    pub fn object_properties_dirty(&self) -> bool {
        self.property_draft.is_dirty(
            self.session.document.as_ref(),
            self.selected.and_then(|id| self.records.get(&id)),
        )
    }
    pub fn select_from_canvas(&mut self, id: Option<u64>) -> bool {
        if self.selected != id && !self.check_property_draft() {
            return false;
        }
        if self.selected != id {
            self.select(id);
        }
        true
    }
    pub fn select(&mut self, id: Option<u64>) {
        self.selected = id;
        self.property_error.clear();
        self.property_completion = Default::default();
        self.property_draft.load(
            self.session.document.as_ref(),
            id.and_then(|id| self.records.get(&id)),
        );
    }
    pub fn finish_property_edit(&mut self, ctx: &egui::Context, scene: &MapScene) {
        self.finish_property_edit_inner(ctx, scene, false);
    }
    pub fn finish_property_for_save(&mut self, ctx: &egui::Context, scene: &MapScene) {
        self.finish_property_edit_inner(ctx, scene, true);
    }
    fn finish_property_edit_inner(&mut self, ctx: &egui::Context, scene: &MapScene, save: bool) {
        if !self.gesture_active()
            && self.object_properties_dirty()
            && (save
                || ctx.input(|i| i.viewport().close_requested())
                || self.property_completion.ready(ctx))
            && let Some((id, record)) = self
                .selected
                .and_then(|id| self.records.get(&id).cloned().map(|r| (id, r)))
        {
            match self.apply_object_properties(scene, &record, id) {
                Ok(()) => self.status = tr!(editing.properties_applied_automatically_undone).into(),
                Err(error) => {
                    self.property_error =
                        tr!(common.not_applied_error, error = format!("{error:#}"));
                    self.status = self.property_error.clone();
                }
            }
        }
        self.property_completion.observe(ctx);
    }
    pub(super) fn houses(&self, scene: &MapScene) -> Vec<String> {
        let mut houses = BTreeSet::from(["Neutral".to_owned(), "Special".to_owned()]);
        if let Some(doc) = &self.session.document {
            houses.extend(ra2_map_document::mission::ids(
                doc,
                ra2_map_document::mission::Kind::House,
            ));
            for r in self.records.values().filter(|r| {
                matches!(
                    r.section.as_str(),
                    "Structures" | "Units" | "Infantry" | "Aircraft"
                )
            }) {
                if let Some(owner) = r.fields().first() {
                    houses.insert(owner.clone());
                }
            }
        }
        for name in scene
            .catalog
            .rules
            .section_or_empty("Countries")
            .registry_ids()
        {
            houses.insert(name.to_owned());
        }
        houses.into_iter().filter(|s| !s.is_empty()).collect()
    }
    pub(super) fn house_picker(ui: &mut egui::Ui, id: &str, value: &mut String, houses: &[String]) {
        egui::ComboBox::from_id_salt(id)
            .selected_text(value.as_str())
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for house in houses {
                    ui.selectable_value(value, house.clone(), house);
                }
            })
            .response
            .accessible_name(tr!(common.house));
        let choices: Vec<_> = houses
            .iter()
            .map(|house| (house.clone(), house.clone()))
            .collect();
        crate::completion::reference(
            ui,
            ui.make_persistent_id((id, "text")),
            value,
            &choices,
            tr!(editing.house_id),
            ui.available_width(),
        );
    }
    pub(super) fn apply_object_properties(
        &mut self,
        scene: &MapScene,
        r: &Record,
        id: u64,
    ) -> Result<()> {
        if r.section == "Waypoints" {
            self.session
                .document
                .as_mut()
                .context(tr!(common.no_map))?
                .renumber_waypoint(id, self.property_draft.waypoint)?;
            self.commit(scene, crate::i18n::source!(editing.change_waypoint_number));
            self.select(Some(id));
            // Clicking a marker arms move mode; completing a property edit
            // ends that preview so Ctrl+Z immediately undoes the renumbering.
            if self.tool == Tool::Move {
                self.cancel_active(scene);
            }
            return Ok(());
        }
        let doc = self.session.document.as_mut().context(tr!(common.no_map))?;
        let plan = plan::Plan::prepare(
            doc,
            scene,
            r,
            id,
            &self.property_draft,
            self.allow_overlap,
            self.auto_walls,
        )?;
        plan.apply(doc, scene)?;
        self.commit(
            scene,
            crate::i18n::source!(editing.change_object_properties),
        );
        self.select(Some(id));
        Ok(())
    }
    fn garrison_properties(&mut self, ui: &mut egui::Ui, scene: &MapScene, record: &Record) {
        let Some(doc) = &self.session.document else {
            return;
        };
        if startup_garrison::has_legacy_script(doc, record)
            && ui
                .add_enabled(
                    !self.object_properties_dirty(),
                    egui::Button::new(tr!(editing.update_garrison_script)),
                )
                .clicked()
        {
            let result = startup_garrison::update_legacy_script(
                self.session.document.as_mut().unwrap(),
                record,
            );
            match result {
                Ok(true) => {
                    self.commit(scene, crate::i18n::source!(editing.update_garrison_script))
                }
                Ok(false) => {}
                Err(error) => self.property_error = format!("{error:#}"),
            }
        }
        let count = garrison_capacity(scene, &self.property_draft.type_id);
        if count.is_none() && self.property_draft.startup_garrison.is_none() {
            return;
        }
        let mut enabled = self.property_draft.startup_garrison.is_some();
        let candidates = scene.catalog.object_types.get("Infantry");
        let default = candidates.and_then(|types| {
            ["E1", "E2"]
                .into_iter()
                .find(|id| can_garrison(scene, id))
                .or_else(|| {
                    types
                        .iter()
                        .map(String::as_str)
                        .find(|id| can_garrison(scene, id))
                })
        });
        let can_enable = count.is_some()
            && default.is_some()
            && self
                .property_draft
                .startup_owner
                .is_none_or(|slot| slot < 8);
        if ui
            .add_enabled(
                enabled || can_enable,
                egui::Checkbox::new(&mut enabled, tr!(editing.fill_garrison_mission_start)),
            )
            .changed()
        {
            self.property_draft.startup_garrison = if enabled {
                default.map(str::to_owned)
            } else {
                None
            };
        }
        if let Some(infantry) = &mut self.property_draft.startup_garrison {
            let label = |id: &str| {
                if crate::i18n::selected_language() == crate::i18n::Language::Chinese {
                    let name = scene.catalog.object_name_zh(id);
                    if name != id {
                        return format!("{name} · {id}");
                    }
                }
                scene.catalog.object_label(id).into_owned()
            };
            egui::ComboBox::from_id_salt("startup-garrison-infantry")
                .selected_text(label(infantry))
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for id in candidates
                        .into_iter()
                        .flatten()
                        .filter(|id| can_garrison(scene, id))
                    {
                        ui.selectable_value(infantry, id.clone(), label(id));
                    }
                })
                .response
                .accessible_name(tr!(editing.garrison_infantry));
            if let Some(count) = count {
                ui.small(tr!(
                    editing.dispatch_count_infantry_mission_start_they,
                    count = count
                ));
            }
        }
    }

    pub fn selection_properties(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let Some(r) = self.selected.and_then(|id| self.records.get(&id).cloned()) else {
            return;
        };
        let type_id = r.type_id();
        crate::ui_theme::field(
            ui,
            tr!(editing.object_type),
            if r.section == "Waypoints" {
                std::borrow::Cow::Borrowed(type_id.as_str())
            } else {
                scene.catalog.object_label(&type_id)
            },
        );
        crate::ui_theme::field(ui, tr!(editing.record_id), &r.key);
        if let Some(at) = r.cell() {
            crate::ui_theme::field(
                ui,
                tr!(editing.coordinates),
                format!("{}, {}", at[0], at[1]),
            );
        }
        ui.small(tr!(editing.changes_apply_enter_focus_loss_text));
        if r.section == "Waypoints" {
            crate::form_edit::number(
                ui,
                egui::DragValue::new(&mut self.property_draft.waypoint)
                    .range(0..=ra2_map_document::mission::schema::MAX_WAYPOINT_INDEX)
                    .prefix(tr!(editing.waypoint_number_field)),
                tr!(editing.waypoint_number),
            );
            ui.small(tr!(editing.waypoint_number_changes_check_player_starts));
        } else {
            ui.label(tr!(common.type_label));
            let types: Vec<_> = scene
                .catalog
                .object_types
                .get(&r.section)
                .into_iter()
                .flatten()
                .map(|id| (id.clone(), scene.catalog.object_label(id).into_owned()))
                .collect();
            crate::completion::reference(
                ui,
                ui.make_persistent_id("object-type"),
                &mut self.property_draft.type_id,
                &types,
                tr!(editing.object_type_id),
                ui.available_width(),
            );
            ui.small(scene.catalog.object_name(&self.property_draft.type_id));
            if !matches!(r.section.as_str(), "Terrain" | "Smudge") {
                let houses = self.houses(scene);
                ui.label(tr!(common.house));
                ui.add_enabled_ui(self.property_draft.startup_owner.is_none(), |ui| {
                    Self::house_picker(ui, "object-owner", &mut self.property_draft.owner, &houses);
                });
                if let Some(doc) = &self.session.document {
                    ui.label(tr!(editing.starting_owner));
                    ui.add_enabled_ui(startup_owner::available(doc, &r), |ui| {
                        egui::ComboBox::from_id_salt("object-startup-owner")
                            .selected_text(self.property_draft.startup_owner.map_or_else(
                                || tr!(editing.keep_house).into(),
                                |slot| tr!(editing.player_waypoint_slot, slot = slot),
                            ))
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.property_draft.startup_owner,
                                    None,
                                    tr!(editing.keep_house),
                                );
                                for slot in ra2_map_document::player_starts::from_document(doc) {
                                    ui.selectable_value(
                                        &mut self.property_draft.startup_owner,
                                        Some(slot),
                                        tr!(editing.player_waypoint_slot, slot = slot),
                                    );
                                }
                            })
                            .response
                            .accessible_name(tr!(editing.starting_owner));
                    });
                    if startup_owner::available(doc, &r) {
                        ui.small(tr!(editing.transfers_neutral_human_ai_start_remains));
                    } else {
                        ui.small(tr!(editing.object_tag_use_mission_triggers_set));
                    }
                }
                if r.section == "Structures" && self.property_draft.type_id == type_id {
                    self.garrison_properties(ui, scene, &r);
                    ui.checkbox(
                        &mut self.property_draft.derelict,
                        tr!(editing.vera_derelict_building),
                    )
                    .on_hover_text(tr!(editing.retain_random_map_derelict_origin_so));
                }
                ui.add(
                    egui::Slider::new(&mut self.property_draft.health, 0..=256)
                        .text(tr!(editing.health)),
                );
                ui.add(
                    egui::Slider::new(&mut self.property_draft.facing, 0..=255)
                        .text(tr!(common.facing)),
                );
                egui::CollapsingHeader::new(tr!(editing.type_specific_properties))
                    .id_salt("object-type-properties")
                    .default_open(true)
                    .show(ui, |ui| {
                        for field in object_properties::fields(&r.section) {
                            if Some(field.index) == startup_owner::tag_column(&r.section)
                                && self
                                    .session
                                    .document
                                    .as_ref()
                                    .is_some_and(|doc| startup_owner::get(doc, &r).is_some())
                            {
                                ui.label(tr!(editing.tag_managed_automatically_starting_ownership));
                                continue;
                            }
                            let Some(value) = self.property_draft.extra.get_mut(&field.index)
                            else {
                                continue;
                            };
                            match field.kind {
                                Kind::Flag => {
                                    let mut enabled = value.parse::<i32>().is_ok_and(|n| n != 0);
                                    if ui
                                        .checkbox(&mut enabled, crate::i18n::text(field.name))
                                        .changed()
                                    {
                                        *value = if enabled { "1" } else { "0" }.into();
                                    }
                                }
                                Kind::Number(min, max) => {
                                    let mut n = value.parse::<i32>().unwrap_or(min);
                                    if crate::form_edit::number(
                                        ui,
                                        egui::DragValue::new(&mut n)
                                            .range(min..=max)
                                            .prefix(format!("{}  ", crate::i18n::text(field.name))),
                                        crate::i18n::text(field.name),
                                    )
                                    .changed()
                                    {
                                        *value = n.to_string();
                                    }
                                }
                                Kind::Text => {
                                    ui.label(crate::i18n::text(field.name));
                                    ui.text_edit_singleline(value)
                                        .accessible_name(crate::i18n::text(field.name));
                                }
                            }
                        }
                    });
            }
            ui.checkbox(
                &mut self.allow_overlap,
                tr!(editing.allow_overlapping_objects),
            );
        }
        self.finish_property_edit(ui.ctx(), scene);
        if !self.property_error.is_empty() {
            ui.colored_label(crate::ui_theme::ACCENT, &self.property_error);
        }
        if r.section != "Waypoints"
            && ui
                .add_enabled(
                    !self.object_properties_dirty(),
                    egui::Button::new(tr!(editing.clone_object_ctrl_d)),
                )
                .on_disabled_hover_text(tr!(editing.finish_cancel_property_input_first))
                .clicked()
        {
            self.tool = Tool::Clone;
        }
        if ui.button(tr!(editing.delete_selection)).clicked() {
            self.delete(scene);
        }
    }
}

fn garrison_capacity(scene: &MapScene, id: &str) -> Option<u16> {
    let rules = scene.catalog.rules.section(id)?;
    let count = rules.read_int("MaxNumberOccupants", 0);
    (rules.read_bool("CanBeOccupied", false)
        && (1..=i32::from(startup_garrison::MAX_COUNT)).contains(&count))
    .then_some(count as u16)
}

fn can_garrison(scene: &MapScene, id: &str) -> bool {
    scene
        .catalog
        .object_types
        .get("Infantry")
        .is_some_and(|types| types.iter().any(|kind| kind == id))
        && scene
            .catalog
            .rules
            .section_or_empty(id)
            .read_bool("Occupier", false)
}
