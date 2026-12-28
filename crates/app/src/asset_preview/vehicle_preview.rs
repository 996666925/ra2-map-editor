//! Rules Vehicle identity is separate from the shared GLB resource identity.
use super::*;

#[derive(Default)]
pub(super) struct VehicleView {
    query: String,
    pub(super) id: String,
    filter_key: Option<String>,
    filtered: Vec<String>,
    #[cfg(test)]
    records_rect: Option<egui::Rect>,
}

impl Browser {
    pub(super) fn clear_vehicle(&mut self) {
        if self.vehicle_view.take().is_some() {
            self.clear_aircraft_preview();
        }
    }

    pub(super) fn vehicle_mode_button(&mut self, ui: &mut egui::Ui) {
        let available = self.current_objects().is_some();
        if theme::navigation_tab(
            ui,
            tr!(object_preview.vehicle_models),
            self.vehicle_view.is_some(),
            available,
        )
        .on_disabled_hover_text(tr!(object_preview.available_after_opening_map_loading))
        .clicked()
            && self.vehicle_view.is_none()
        {
            self.enter_vehicle_mode();
        }
    }

    pub(super) fn enter_vehicle_mode(&mut self) {
        self.clear_placed();
        // Reuse the common model-resource teardown, but never keep an Aircraft pose.
        self.enter_aircraft_mode();
        self.aircraft_view = None;
        self.vehicle_view = Some(VehicleView::default());
    }

    pub(super) fn select_vehicle(&mut self, id: &str) {
        if self.vehicle_view.is_none() {
            self.enter_vehicle_mode();
        }
        let binding = self
            .current_objects()
            .and_then(|o| o.catalog.vehicle_appearance(id))
            .cloned();
        self.clear_aircraft_preview();
        self.vehicle_view.as_mut().expect("vehicle mode").id = id.to_owned();
        let Some(binding) = binding else {
            self.error = Some(tr!(object_preview.vehicle_no_loaded_rules_glb_binding).into());
            return;
        };
        self.select_resource(binding.model_file, AssetKind::Model, 0, true);
        self.options3d.art_section = binding.art_section;
    }

    pub(super) fn vehicle_model_binding_matches(&self, section: &str, model: &str) -> bool {
        let Some(view) = &self.vehicle_view else {
            return true;
        };
        self.current_objects()
            .and_then(|o| o.catalog.vehicle_appearance(&view.id))
            .is_some_and(|a| {
                a.art_section.eq_ignore_ascii_case(section.trim())
                    && a.model_file
                        .replace('\\', "/")
                        .eq_ignore_ascii_case(&model.replace('\\', "/"))
            })
    }

    pub(super) fn vehicle_model_shadows(&self) -> bool {
        let Some(view) = &self.vehicle_view else {
            return true;
        };
        if self
            .view3d
            .as_ref()
            .and_then(|view| view.active_game())
            .is_none()
        {
            return true;
        }
        self.current_objects()
            .and_then(|o| o.catalog.vehicle_appearance(&view.id))
            .is_some_and(|a| !a.no_shadow)
    }

    pub(super) fn vehicle_empty_message(&self) -> Option<String> {
        let view = self.vehicle_view.as_ref()?;
        if self.request_id.is_some() || !view.id.is_empty() {
            return None;
        }
        let objects = self.current_objects()?;
        Some(if objects.catalog.vehicle_appearances.is_empty() {
            tr!(object_preview.switch_resource_source_containing_vehicle).into()
        } else {
            tr!(object_preview.select_vehicle_rules_type_list_left).into()
        })
    }

