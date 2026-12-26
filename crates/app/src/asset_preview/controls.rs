//! Preview modes, source controls and display settings.
use super::*;

impl Browser {
    pub(super) fn toolbar(
        &mut self,
        ui: &mut egui::Ui,
        directory: &mut String,
        map: Option<&PreviewSource>,
    ) {
        ui.horizontal_wrapped(|ui| {
            theme::toolbar_style(ui);
            let files = self.object_view.is_none()
                && self.aircraft_view.is_none()
                && self.vehicle_view.is_none()
                && self.placed_view.is_none();
            if ui
                .add(egui::Button::new(tr!(preview.file_preview)).selected(files))
                .clicked()
                && !files
            {
                self.open_name(self.preferences.name.clone(), self.manual_index);
            }
            self.object_mode_button(ui);
            self.aircraft_mode_button(ui);
            self.vehicle_mode_button(ui);
            self.placed_mode_button(ui);
            ui.separator();
            ui.menu_button(tr!(preview.resource_source), |ui| {
                ui.set_max_width(520.);
                ui.label(tr!(preview.resource_source));
                let old = self.preferences.map_source;
                if ui
                    .add_enabled(
                        map.is_some(),
                        egui::Button::new(tr!(preview.current_map_resources))
                            .selected(self.preferences.map_source && map.is_some()),
                    )
                    .on_disabled_hover_text(tr!(preview.open_map_follow_resources))
                    .clicked()
                {
                    self.preferences.map_source = true;
                }
                if ui
                    .add(
                        egui::Button::new(tr!(preview.separate_game_directory))
                            .selected(!self.preferences.map_source || map.is_none()),
                    )
                    .clicked()
                {
                    self.preferences.map_source = false;
                }
                if old != self.preferences.map_source {
                    self.apply_source_mode(directory, map);
                }
                if !self.preferences.map_source || map.is_none() {
                    self.directory_controls(ui, directory);
                }
                if let Some(source) = &self.source {
                    ui.separator();
                    if !source.directory.as_os_str().is_empty() {
                        ui.label(source.directory.display().to_string());
                    }
                    if let Some(path) = &self.mix.file {
                        ui.label(path.display().to_string());
                    }
                    ui.small(&source.theater);
                }
            });
            ui.menu_button(tr!(preview.resource_tools), |ui| {
                ui.set_max_width(440.);
                ui.menu_button(tr!(preview.format_support), |ui| {
                    ui.set_max_width(400.);
                    ui.label(tr!(preview.open_mounted_images_models_audio_video));
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(280.)
                        .show(ui, |ui| {
                            egui::Grid::new("preview-format-capabilities")
                                .striped(true)
                                .show(ui, |ui| {
                                    for format in preview::RESOURCE_FORMATS {
                                        ui.label(format.label)
                                            .on_hover_text(format.extensions.join(", "));
                                        ui.label(match format.preview_kind {
                                            Some(_) => tr!(preview.preview_available),
                                            None => tr!(preview.recognized_preview_not_implemented),
                                        });
                                        ui.end_row();
                                    }
                                });
                        });
                });
                if ui
                    .add_enabled(
                        self.source.is_some(),
                        egui::Button::new(tr!(preview.rescan)),
                    )
                    .clicked()
                    && let Some(source) = self.source.clone()
                {
                    self.mount(source, true);
                    ui.close();
                }
            });
            ui.menu_button(tr!(preview.display_settings), |ui| {
                ui.set_max_width(440.);
                self.display_settings(ui, map.is_some());
            });
            if self.request_id.is_some() {
                ui.spinner().on_hover_text(tr!(common.reading_assets));
            }
        });
    }

