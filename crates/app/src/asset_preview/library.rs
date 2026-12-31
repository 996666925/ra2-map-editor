//! File catalog and filters. Browsing never changes the committed preview.
use super::*;
mod tile;
use tile::{file_button, view_button};

pub(super) struct ScrollAnchor {
    columns: usize,
    first: usize,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Filters {
    pub search: String,
    pub kind: Option<AssetKind>,
    pub source: Option<CatalogSource>,
}

impl Filters {
    pub(super) fn archive(&self) -> Option<&Arc<str>> {
        match &self.source {
            Some(CatalogSource::Mix(source)) => Some(source),
            _ => None,
        }
    }

    pub(super) fn member(&self, entry: &preview::CatalogEntry) -> Option<(Arc<str>, String)> {
        match (self.archive(), &entry.source) {
            (Some(_), CatalogSource::Mix(source)) => Some((source.clone(), entry.name.clone())),
            _ => None,
        }
    }

    pub(super) fn entries<'a>(&self, catalog: &'a PreviewCatalog) -> &'a [preview::CatalogEntry] {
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

// The winning catalog is sorted by normalized filename. A pinned MIX can
// supply a local palette even when no game directory has been mounted.
pub(super) fn uses_cameo_palette(
    catalog: &PreviewCatalog,
    name: &str,
    member: Option<&Arc<str>>,
) -> bool {
    let lookup = |key: &str| {
        catalog
            .entries
            .binary_search_by(|e| e.name.as_str().cmp(key))
            .ok()
            .map(|i| &catalog.entries[i])
    };
    let name = name.to_ascii_lowercase();
    let archive = member.map(|s| s.as_ref()).or_else(|| {
        lookup(&name).and_then(|entry| match &entry.source {
            CatalogSource::Mix(source) => Some(source.as_ref()),
            CatalogSource::Loose => None,
        })
    });
    let from_cameo = archive.is_some_and(|source| {
        let leaf = source
            .rsplit(" -> ")
            .next()
            .unwrap_or(source)
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        leaf.eq_ignore_ascii_case("cameo.mix") || leaf.eq_ignore_ascii_case("cameomd.mix")
    });
    (from_cameo || name.ends_with("icon.shp") || name.ends_with("ico.shp"))
        && (lookup("cameo.pal").is_some()
            || member
                .and_then(|source| catalog.mixes.get(source))
                .is_some_and(|rows| {
                    rows.binary_search_by(|entry| {
                        (entry.name.starts_with('#'), entry.name.as_str())
                            .cmp(&(false, "cameo.pal"))
                    })
                    .is_ok()
                }))
}

impl Browser {
    pub(super) fn clear_catalog(&mut self) {
        self.thumbnails = Default::default();
        self.catalog = None;
        self.mix = Default::default();
        self.source_counts.clear();
        self.filters.source = None;
        self.filter_key = None;
        self.filtered.clear();
        self.keyboard_row = None;
        self.file_scroll = None;
    }

    pub(super) fn accept_catalog(&mut self, catalog: Result<Arc<PreviewCatalog>>) {
        let Ok(catalog) = catalog else { return };
        if self.catalog.as_ref().is_none_or(|old| {
            !Arc::ptr_eq(old, &catalog)
                && (old.entries != catalog.entries || old.mixes != catalog.mixes)
        }) {
            self.thumbnails = Default::default();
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
        self.clear_catalog();
        self.filters = Filters::default();
        self.mix.file = Some(path);
        self.load_catalog(true);
    }

    pub(super) fn load_catalog(&mut self, refresh: bool) {
        self.switch_mode(PreviewMode::Files);
        self.submit(PreviewAction::Catalog, refresh, true);
    }

    pub(super) fn choose_source(&mut self, ui: &mut egui::Ui, directory: &mut String) {
        ui.add_space((ui.available_height() * 0.45 - 65.).max(0.));
        ui.vertical_centered(|ui| {
            theme::mark(ui, 48.);
            ui.add_space(8.);
            ui.heading(tr!(preview.choose_source));
            ui.add_space(4.);
            ui.weak(tr!(preview.choose_source_hint));
            ui.add_space(12.);
            if ui
                .add(theme::primary(tr!(preview.choose_directory)))
                .clicked()
            {
                self.browse_directory(directory);
            }
            self.open_mix_button(ui);
        });
    }

    fn open_mix_button(&mut self, ui: &mut egui::Ui) {
        if theme::button_with_height(
            ui,
            theme::Icon::Folder,
            tr!(preview.open_mix),
            0.,
            24.,
            false,
        )
        .on_hover_text(tr!(preview.read))
        .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .set_title(tr!(preview.open_mix))
                .add_filter("MIX", &["mix"])
                .pick_file()
        {
            self.open_mix_file(path);
        }
    }

    pub(super) fn library(&mut self, ui: &mut egui::Ui) {
        egui::Panel::bottom("preview-manual-open")
            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                top: 8,
                ..Default::default()
            }))
            .show(ui, |ui| self.manual_open(ui));