    pub(super) fn vehicle_library(&mut self, ui: &mut egui::Ui) {
        let Some(catalog) = self.current_objects().map(|o| o.catalog.clone()) else {
            self.clear_vehicle();
            return;
        };
        let Some(view) = &mut self.vehicle_view else {
            return;
        };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        theme::section(ui, tr!(object_preview.vehicle_models), "");
        ui.add(
            theme::search(&mut view.query, tr!(object_preview.search_rules_type_image))
                .desired_width(ui.available_width()),
        )
        .accessible_name(tr!(object_preview.search_rules_type_image));
        let query = view.query.trim().to_ascii_uppercase();
        if view.filter_key.as_ref() != Some(&query) {
            view.filtered = catalog
                .vehicle_appearances
                .iter()
                .filter(|(id, a)| {
                    query.is_empty()
                        || id.contains(&query)
                        || a.image.to_ascii_uppercase().contains(&query)
                })
                .map(|(id, _)| id.clone())
                .collect();
            view.filter_key = Some(query);
        }
        let row = (ui.text_style_height(&egui::TextStyle::Button)
            + ui.spacing().button_padding.y * 2.)
            .max(ui.spacing().interact_size.y);
        let selected_binding = catalog.vehicle_appearance(&view.id);
        // Reserve compact metadata, the record heading and at least two record
        // rows. Neither a long Rules ID nor a huge map can grow the side panel.
        let available = ui.available_height().max(1.);
        let reserve = if selected_binding.is_some() {
            (ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y) * 7.
                + (row + ui.spacing().item_spacing.y) * 2.
        } else {
            0.
        };
        let height = (available - reserve).max(row).min(available).min(240.);
        let mut selected = None;
        if catalog.vehicle_appearances.is_empty() {
            self.list_rect = None;
            ui.label(tr!(object_preview.current_resources_contain_no_previewable));
        } else if view.filtered.is_empty() {
            self.list_rect = None;
            ui.label(tr!(object_preview.no_matching_vehicle_types));
        } else {
            let list = egui::ScrollArea::vertical()
                .id_salt("rules-vehicle-list")
                .max_height(height)
                .min_scrolled_height(row.min(height))
                .auto_shrink([false, false])
                .show_rows(ui, row, view.filtered.len(), |ui, range| {
                    for index in range {
                        let id = &view.filtered[index];
                        if vehicle_row(ui, id, view.id.eq_ignore_ascii_case(id), row).clicked() {
                            selected = Some(id.clone());
                        }
                    }
                });
            self.list_rect = Some(list.inner_rect);
        }
        if let Some(a) = selected_binding {
            for text in [
                tr!(object_preview.vehicle_rules, id = view.id),
                tr!(object_preview.vehicle_image, image = a.image),
                tr!(object_preview.vehicle_art, section = a.art_section),
                tr!(object_preview.vehicle_model, file = a.model_file),
                tr!(
                    object_preview.vehicle_model_settings,
                    size = a.model_size,
                    no_shadow = a.no_shadow
                ),
            ] {
                ui.add(egui::Label::new(&text).truncate())
                    .on_hover_text(text);
            }
            let hint = tr!(object_preview.part_frames_ground_poses_independent);
            ui.add(egui::Label::new(egui::RichText::new(hint).small()).truncate())
                .on_hover_text(hint);
        }
        let id = selected.clone().unwrap_or_else(|| view.id.clone());
        if let Some(id) = selected {
            self.select_vehicle(&id);
        }
        #[cfg(test)]
        if let Some(view) = &mut self.vehicle_view {
            view.records_rect = None;
        }
        // No meaningless "no records" message before a Rules identity is chosen.
        if id.is_empty() {
            return;
        }
        let records = self.vehicle_map_records(&id);
        let mut compare = None;
        egui::CollapsingHeader::new(tr!(object_preview.map_record_comparison))
            .id_salt("rules-vehicle-records")
            .default_open(true)
            .show(ui, |ui| {
                if records.is_empty() {
                    ui.add(
                        egui::Label::new(
                            tr!(object_preview.published_map_no_vehicle_records_rules),
                        )
                        .wrap(),
                    );
                    return;
                }
                let height = ui.available_height().max(1.);
                let list = egui::ScrollArea::vertical()
                    .id_salt(("rules-vehicle-record-list", &id))
                    .max_height(height)
                    .min_scrolled_height(row.min(height))
                    .auto_shrink([false, false])
                    .show_rows(ui, row, records.len(), |ui, range| {
                        for index in range {
                            let (owner, label) = &records[index];
                            if vehicle_row(ui, label, false, row).clicked() {
                                compare = Some(*owner);
                            }
                        }
                    });
                #[cfg(test)]
                if let Some(view) = &mut self.vehicle_view {
                    view.records_rect = Some(list.inner_rect);
                }
                #[cfg(not(test))]
                let _ = list;
            });
        if let Some(owner) = compare
            && let Err(error) = self.open_vehicle_map_record(ui.ctx(), owner)
        {
            self.error = Some(format!("{error:#}"));
        }
    }
}

// Explicit single-line rows keep ScrollArea's fixed-height virtualization
// correct even with narrow panels, long IDs and translated UI around them.
fn vehicle_row(ui: &mut egui::Ui, text: &str, selected: bool, height: f32) -> egui::Response {
    ui.add(
        egui::Button::new(text)
            .frame(false)
            .selected(selected)
            .truncate()
            .min_size(egui::vec2(ui.available_width(), height)),
    )
    .on_hover_text(text)
}

#[cfg(test)]
#[path = "vehicle_preview_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "vehicle_preview_ui_tests.rs"]
mod ui_tests;
