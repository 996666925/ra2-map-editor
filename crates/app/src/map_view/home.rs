//! The launcher stores explicit source identities. A display name alone
//! cannot distinguish a disk file from an archive member with the same name.
use super::*;
use crate::ui_theme::{self as theme, Glyph};
use egui::{Color32, RichText, class::HasClasses as _, vec2};

const STORAGE: &str = "recent-maps-v1";
const LIMIT: usize = 16;

#[derive(Default)]
pub(super) struct Home {
    recent: Vec<MapInput>,
    filter: String,
}

impl Home {
    pub(super) fn remember(&mut self, input: MapInput) {
        if input.validate().is_ok() {
            self.recent.retain(|other| *other != input);
            self.recent.insert(0, input);
            self.recent.truncate(LIMIT);
        }
    }

    fn list(&mut self, ui: &mut egui::Ui, directory: &str) -> Option<MapInput> {
        let mut open = None;
        let directory = crate::labels::path(directory);
        let needle = self.filter.trim().to_lowercase();
        ui.horizontal(|ui| {
            ui.add_space(9.);
            ui.weak(tr!(workspace.map_list_name));
            theme::right_to_left(ui, |ui| {
                if !self.recent.is_empty()
                    && ui
                        .add(egui::Button::new(tr!(workspace.clear_recent)).frame(false))
                        .clicked()
                {
                    self.recent.clear();
                    self.filter.clear();
                }
                ui.weak(tr!(workspace.map_source_type));
            });
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt("recent-maps")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 7.;
                let mut any = false;
                for input in &self.recent {
                    let name = input
                        .disk_path()
                        .map_or_else(|| input.name(), crate::labels::path);
                    if !name.to_lowercase().contains(&needle) {
                        continue;
                    }
                    any = true;
                    let (title, detail, kind) = match input {
                        MapInput::Disk { path } => (
                            path.file_name().and_then(|n| n.to_str()).unwrap_or(&name),
                            name.as_str(),
                            tr!(workspace.local_map),
                        ),
                        MapInput::Archive { .. } => (
                            name.as_str(),
                            directory.as_str(),
                            tr!(workspace.archive_map),
                        ),
                        MapInput::Bundled { .. } => (
                            name.as_str(),
                            tr!(common.editor_title),
                            tr!(workspace.bundled_map),
                        ),
                    };
                    let (rect, response) = ui
                        .allocate_exact_size(vec2(ui.available_width(), 56.), egui::Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &name)
                    });
                    let active = response.hovered() || response.has_focus();
                    let p = ui.painter_at(rect);
                    p.rect(
                        rect,
                        5.,
                        if active {
                            theme::NAV_SELECTED
                        } else {
                            Color32::from_gray(51)
                        },
                        egui::Stroke::new(
                            1.,
                            if active {
                                theme::ACTIVE
                            } else {
                                theme::TAB_BAR
                            },
                        ),
                        egui::StrokeKind::Inside,
                    );
                    let center = rect.left_center() + vec2(30., 0.);
                    p.rect_filled(
                        egui::Rect::from_center_size(center, vec2(40., 40.)),
                        6.,
                        theme::HOVER,
                    );
                    Glyph::Map.paint(&p, center, theme::ICON);
                    let show_kind = rect.width() > 340.;
                    if show_kind {
                        p.text(
                            rect.right_center() - vec2(16., 0.),
                            egui::Align2::RIGHT_CENTER,
                            kind,
                            egui::FontId::proportional(12.),
                            theme::TEXT,
                        );
                    }
                    let mut body = rect;
                    body.min.x += 62.;
                    body.max.x -= if show_kind { 114. } else { 6. };
                    let p = ui.painter_at(body);
                    for (text, size, y, color) in [
                        (
                            title,
                            13.,
                            -10.,
                            if active { Color32::WHITE } else { theme::TEXT },
                        ),
                        (detail, 11., 10., theme::MUTED),
                    ] {
                        p.text(
                            body.left_center() + vec2(0., y),
                            egui::Align2::LEFT_CENTER,
                            text,
                            egui::FontId::proportional(size),
                            color,
                        );
                    }
                    if response.on_hover_text(&name).clicked() {
                        open = Some(input.clone());
                    }
                }
                if !any {
                    ui.add_space((ui.available_height() * 0.36 - 40.).max(0.));
                    ui.vertical_centered(|ui| {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(46., 38.), egui::Sense::hover());
                        ui.painter().rect_filled(rect, 6., theme::SURFACE);
                        Glyph::Folder.paint(ui.painter(), rect.center(), theme::ICON);
                        ui.label(if self.recent.is_empty() {
                            tr!(workspace.empty_recent)
                        } else {
                            tr!(workspace.no_recent_matches)
                        });
                        ui.weak(tr!(workspace.also_drop_map_yrm_file_into));
                    });
                }
            });
        open
    }
}

