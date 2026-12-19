//! Source controls and virtualized resource catalog.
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
                    ui.label(source.directory.display().to_string());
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

    pub(super) fn library(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr!(common.resource_files), tr!(preview.read));
        let search_id = ui.make_persistent_id("preview-file-search");
        let navigation = ui.memory(|memory| memory.has_focus(search_id)).then(|| {
            ui.input_mut(|input| {
                let mut take = |key| input.consume_key(egui::Modifiers::NONE, key);
                let down = take(egui::Key::ArrowDown);
                let up = take(egui::Key::ArrowUp);
                (i8::from(down) - i8::from(up), take(egui::Key::Enter))
            })
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .id(search_id)
                .hint_text(tr!(preview.search_filenames))
                .desired_width(f32::INFINITY),
        )
        .accessible_name(tr!(preview.search_filenames))
        .on_hover_text(tr!(preview.use_up_down_search_field_select));
        // A fixed-height selector leaves room for the virtualized file list
        // as more resource families are added, including at 900x600.
        egui::ComboBox::from_id_salt("preview-kind-filter")
            .width(ui.available_width() - 12.)
            .selected_text(self.filter.map_or(tr!(common.all), AssetKind::label))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.filter, None, tr!(common.all));
                for kind in AssetKind::ALL {
                    ui.selectable_value(&mut self.filter, Some(kind), kind.label());
                }
            });
        ui.separator();
        ui.small(tr!(preview.open_name_including_unlisted_mix_files));
        let input = ui.add(
            egui::TextEdit::singleline(&mut self.preferences.name)
                .hint_text("gi.shp / clear01.tem")
                .desired_width(f32::INFINITY),
        );
        let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let open = ui
            .horizontal(|ui| {
                let open = ui
                    .add_enabled(
                        self.source.is_some(),
                        egui::Button::new(tr!(preview.open_asset)),
                    )
                    .clicked();
                ui.label(tr!(preview.index));
                ui.add(egui::DragValue::new(&mut self.manual_index).range(0..=65535));
                open
            })
            .inner;
        if open || enter {
            let name = self.preferences.name.trim().to_owned();
            self.open_name(name, self.manual_index);
        }
        self.refresh_filter();
        ui.separator();
        ui.horizontal(|ui| {
            ui.small(tr!(
                preview.count_known_filenames,
                count = self.filtered.len()
            ));
            ui.label("ⓘ")
                .on_hover_text(tr!(preview.anonymous_mix_hashes_cannot_all_reversed));
            if let Some(catalog) = &self.catalog
                && !catalog.notes.is_empty()
            {
                ui.menu_button(tr!(preview.notes), |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(180.)
                        .show(ui, |ui| {
                            for note in &catalog.notes {
                                ui.label(note.to_string());
                            }
                        });
                });
            }
        });
        if let Some(catalog) = &self.catalog
            && catalog.truncated
        {
            ui.colored_label(
                theme::ACCENT,
                tr!(preview.catalog_safety_limit_reached_entries_not),
            );
        }
        if self.filtered.is_empty() {
            ui.label(if self.catalog.is_none() {
                tr!(preview.load_directory_browse_resources)
            } else {
                tr!(common.no_matching_resources)
            });
            if !self.search.is_empty() && ui.button(tr!(common.clear_search)).clicked() {
                self.search.clear();
            }
            if self.filter.is_some() && ui.button(tr!(preview.reset_type_filter)).clicked() {
                self.filter = None;
            }
        }
        const ROW_HEIGHT: f32 = 28.;
        let mut clicked = None;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("preview-files")
            .auto_shrink([false, false]);
        if let Some((step, open)) = navigation
            && !self.filtered.is_empty()
        {
            if step != 0 {
                let last = self.filtered.len() - 1;
                let row = self
                    .keyboard_row
                    .map_or(if step > 0 { 0 } else { last }, |row| {
                        row.saturating_add_signed(isize::from(step)).min(last)
                    });
                self.keyboard_row = Some(row);
                let stride = ROW_HEIGHT + ui.spacing().item_spacing.y;
                let centered = (row as f32 * stride - ui.available_height() * 0.4).max(0.);
                scroll = scroll.vertical_scroll_offset(centered);
            }
            if open && let Some(catalog) = &self.catalog {
                let entry = &catalog.entries[self.filtered[self.keyboard_row.unwrap_or(0)]];
                clicked = Some((entry.name.clone(), entry.kind));
            }
        }
        let list = scroll.show_rows(ui, ROW_HEIGHT, self.filtered.len(), |ui, range| {
            if let Some(catalog) = &self.catalog {
                for index in range {
                    let entry = &catalog.entries[self.filtered[index]];
                    let selected = self
                        .selection
                        .as_ref()
                        .is_some_and(|s| s.name.eq_ignore_ascii_case(&entry.name));
                    let mut label = egui::RichText::new(&entry.name);
                    if navigation.is_some() && self.keyboard_row == Some(index) {
                        label = label.strong().color(theme::ACCENT);
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), ROW_HEIGHT],
                            theme::catalog_row(label, selected),
                        )
                        .on_hover_text(&entry.name)
                        .clicked()
                    {
                        clicked = Some((entry.name.clone(), entry.kind));
                    }
                }
            }
        });
        self.list_rect = Some(list.inner_rect);
        if let Some((name, kind)) = clicked {
            self.select(name, kind);
        }
    }
}
