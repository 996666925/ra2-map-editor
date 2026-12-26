//! File catalog and filters. Browsing never changes the committed preview.
use super::*;

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Filters {
    pub search: String,
    pub kind: Option<AssetKind>,
    pub source: Option<CatalogSource>,
}

impl Filters {
    fn entries<'a>(&self, catalog: &'a PreviewCatalog) -> &'a [preview::CatalogEntry] {
        if let Some(CatalogSource::Mix(source)) = &self.source
            && let Some(entries) = catalog.mixes.get(source)
        {
            return entries;
        }
        &catalog.entries
    }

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
                        .is_none_or(|source| match (source, &entry.source) {
                            (CatalogSource::Mix(parent), CatalogSource::Mix(leaf)) => {
                                parent == leaf
                                    || leaf
                                        .strip_prefix(parent.as_ref())
                                        .is_some_and(|rest| rest.starts_with(" -> "))
                            }
                            _ => source == &entry.source,
                        })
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
    let leaf = full.rsplit_once(" -> ").map_or(full, |(_, leaf)| leaf);
    leaf.rsplit(['/', '\\']).next().unwrap_or(leaf)
}

impl Browser {
    pub(super) fn clear_catalog(&mut self) {
        self.catalog = None;
        self.mix = Default::default();
        self.source_counts.clear();
        self.filters.source = None;
        self.filter_key = None;
        self.filtered.clear();
        self.keyboard_row = None;
    }

