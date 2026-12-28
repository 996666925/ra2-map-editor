//! Object and waypoint controls for the map inspector.
use super::*;
use crate::ui_theme as theme;

fn row(ui: &mut egui::Ui, name: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        // Leave enough room for a value even with long English field names.
        let width = (ui.available_width() * 0.38).clamp(76., 100.);
        ui.allocate_ui_with_layout(
            egui::vec2(width, ui.spacing().interact_size.y),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.set_width(width);
                ui.add(egui::Label::new(egui::RichText::new(name).color(theme::MUTED)).wrap());
            },
        );
        add(ui);
    });
}

fn summary(ui: &mut egui::Ui, scene: &MapScene, record: &Record) {
    let id = record.type_id();
    let title = if record.section == "Waypoints" {
        tr!(common.waypoint_number, start = record.key)
    } else {
        scene.catalog.object_label(&id).into_owned()
    };
    ui.add(egui::Label::new(egui::RichText::new(&title).strong().color(theme::BLUE)).truncate())
        .on_hover_text(format!("{} · {title}", tr!(editing.object_type)));
    ui.horizontal(|ui| {
        if let Some([x, y]) = record.cell() {
            ui.monospace(format!("X {x}   Y {y}"))
                .on_hover_text(tr!(editing.coordinates));
        }
        if record.section != "Waypoints" {
            theme::right_to_left(ui, |ui| {
                ui.add(
                    egui::Label::new(egui::RichText::new(format!("#{}", record.key)).weak())
                        .truncate(),
                )
                .on_hover_text(format!(
                    "{} · {}",
                    tr!(editing.record_id),
                    record.key
                ));
            });
        }
    });
}

