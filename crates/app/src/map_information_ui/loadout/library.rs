use super::{MapScene, RichText, Ui, egui, theme, tr};
use crate::i18n::{Language, selected_language};
use ra2_map_assets::sprites::SpritePalette;
use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub(super) struct Library {
    filter: String,
    category: usize,
    source: Weak<SpritePalette>,
    revision: Weak<ra2_map_assets::profile::Revision>,
    textures: HashMap<(String, String), egui::TextureHandle>,
}

pub(super) fn name<'a>(scene: &'a MapScene, id: &'a str) -> &'a str {
    if selected_language() == Language::Chinese {
        scene.catalog.object_name_zh(id)
    } else {
        scene.catalog.object_name(id)
    }
}

pub(super) fn columns(
    ui: &mut Ui,
    library: &mut Library,
    mut left: impl FnMut(&mut Ui, &mut Library),
    mut right: impl FnMut(&mut Ui, &mut Library),
) {
    let w = ui.available_width();
    if w >= 570. {
        let catalog = (w * 0.33).clamp(190., 288.).floor();
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(catalog, 350.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(catalog);
                    left(ui, library);
                },
            );
            ui.add_space(4.);
            ui.vertical(|ui| {
                ui.set_width((w - catalog - 16.).max(300.));
                right(ui, library);
            });
        });
    } else {
        left(ui, library);
        ui.add_space(6.);
        right(ui, library);
    }
}

impl Library {
    pub(super) fn thumbnail(
        &mut self,
        ui: &Ui,
        scene: &MapScene,
        id: &str,
        bounds: egui::Rect,
    ) -> bool {
        if !ui.is_rect_visible(bounds) {
            return false;
        }
        if self.source.as_ptr() != Arc::as_ptr(&scene.sprites) {
            // The first scene of a rules rebuild has only map and cargo art.
            // Keep previously displayed catalog rows until their replacements
            // arrive. Never carry previews across map or resource changes.
            if scene.sprites.complete || self.revision.as_ptr() != Arc::as_ptr(&scene.revision) {
                self.textures.clear();
            } else {
                self.textures.retain(|(_, id), _| {
                    scene
                        .catalog
                        .loadout_unit(id)
                        .is_some_and(|(section, canonical)| {
                            scene.sprites.get(section, canonical).is_none()
                        })
                });
            }
            self.source = Arc::downgrade(&scene.sprites);
            self.revision = Arc::downgrade(&scene.revision);
        }
        let Some((section, canonical)) = scene.catalog.loadout_unit(id) else {
            return false;
        };
        let Some(texture) =
            crate::editing::sprite_texture(&mut self.textures, ui.ctx(), scene, section, canonical)
        else {
            return false;
        };
        let size = texture.resolution_vec2();
        let scale = (bounds.width() / size.x.max(1.))
            .min(bounds.height() / size.y.max(1.))
            .min(1.5);
        ui.painter().image(
            texture.id(),
            egui::Rect::from_center_size(bounds.center(), size * scale),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
        true
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        scene: &MapScene,
        enabled: bool,
        listed: &[String],
        compact: bool,
    ) -> Option<String> {
        let mut added = None;
        theme::section_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.strong(tr!(settings.loadout_library));
            ui.horizontal(|ui| {
                let width = ui.available_width();
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .hint_text(tr!(common.search_name_id))
                        .desired_width((width - 47.).max(60.)),
                )
                .accessible_name(tr!(settings.loadout_empty_id));
                if ui
                    .small_button("×")
                    .accessible_name(tr!(common.clear_search))
                    .clicked()
                {
                    self.filter.clear();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding.x = 5.;
                ui.selectable_value(&mut self.category, 0, tr!(common.all));
                ui.selectable_value(&mut self.category, 1, tr!(editing.infantry));
                ui.selectable_value(&mut self.category, 2, tr!(editing.vehicles));
            });
            let filter = self.filter.trim().to_lowercase();
            let ids: Vec<_> = ["Infantry", "Units"]
                .into_iter()
                .enumerate()
                .filter(|(i, _)| self.category == 0 || self.category == i + 1)
                .flat_map(|(_, section)| {
                    scene
                        .catalog
                        .object_types
                        .get(section)
                        .into_iter()
                        .flatten()
                })
                .filter(|id| {
                    filter.is_empty()
                        || scene.catalog.object_matches(id, &filter)
                        || name(scene, id).to_lowercase().contains(&filter)
                })
                .collect();
            let contains = |id: &str| listed.iter().any(|s| s.eq_ignore_ascii_case(id));
            if ids.is_empty() {
                ui.add(
                    egui::Label::new(
                        RichText::new(tr!(settings.loadout_empty)).color(theme::MUTED),
                    )
                    .wrap(),
                );
            } else {
                egui::ScrollArea::vertical()
                    .id_salt(("catalog", self.category, &filter))
                    .max_height(if compact { 115. } else { 248. })
                    .auto_shrink([false, false])
                    .show_rows(ui, 33., ids.len(), |ui, range| {
                        for i in range {
                            let id = ids[i];
                            if self.unit(ui, scene, id, enabled, contains(id)) {
                                added = Some(id.clone());
                            }
                        }
                    });
            }
            let token = self.filter.trim();
            if !token.is_empty()
                && !token.contains([',', ';'])
                && !token.chars().any(char::is_whitespace)
            {
                let valid = enabled && !contains(token);
                let button =
                    theme::catalog_row(format!("{} · {token}", tr!(settings.loadout_newid)), false);
                if ui
                    .add_enabled(valid, button)
                    .on_hover_text(tr!(settings.loadout_custom_hint))
                    .clicked()
                {
                    added = Some(token.to_owned());
                }
            }
        });
        added
    }
    fn unit(
        &mut self,
        ui: &mut Ui,
        scene: &MapScene,
        id: &str,
        enabled: bool,
        exists: bool,
    ) -> bool {
        let label = name(scene, id);
        let caption = if label == id {
            id.to_owned()
        } else {
            format!("{label} · {id}")
        };

        let response = ui
            .add_enabled(
                enabled && !exists,
                egui::Button::new("")
                    .min_size(egui::vec2(ui.available_width(), 33.))
                    .frame(false),
            )
            .accessible_name(&caption)
            .on_hover_text(&caption);
        let rect = response.rect;
        if response.hovered() {
            ui.painter().rect_filled(rect, 2, theme::SURFACE);
        }
        let box_rect = egui::Rect::from_center_size(
            rect.left_center() + egui::vec2(18., 0.),
            egui::vec2(32., 31.),
        );
        if !self.thumbnail(ui, scene, id, box_rect) {
            ui.painter().text(
                box_rect.center(),
                egui::Align2::CENTER_CENTER,
                if exists { "✓" } else { "+" },
                egui::FontId::proportional(17.),
                theme::ACCENT,
            );
        }
        let color = if response.enabled() {
            theme::TEXT
        } else {
            theme::MUTED
        };
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let at = rect.left_center() + egui::vec2(39., 0.);
        let subtitle = exists || id != label;
        p.text(
            at - egui::vec2(0., if subtitle { 7. } else { 0. }),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(13.),
            color,
        );
        if subtitle {
            p.text(
                at + egui::vec2(0., 8.),
                egui::Align2::LEFT_CENTER,
                if exists {
                    tr!(settings.loadout_restrict)
                } else {
                    id
                },
                egui::FontId::monospace(11.),
                theme::MUTED,
            );
        }
        response.clicked()
    }
}