impl MapView {
    pub(crate) fn restore_recent(&mut self, storage: &dyn eframe::Storage) {
        if let Some(entries) = storage
            .get_string(STORAGE)
            .and_then(|s| serde_json::from_str::<Vec<MapInput>>(&s).ok())
        {
            for input in entries.into_iter().take(LIMIT).rev() {
                self.workbench.home.remember(input);
            }
        }
    }

    pub(crate) fn save_recent(&self, storage: &mut dyn eframe::Storage) {
        if let Ok(json) = serde_json::to_string(&self.workbench.home.recent) {
            storage.set_string(STORAGE, json);
        }
    }

    pub(crate) fn start_screen(&mut self, ui: &mut egui::Ui, directory: &str) {
        let rect = ui.available_rect_before_wrap();
        ui.painter().rect_filled(rect, 0, theme::PANEL);
        if self.loading {
            self.loading_ui_frames += 1;
            ui.add_space((rect.height() * 0.43 - 52.).max(0.));
            ui.vertical_centered(|ui| {
                theme::mark(ui, 44.);
                ui.add_space(8.);
                ui.strong(tr!(workspace.preparing_map));
                ui.weak(self.stage_label());
                ui.spinner();
            });
            return;
        }
        let narrow = rect.width() < 690.;
        let width = (rect.width() * 0.22).clamp(202., 250.);
        let sidebar = |ui: &mut egui::Ui, view: &mut Self| {
            egui::Frame::new().fill(theme::TAB_BAR).show(ui, |ui| {
                ui.set_width(if narrow { rect.width() } else { width });
                if !narrow {
                    ui.set_min_height(rect.height());
                    egui::Frame::new()
                        .fill(theme::INPUT)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                theme::mark(ui, 28.);
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(tr!(common.editor_title))
                                            .color(Color32::WHITE),
                                    );
                                    ui.small(env!("CARGO_PKG_VERSION"));
                                });
                            });
                        });
                }
                ui.spacing_mut().item_spacing.y = 1.;
                ui.spacing_mut().button_padding.x = 11.;
                if ui
                    .add_sized(
                        [ui.available_width(), 32.],
                        theme::catalog_row(
                            (Glyph::Assets.atom(theme::ICON), tr!(workspace.recent_maps)),
                            true,
                        )
                        .fill(theme::NAV_SELECTED),
                    )
                    .clicked()
                {
                    view.workbench.home.filter.clear();
                }
                for (glyph, label) in [
                    (Glyph::Random, tr!(common.new_random_map)),
                    (Glyph::Settings, tr!(workspace.choose_assets_map)),
                ] {
                    if ui
                        .add_sized(
                            [ui.available_width(), 32.],
                            theme::catalog_row((glyph.atom(theme::ICON), label), false),
                        )
                        .accessible_name(label)
                        .clicked()
                    {
                        if matches!(glyph, Glyph::Settings) {
                            view.show_project_settings()
                        } else {
                            view.show_random_map()
                        }
                    }
                }
            });
        };
        if narrow {
            sidebar(ui, self);
        }
        ui.horizontal_top(|ui| {
            if !narrow {
                ui.allocate_ui_with_layout(
                    vec2(width, rect.height()),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| sidebar(ui, self),
                );
            }
            ui.vertical(|ui| {
                egui::Frame::new()
                    .inner_margin(if narrow { 8 } else { 18 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing = vec2(9., 8.);
                        ui.horizontal_wrapped(|ui| {
                            let full = ui.available_width();
                            ui.add_sized(
                                [(full - 244.).clamp(110., 265.), 32.],
                                theme::search(
                                    &mut self.workbench.home.filter,
                                    tr!(workspace.search_maps),
                                ),
                            )
                            .accessible_name(tr!(workspace.search_maps));
                            ui.add_space((full - 504.).max(0.));
                            for (glyph, label, shortcut) in [
                                (Glyph::Folder, tr!(workspace.open_map), "Ctrl+O"),
                                (Glyph::New, tr!(workspace.new_map), "Ctrl+N"),
                            ] {
                                let new = matches!(glyph, Glyph::New);
                                let button = egui::Button::new((
                                    glyph.atom(if new { Color32::WHITE } else { theme::TEXT }),
                                    label,
                                ))
                                .with_class_if("editor-primary", new);
                                if ui
                                    .add_sized([106., 32.], button)
                                    .accessible_name(label)
                                    .on_hover_text(shortcut)
                                    .clicked()
                                {
                                    if new {
                                        self.show_new_map()
                                    } else {
                                        self.pick_map(directory)
                                    }
                                }
                            }
                        });
                        if let Some(error) = &self.error {
                            ui.colored_label(theme::ERROR, tr!(common.loading_failed))
                                .on_hover_text(error);
                        }
                        if let Some(input) = self.workbench.home.list(ui, directory) {
                            self.open_input(PathBuf::from(directory.trim()), input);
                        }
                    });
            });
        });
    }
}