impl Editor {
    pub fn selection_properties(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let Some(record) = self.selected.and_then(|id| self.records.get(&id).cloned()) else {
            return;
        };
        let waypoint = record.section == "Waypoints";
        summary(ui, scene, &record);
        ui.separator();
        if waypoint {
            crate::form_edit::number(
                ui,
                egui::DragValue::new(&mut self.property_draft.waypoint)
                    .range(0..=ra2_map_document::mission::schema::MAX_WAYPOINT_INDEX)
                    .prefix(tr!(editing.waypoint_number_field)),
                tr!(editing.waypoint_number),
            );
            ui.weak(tr!(editing.waypoint_number_changes_check_player_starts));
        } else {
            self.object_type_field(ui, scene, &record);
            if !matches!(record.section.as_str(), "Terrain" | "Smudge") {
                self.owner_fields(ui, scene, &record);
                row(ui, tr!(editing.health), |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 46.).clamp(48., 220.);
                    ui.add(egui::Slider::new(&mut self.property_draft.health, 0..=256))
                        .accessible_name(tr!(editing.health));
                });
                row(ui, tr!(common.facing), |ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() - 46.).clamp(48., 220.);
                    ui.add(egui::Slider::new(&mut self.property_draft.facing, 0..=255))
                        .accessible_name(tr!(common.facing));
                });
                if record.section == "Structures" && self.property_draft.type_id == record.type_id()
                {
                    self.garrison_properties(ui, scene, &record);
                    crate::ui_theme::check(
                        ui,
                        &mut self.property_draft.derelict,
                        tr!(editing.vera_derelict_building),
                    )
                    .on_hover_text(tr!(editing.retain_random_map_derelict_origin_so));
                }
                ui.separator();
                egui::CollapsingHeader::new(tr!(editing.type_specific_properties))
                    .id_salt("object-type-properties")
                    .default_open(true)
                    .show_unindented(ui, |ui| self.extra_fields(ui, &record));
            }
        }
        self.finish_property_edit(ui.ctx(), scene);
        if !self.property_error.is_empty() {
            ui.colored_label(theme::WARNING, &self.property_error);
        }
        ui.separator();
        ui.add(
            egui::Label::new(
                egui::RichText::new(tr!(triggers.changes_apply_automatically_undo_redo))
                    .small()
                    .weak(),
            )
            .wrap(),
        )
        .on_hover_text(tr!(editing.changes_apply_enter_focus_loss_text));
        if !waypoint {
            crate::ui_theme::check(
                ui,
                &mut self.allow_overlap,
                tr!(editing.allow_overlapping_objects),
            );
        }
        ui.horizontal(|ui| {
            if !waypoint
                && ui
                    .add_enabled(
                        !self.object_properties_dirty(),
                        egui::Button::new(tr!(editing.clone_object)),
                    )
                    .accessible_name(tr!(editing.clone_object_ctrl_d))
                    .on_hover_text(tr!(editing.clone_object_ctrl_d))
                    .on_disabled_hover_text(tr!(editing.finish_cancel_property_input_first))
                    .clicked()
            {
                self.tool = Tool::Clone;
            }
            theme::right_to_left(ui, |ui| {
                if ui
                    .button(
                        egui::RichText::new(tr!(common.delete)).color(ui.visuals().error_fg_color),
                    )
                    .accessible_name(tr!(editing.delete_selection))
                    .on_hover_text(tr!(editing.delete_selection))
                    .clicked()
                {
                    self.delete(scene);
                }
            });
        });
    }

    fn object_type_field(&mut self, ui: &mut egui::Ui, scene: &MapScene, record: &Record) {
        let types: Vec<_> = scene
            .catalog
            .object_types
            .get(&record.section)
            .into_iter()
            .flatten()
            .map(|id| (id.clone(), scene.catalog.object_label(id).into_owned()))
            .collect();
        row(ui, tr!(common.type_label), |ui| {
            crate::completion::reference(
                ui,
                ui.make_persistent_id("object-type"),
                &mut self.property_draft.type_id,
                &types,
                tr!(editing.object_type_id),
                ui.available_width(),
            );
        });
    }

    fn owner_fields(&mut self, ui: &mut egui::Ui, scene: &MapScene, record: &Record) {
        let houses = self.houses(scene);
        let draft = &mut self.property_draft;
        ui.add_enabled_ui(draft.startup_owner.is_none(), |ui| {
            row(ui, tr!(common.house), |ui| {
                let choices: Vec<_> = houses
                    .iter()
                    .map(|house| (house.clone(), house.clone()))
                    .collect();
                let width = (ui.available_width() - 34. - ui.spacing().item_spacing.x).max(50.);
                crate::completion::reference(
                    ui,
                    ui.make_persistent_id("object-owner-text"),
                    &mut draft.owner,
                    &choices,
                    tr!(editing.house_id),
                    width,
                );
                egui::ComboBox::from_id_salt("object-owner")
                    .width(32.)
                    .selected_text("")
                    .show_ui(ui, |ui| {
                        ui.set_min_width(130.);
                        for house in houses {
                            ui.selectable_value(&mut draft.owner, house.clone(), house);
                        }
                    })
                    .response
                    .accessible_name(tr!(common.house))
                    .on_hover_text(&draft.owner);
            });
        });
        let Some(doc) = &self.session.document else {
            return;
        };
        let available = startup_owner::available(doc, record);
        ui.add_enabled_ui(available, |ui| {
            row(ui, tr!(editing.starting_owner), |ui| {
                let selected = draft.startup_owner.map_or_else(
                    || tr!(editing.keep_house).into(),
                    |slot| tr!(editing.player_waypoint_slot, slot = slot),
                );
                egui::ComboBox::from_id_salt("object-startup-owner")
                    .selected_text(&selected)
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.startup_owner,
                            None,
                            tr!(editing.keep_house),
                        );
                        for slot in ra2_map_document::player_starts::from_document(doc) {
                            ui.selectable_value(
                                &mut draft.startup_owner,
                                Some(slot),
                                tr!(editing.player_waypoint_slot, slot = slot),
                            );
                        }
                    })
                    .response
                    .accessible_name(tr!(editing.starting_owner))
                    .on_hover_text(format!(
                        "{selected}\n{}",
                        tr!(editing.transfers_neutral_human_ai_start_remains)
                    ));
            });
        });
        if !available {
            ui.weak(tr!(editing.object_tag_use_mission_triggers_set));
        }
    }

    fn extra_fields(&mut self, ui: &mut egui::Ui, record: &Record) {
        let managed_tag = self
            .session
            .document
            .as_ref()
            .filter(|doc| startup_owner::get(doc, record).is_some())
            .and_then(|_| startup_owner::tag_column(&record.section));
        let mut fields = object_properties::fields(&record.section);
        // Keep flags together after editable values, preserving the schema order within each group.
        fields.sort_by_key(|field| matches!(field.kind, Kind::Flag));
        for field in fields {
            if Some(field.index) == managed_tag {
                ui.weak(tr!(editing.tag_managed_automatically_starting_ownership));
                continue;
            }
            let Some(value) = self.property_draft.extra.get_mut(&field.index) else {
                continue;
            };
            let name = crate::i18n::text(field.name);
            ui.push_id(field.index, |ui| match field.kind {
                Kind::Flag => {
                    let mut enabled = value.parse::<i32>().is_ok_and(|n| n != 0);
                    if crate::ui_theme::check(ui, &mut enabled, name).changed() {
                        *value = if enabled { "1" } else { "0" }.into();
                    }
                }
                Kind::Number(min, max) => {
                    let mut n = value.parse::<i32>().unwrap_or(min);
                    row(ui, name, |ui| {
                        if crate::form_edit::number(
                            ui,
                            egui::DragValue::new(&mut n).range(min..=max),
                            name,
                        )
                        .changed()
                        {
                            *value = n.to_string();
                        }
                    });
                }
                Kind::Text => {
                    row(ui, name, |ui| {
                        ui.add(
                            egui::TextEdit::singleline(value).desired_width(ui.available_width()),
                        )
                        .accessible_name(name);
                    });
                }
            });
        }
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
                .truncate()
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
}