    pub(super) fn accept_catalog(&mut self, catalog: Result<Arc<PreviewCatalog>>) {
        let Ok(catalog) = catalog else { return };
        if self.catalog.as_ref().is_none_or(|old| {
            !Arc::ptr_eq(old, &catalog)
                && (old.entries != catalog.entries || old.mixes != catalog.mixes)
        }) {
            self.source_counts.clear();
            for entry in &catalog.entries {
                *self.source_counts.entry(entry.source.clone()).or_default() += 1;
            }
            for (name, rows) in &catalog.mixes {
                self.source_counts
                    .insert(CatalogSource::Mix(name.clone()), rows.len());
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

    fn standalone_mix(&self) -> bool {
        self.mix.file.is_some()
            && self
                .source
                .as_ref()
                .is_some_and(|source| source.directory.as_os_str().is_empty())
    }

    fn refresh_filter(&mut self) -> bool {
        if self.filters.source.is_none()
            && self.standalone_mix()
            && let Some(path) = &self.mix.file
        {
            self.filters.source = Some(CatalogSource::Mix(path.to_string_lossy().into()));
        }
        if self.filter_key.as_ref() == Some(&self.filters) {
            return false;
        }
        self.keyboard_row = None;
        self.filtered.clear();
        if let Some(catalog) = &self.catalog {
            self.filtered
                .extend(self.filters.matching_rows(self.filters.entries(catalog)));
        }
        self.filter_key = Some(self.filters.clone());
        true
    }

    pub(super) fn open_mix_file(&mut self, path: PathBuf) {
        // A file already indexed from this game directory has a short source
        // name. Reuse it so every nested MIX appears only once in the menu.
        if let Some(source) = &self.source
            && source.resources.is_none()
            && !source.directory.as_os_str().is_empty()
            && path.parent() == Some(source.directory.as_path())
            && let Some(filename) = path.file_name().and_then(|s| s.to_str())
            && let Some(catalog) = &self.catalog
            && !catalog.truncated
            && let Some(name) = catalog
                .mixes
                .keys()
                .find(|key| key.eq_ignore_ascii_case(filename))
        {
            self.filters = Filters {
                source: Some(CatalogSource::Mix(name.clone())),
                ..Filters::default()
            };
            return;
        }
        if self.source.is_none() || (self.catalog.is_none() && self.error.is_some()) {
            self.source = Some(PreviewSource {
                directory: PathBuf::new(),
                resources: None,
                theater: self.preferences.theater.clone(),
                bundled_ice: false,
                revision: String::new(),
            });
        }
        self.clear_placed();
        self.clear_aircraft();
        self.object_view = None;
        self.clear_catalog();
        self.filters = Filters::default();
        self.mix.file = Some(path);
        self.selection = None;
        self.submit(PreviewAction::Catalog, true, false);
    }

    pub(super) fn library(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("preview-manual-open")
            .frame(egui::Frame::NONE)
            .show(ui, |ui| self.manual_open(ui));

        ui.horizontal(|ui| {
            ui.strong(tr!(common.resource_files));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button(tr!(preview.open_mix))
                    .on_hover_text(tr!(preview.read))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_title(tr!(preview.open_mix))
                        .add_filter("MIX", &["mix"])
                        .pick_file()
                {
                    self.open_mix_file(path);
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
        ui.horizontal(|ui| {
            let active = self.filters != Filters::default();
            let width = ui.available_width() - if active { 94. } else { 0. };
            ui.add(
                egui::TextEdit::singleline(&mut self.filters.search)
                    .id(search_id)
                    .hint_text(tr!(preview.search_filenames))
                    .desired_width(width.max(48.)),
            )
            .accessible_name(tr!(preview.search_filenames))
            .on_hover_text(tr!(preview.use_up_down_search_field_select));

            if active && ui.small_button(tr!(preview.reset_filters)).clicked() {
                self.filters = Filters::default();
            }
        });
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
            let standalone = self.standalone_mix();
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
                    if !standalone {
                        ui.selectable_value(selected, None, tr!(preview.all_sources));
                    }
                    for (source, count) in &self.source_counts {
                        let name = source_label(source);
                        let display = name.rsplit(['/', '\\']).next().unwrap_or(name);
                        let button = egui::Button::selectable(
                            selected.as_ref() == Some(source),
                            (
                                display,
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
            let in_mix = matches!(self.filters.source, Some(CatalogSource::Mix(_)));
            ui.small(if in_mix {
                tr!(preview.mix_count, count = self.filtered.len())
            } else {
                tr!(preview.count_known_filenames, count = self.filtered.len())
            });
            ui.label("ⓘ").on_hover_text(if in_mix {
                tr!(preview.mix_source_hint)
            } else {
                tr!(preview.anonymous_mix_hashes_cannot_all_reversed)
            });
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
            } else if matches!(self.filters.source, Some(CatalogSource::Mix(_)))
                && self.filters.kind.is_none()
                && self.filters.search.is_empty()
            {
                tr!(preview.mix_empty)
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
                let entry =
                    &self.filters.entries(catalog)[self.filtered[self.keyboard_row.unwrap_or(0)]];
                clicked = Some(entry.clone());
            }
        }
        let list = scroll.show_rows(ui, ROW_HEIGHT, self.filtered.len(), |ui, range| {
            if let Some(catalog) = &self.catalog {
                for index in range {
                    let entry = &self.filters.entries(catalog)[self.filtered[index]];
                    let same_archive = match &self.mix.member {
                        Some((source, _)) => {
                            matches!(&entry.source, CatalogSource::Mix(leaf) if leaf == source)
                        }
                        None => !matches!(self.filters.source, Some(CatalogSource::Mix(_))),
                    };
                    let selected = same_archive
                        && self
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
                                    egui::RichText::new(
                                        if self.filters.source.as_ref() == Some(&entry.source) {
                                            entry.kind.label()
                                        } else {
                                            short_source(&entry.source)
                                        },
                                    )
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
                        clicked = Some(entry.clone());
                    }
                }
            }
        });
        self.list_rect = Some(list.inner_rect);
        if let Some(entry) = clicked {
            let member = match (&self.filters.source, entry.source) {
                (Some(CatalogSource::Mix(_)), CatalogSource::Mix(source)) => {
                    Some((source, entry.name.clone()))
                }
                _ => None,
            };
            self.set_member(member);
            self.select_resource(entry.name, entry.kind, 0, false);
        }
    }
}