        ui.horizontal(|ui| {
            theme::toolbar_style(ui);
            theme::panel_title(ui, theme::Glyph::Assets, tr!(common.resource_files));
            theme::right_to_left(ui, |ui| self.open_mix_button(ui));
        });
        ui.add_space(4.);
        let search_id = ui.make_persistent_id("preview-file-search");
        let navigation = ui.memory(|memory| memory.has_focus(search_id)).then(|| {
            ui.input_mut(|input| {
                let mut take = |key| input.consume_key(egui::Modifiers::NONE, key);
                let down = take(egui::Key::ArrowDown);
                let up = take(egui::Key::ArrowUp);
                (i8::from(down) - i8::from(up), take(egui::Key::Enter))
            })
        });
        ui.add_sized(
            [ui.available_width(), 22.],
            theme::search(&mut self.filters.search, tr!(preview.search_filenames)).id(search_id),
        )
        .accessible_name(tr!(preview.search_filenames))
        .on_hover_text(tr!(preview.use_up_down_search_field_select));
        self.file_selectors(ui);
        let changed = self.refresh_filter();
        self.file_summary(ui);
        // A reset can switch from archive members back to the catalog.
        // Rebuild indices before the virtual list reads from that new slice.
        let reset = self.refresh_filter();
        self.file_rows(ui, navigation, changed || reset);
    }

    fn file_selectors(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let width = (ui.available_width() - ui.spacing().item_spacing.x) * 0.45;
            egui::ComboBox::from_id_salt("preview-kind-filter")
                .width(width)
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
                .accessible_name(tr!(common.type_label))
                .on_hover_text(
                    self.filters
                        .kind
                        .map_or(tr!(common.type_label), AssetKind::label),
                );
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
                .accessible_name(tr!(preview.mix_source))
                .on_hover_text(
                    selected
                        .as_ref()
                        .map_or(tr!(preview.mix_source_hint), source_label),
                );
        });
    }

    fn manual_open(&mut self, ui: &mut egui::Ui) {
        let title = ui
            .horizontal(|ui| {
                theme::panel_title(ui, theme::Glyph::Folder, tr!(preview.open_by_name))
            })
            .inner
            .on_hover_text(tr!(preview.open_name_including_unlisted_mix_files));
        let input = ui
            .add(
                egui::TextEdit::singleline(&mut self.preferences.name)
                    .hint_text("gi.shp / clear01.tem")
                    .desired_width(f32::INFINITY),
            )
            .labelled_by(title.id);
        let enter = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let open = ui
            .horizontal(|ui| {
                let index = ui.label(egui::RichText::new(tr!(preview.index)).weak());
                ui.add(egui::DragValue::new(&mut self.manual_index).range(0..=65535))
                    .labelled_by(index.id);
                theme::right_to_left(ui, |ui| {
                    ui.add_enabled(
                        self.source.is_some(),
                        egui::Button::new(tr!(preview.open_asset)),
                    )
                    .clicked()
                })
                .inner
            })
            .inner;
        if open || enter {
            let name = self.preferences.name.trim().to_owned();
            self.open_name(name, self.manual_index);
        }
    }

    fn file_summary(&mut self, ui: &mut egui::Ui) {
        ui.add_space(2.);
        ui.horizontal(|ui| {
            theme::toolbar_style(ui);
            let in_mix = matches!(self.filters.source, Some(CatalogSource::Mix(_)));
            let summary = if in_mix {
                tr!(preview.mix_count, count = self.filtered.len())
            } else {
                tr!(preview.count_known_filenames, count = self.filtered.len())
            };
            ui.label(egui::RichText::new(summary).small().weak())
                .on_hover_text(if in_mix {
                    tr!(preview.mix_source_hint)
                } else {
                    tr!(preview.anonymous_mix_hashes_cannot_all_reversed)
                });
            if let Some(catalog) = &self.catalog
                && !catalog.notes.is_empty()
            {
                ui.menu_button("ⓘ", |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(180.)
                        .show(ui, |ui| {
                            for note in &catalog.notes {
                                ui.label(note.to_string());
                            }
                        });
                })
                .response
                .accessible_name(tr!(preview.notes))
                .on_hover_text(tr!(preview.notes));
            }
            theme::right_to_left(ui, |ui| {
                for (list, label) in [
                    (true, tr!(preview.thumbnail_list)),
                    (false, tr!(preview.thumbnail_grid)),
                ] {
                    if view_button(ui, label, list, self.preferences.file_list == list).clicked() {
                        self.preferences.file_list = list;
                    }
                }
                if self.filters != Filters::default()
                    && ui
                        .link(egui::RichText::new(tr!(preview.reset_filters)).small())
                        .clicked()
                {
                    self.filters = Filters::default();
                }
            });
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
        let compact = self.preferences.file_list;
        let columns = if compact {
            1
        } else {
            ((ui.available_width() + 5.) / 81.).floor().max(2.) as usize
        };
        let height = if compact { 46. } else { 78. };
        ui.spacing_mut().item_spacing = if compact {
            egui::vec2(0., 2.)
        } else {
            egui::vec2(5., 5.)
        };
        let mut clicked = None;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("preview-files")
            .auto_shrink([false, false]);
        let stride = height + ui.spacing().item_spacing.y;
        if changed {
            scroll = scroll.vertical_scroll_offset(0.);
        } else if let Some(anchor) = &self.file_scroll
            && anchor.columns != columns
        {
            // Preserve the first visible resource when switching layouts or resizing.
            scroll = scroll.vertical_scroll_offset((anchor.first / columns) as f32 * stride);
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
                let centered =
                    ((row / columns) as f32 * stride - ui.available_height() * 0.4).max(0.);
                scroll = scroll.vertical_scroll_offset(centered);
            }
            if open && let Some(catalog) = &self.catalog {
                let entry =
                    &self.filters.entries(catalog)[self.filtered[self.keyboard_row.unwrap_or(0)]];
                clicked = Some(entry.clone());
            }
        }
        let count = self.filtered.len();
        let list = scroll.show_rows(ui, height, count.div_ceil(columns), |ui, rows| {
            self.load_thumbnails(
                ui.ctx(),
                rows.start * columns..(rows.end * columns).min(count),
            );
            let Some(catalog) = &self.catalog else { return };
            let entries = self.filters.entries(catalog);
            let spacing = ui.spacing().item_spacing.x;
            let width = ((ui.available_width() + spacing) / columns as f32 - spacing).floor();
            for row in rows {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), height),
                    egui::Sense::hover(),
                );
                for column in 0..columns {
                    let index = row * columns + column;
                    let Some(&file) = self.filtered.get(index) else {
                        break;
                    };
                    let entry = &entries[file];
                    let same_archive = match &self.mix.member {
                        Some((source, _)) => {
                            matches!(&entry.source, CatalogSource::Mix(leaf) if leaf == source)
                        }
                        None => self.filters.archive().is_none(),
                    };
                    let selected = same_archive
                        && self
                            .selection
                            .as_ref()
                            .is_some_and(|s| s.name.eq_ignore_ascii_case(&entry.name));
                    let focused = navigation.is_some() && self.keyboard_row == Some(index);
                    let min = rect.min + egui::vec2(column as f32 * (width + spacing), 0.);
                    let tile = egui::Rect::from_min_size(min, egui::vec2(width, height));
                    let id = ui.make_persistent_id(("preview-file", self.filters.archive(), file));
                    let response = ui.interact(tile, id, egui::Sense::click());
                    let image = self.thumbnails.get(self.filters.archive(), file);
                    if file_button(ui, response, entry, image, selected, focused, compact).clicked()
                    {
                        clicked = Some(entry.clone());
                    }
                }
            }
        });
        self.list_rect = Some(list.inner_rect);
        self.file_scroll = Some(ScrollAnchor {
            columns,
            first: (list.state.clamped_offset().y / stride).floor() as usize * columns,
        });
        if let Some(entry) = clicked {
            self.set_member(self.filters.member(&entry));
            self.select_file(entry.name, entry.kind, 0);
        }
    }
}
