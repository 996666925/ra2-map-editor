//! File catalog and filters. Browsing never changes the committed preview.
use super::*;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Filters {
    pub search: String,
    pub kind: Option<AssetKind>,
    pub source: Option<CatalogSource>,
}

impl Filters {
    pub(super) fn matching_rows(
        &self,
        entries: &[preview::CatalogEntry],
    ) -> impl Iterator<Item = usize> {
        // CatalogBuilder already normalizes filenames. Fold the query once per change.
        let terms: Vec<_> = self
            .search
            .split_whitespace()
            .map(str::to_ascii_lowercase)
            .collect();
        entries
            .iter()
            .enumerate()
            .filter_map(move |(index, entry)| {
                let matches = self.kind.is_none_or(|kind| kind == entry.kind)
                    && self
                        .source
                        .as_ref()
                        .is_none_or(|source| source == &entry.source)
                    && terms.iter().all(|token| entry.name.contains(token));
                matches.then_some(index)
            })
    }
}

fn source_label(source: &CatalogSource) -> &str {
    match source {
        CatalogSource::Loose => tr!(preview.loose_files),
        CatalogSource::Mix(name) => name,
    }
}

fn short_source(source: &CatalogSource) -> &str {
    let full = source_label(source);
    full.rsplit_once(" -> ").map_or(full, |(_, leaf)| leaf)
}

impl Browser {
    pub(super) fn clear_catalog(&mut self) {
        self.catalog = None;
        self.source_counts.clear();
        self.filters.source = None;
        self.filter_key = None;
        self.filtered.clear();
        self.keyboard_row = None;
    }

    pub(super) fn accept_catalog(&mut self, catalog: Result<Arc<PreviewCatalog>>) {
        let Ok(catalog) = catalog else { return };
        if self
            .catalog
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, &catalog) && old.entries != catalog.entries)
        {
            self.source_counts.clear();
            for entry in &catalog.entries {
                *self.source_counts.entry(entry.source.clone()).or_default() += 1;
            }
            if self
                .filters
                .source
                .as_ref()
                .is_some_and(|source| !self.source_counts.contains_key(source))
            {
                self.filters.source = None;
            }
            self.filter_key = None;
        }
        self.catalog = Some(catalog);
    }

    fn refresh_filter(&mut self) -> bool {
        if self.filter_key.as_ref() == Some(&self.filters) {
            return false;
        }
        self.keyboard_row = None;
        self.filtered.clear();
        if let Some(catalog) = &self.catalog {
            self.filtered
                .extend(self.filters.matching_rows(&catalog.entries));
        }
        self.filter_key = Some(self.filters.clone());
        true
    }

    pub(super) fn library(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("preview-manual-open")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.manual_open(ui));

        ui.horizontal(|ui| {
            ui.strong(tr!(common.resource_files));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.filters == Filters::default() {
                    ui.weak(tr!(preview.read));
                } else if ui.small_button(tr!(preview.reset_filters)).clicked() {
                    self.filters = Filters::default();
                }
            });
        });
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
            egui::TextEdit::singleline(&mut self.filters.search)
                .id(search_id)
                .hint_text(tr!(preview.search_filenames))
                .desired_width(f32::INFINITY),
        )
        .accessible_name(tr!(preview.search_filenames))
        .on_hover_text(tr!(preview.use_up_down_search_field_select));

        self.file_selectors(ui);
        let changed = self.refresh_filter();
        self.file_summary(ui);
        self.file_rows(ui, navigation, changed);
    }

    fn file_selectors(&mut self, ui: &mut egui::Ui) {
        let label_size = [72., 24.];
        ui.horizontal(|ui| {
            let label = ui.add_sized(
                label_size,
                egui::Label::new(tr!(common.type_label)).halign(egui::Align::LEFT),
            );
            egui::ComboBox::from_id_salt("preview-kind-filter")
                .width(ui.available_width())
                .truncate()
                .selected_text(
                    self.filters
                        .kind
                        .map_or(tr!(preview.all_types), AssetKind::label),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.filters.kind, None, tr!(preview.all_types));
                    for kind in AssetKind::ALL {
                        ui.selectable_value(&mut self.filters.kind, Some(kind), kind.label());
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.horizontal(|ui| {
            let label = ui
                .add_sized(
                    label_size,
                    egui::Label::new(tr!(preview.mix_source)).halign(egui::Align::LEFT),
                )
                .on_hover_text(tr!(preview.mix_source_hint));
            let selected = &mut self.filters.source;
            egui::ComboBox::from_id_salt("preview-mix-filter")
                .width(ui.available_width())
                .truncate()
                .selected_text(
                    selected
                        .as_ref()
                        .map_or(tr!(preview.all_sources), short_source),
                )
                .show_ui(ui, |ui| {
                    // Leave room for both the outer and inner MIX names.
                    ui.set_min_width(260.);
                    ui.selectable_value(selected, None, tr!(preview.all_sources));
                    for (source, count) in &self.source_counts {
                        let name = source_label(source);
                        let button = egui::Button::selectable(
                            selected.as_ref() == Some(source),
                            (
                                name,
                                egui::Atom::grow(),
                                egui::RichText::new(count.to_string()).small().weak(),
                            ),
                        )
                        .truncate();
                        if ui
                            .add_sized([ui.available_width(), 24.], button)
                            .accessible_name(name)
                            .on_hover_text(name)
                            .clicked()
                        {
                            *selected = Some(source.clone());
                            ui.close();
                        }
                    }
                })
                .response
                .labelled_by(label.id)
                .on_hover_text(
                    selected
                        .as_ref()
                        .map_or(tr!(preview.mix_source_hint), source_label),
                );
        });
    }

    fn manual_open(&mut self, ui: &mut egui::Ui) {
        ui.add_space(5.);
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
    }

    fn file_summary(&mut self, ui: &mut egui::Ui) {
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
            if !self.filters.search.is_empty() && ui.button(tr!(common.clear_search)).clicked() {
                self.filters.search.clear();
            }
            if self.filters.kind.is_some() && ui.button(tr!(preview.reset_type_filter)).clicked() {
                self.filters.kind = None;
            }
            if self.filters.source.is_some() && ui.button(tr!(preview.reset_mix_filter)).clicked() {
                self.filters.source = None;
            }
        }
    }

    fn file_rows(&mut self, ui: &mut egui::Ui, navigation: Option<(i8, bool)>, changed: bool) {
        const ROW_HEIGHT: f32 = 28.;
        let mut clicked = None;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("preview-files")
            .auto_shrink([false, false]);
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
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
                            egui::Button::selectable(
                                selected,
                                (
                                    label,
                                    egui::Atom::grow(),
                                    egui::RichText::new(short_source(&entry.source))
                                        .small()
                                        .weak(),
                                ),
                            )
                            .truncate(),
                        )
                        .accessible_name(&entry.name)
                        .on_hover_ui(|ui| {
                            ui.strong(&entry.name);
                            ui.label(source_label(&entry.source));
                        })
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