    fn directory_controls(&mut self, ui: &mut egui::Ui, directory: &mut String) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!(preview.game_directory));
            let width = (ui.available_width() - 210.).clamp(40., 600.);
            let input = ui
                .add(
                    egui::TextEdit::singleline(directory)
                        .desired_width(width)
                        .hint_text(tr!(preview.yuri_revenge_game_directory)),
                )
                .accessible_name(tr!(preview.game_directory));
            let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut open = false;
            if ui.button(tr!(common.browse)).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .set_title(tr!(preview.choose_yuri_revenge_game_directory))
                    .pick_folder()
            {
                *directory = path.to_string_lossy().into_owned();
                open = true;
            }
            if ui.button(tr!(preview.load_directory)).clicked() || enter || open {
                self.preferences.map_source = false;
                self.mix.file = None;
                self.mount(
                    PreviewSource {
                        directory: PathBuf::from(directory.trim()),
                        resources: None,
                        theater: self.preferences.theater.clone(),
                        bundled_ice: false,
                        revision: String::new(),
                    },
                    true,
                );
            }
        });
    }

    fn display_settings(&mut self, ui: &mut egui::Ui, map_available: bool) {
        let original_settings = self.image_settings();
        let raw = self.raw_image_mode();
        ui.horizontal_wrapped(|ui| {
            ui.label(tr!(common.theater));
            let old = self.preferences.theater.clone();
            ui.add_enabled_ui(!self.preferences.map_source || !map_available, |ui| {
                egui::ComboBox::from_id_salt("preview-theater")
                    .width(125.)
                    .selected_text(&old)
                    .show_ui(ui, |ui| {
                        for name in ["TEMPERATE", "SNOW", "URBAN", "NEWURBAN", "DESERT", "LUNAR"] {
                            ui.selectable_value(
                                &mut self.preferences.theater,
                                name.to_owned(),
                                name,
                            );
                        }
                    });
            })
            .response
            .on_hover_text(tr!(preview.current_map_mode_follows_map_theater));
            if old != self.preferences.theater
                && let Some(mut source) = self.source.clone()
            {
                source.theater = self.preferences.theater.clone();
                self.mount(source, false);
            }
            let uses_palette = self.selection.as_ref().is_none_or(|s| {
                s.kind.uses_palette() && !(s.kind == AssetKind::Tmp && self.options.tmp_depth)
            });
            ui.add_enabled_ui(uses_palette, |ui| {
                ui.label(tr!(preview.palette));
                let auto = self.preferences.palette.is_empty();
                let selected = if auto {
                    tr!(preview.automatic_tmp_iso_shp_unit_mouse).to_owned()
                } else {
                    self.preferences.palette.clone()
                };
                let before = self.preferences.palette.clone();
                egui::ComboBox::from_id_salt("preview-palette")
                    .width(220.)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.preferences.palette,
                            String::new(),
                            tr!(preview.automatic_tmp_iso_shp_unit_mouse),
                        );
                        if let Some(catalog) = &self.catalog {
                            for entry in catalog
                                .entries
                                .iter()
                                .filter(|entry| entry.kind == AssetKind::Palette)
                            {
                                ui.selectable_value(
                                    &mut self.preferences.palette,
                                    entry.name.clone(),
                                    &entry.name,
                                );
                            }
                        }
                    });
                ui.menu_button(tr!(preview.custom_palette), |ui| {
                    ui.label(tr!(preview.palette_filename_blank_automatic));
                    let input = ui.add(
                        egui::TextEdit::singleline(&mut self.palette_draft).hint_text("custom.pal"),
                    );
                    let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if ui.button(tr!(preview.apply_palette)).clicked() || enter {
                        self.preferences.palette = self.palette_draft.trim().to_owned();
                        ui.close();
                    }
                });
                if before != self.preferences.palette {
                    self.palette_draft = self.preferences.palette.clone();
                }
                if !raw
                    && before != self.preferences.palette
                    && let Some(mut selection) = self.selection.clone()
                {
                    selection.palette = self.palette(selection.kind, &selection.name);
                    self.selection = Some(selection.clone());
                    self.submit_selection(selection, false);
                }
            });
            ui.checkbox(
                &mut self.preferences.checkerboard,
                tr!(preview.transparency_grid),
            );
        });
        if raw {
            self.finish_image_settings(original_settings);
        }
    }
}
