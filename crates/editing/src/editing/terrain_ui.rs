//! Terrain authoring palette. Only cached resource data is accessed on the UI thread.
use super::*;
use crate::i18n::tr;
use crate::ui_theme as theme;
use egui::{RichText, TextureHandle};
use ra2_map_assets::{catalog::TerrainBrush, terrain_library::TerrainCategory};
use vera20k_core::map::theater::TileKey;

fn sync_palette(state: &mut editing_ui::EditorUi, scene: &MapScene) {
    let source = Arc::as_ptr(&scene.palette) as usize;
    if state.terrain_palette != source {
        state.textures.clear();
        state.template_textures.clear();
        state.terrain_palette = source;
    }
}

pub(super) fn subtile_texture(
    state: &mut editing_ui::EditorUi,
    ctx: &egui::Context,
    scene: &MapScene,
    key: TileKey,
) -> Option<TextureHandle> {
    sync_palette(state, scene);
    let cache_key = (key.tile_id, key.sub_tile, key.variant);
    if !state.textures.contains_key(&cache_key) {
        let image = scene.palette.images.get(&key)?;
        if state.textures.len() >= 192 {
            state.textures.clear();
        }
        state.textures.insert(
            cache_key,
            ctx.load_texture(
                format!("tile-{cache_key:?}"),
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.info.width as usize, image.info.height as usize],
                    &image.rgba,
                ),
                egui::TextureOptions::NEAREST,
            ),
        );
    }
    state.textures.get(&cache_key).cloned()
}

pub(super) fn template_texture(
    state: &mut editing_ui::EditorUi,
    ctx: &egui::Context,
    scene: &MapScene,
    key: TileKey,
) -> Option<TextureHandle> {
    sync_palette(state, scene);
    let id = (key.tile_id, key.variant);
    if !state.template_textures.contains_key(&id) {
        let image = if state.framework {
            &scene.palette.framework_previews
        } else {
            &scene.palette.previews
        }
        .get(&id)?;
        if state.template_textures.len() >= 128 {
            state.template_textures.clear();
        }
        state.template_textures.insert(
            id,
            ctx.load_texture(
                format!("terrain-template-{}-{}", id.0, id.1),
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.info.width as usize, image.info.height as usize],
                    &image.rgba,
                ),
                egui::TextureOptions::NEAREST,
            ),
        );
    }
    state.template_textures.get(&id).cloned()
}

fn matches_brush(
    scene: &MapScene,
    brush: &TerrainBrush,
    category: Option<TerrainCategory>,
    group: Option<u16>,
    filter: &str,
) -> bool {
    let metadata = scene.palette.groups.get(&brush.key.tile_id);
    category.is_none_or(|c| metadata.is_some_and(|g| g.category == c))
        && group.is_none_or(|id| metadata.is_some_and(|g| g.id == id))
        && (filter.is_empty()
            || brush.label.to_ascii_lowercase().contains(filter)
            || crate::labels::terrain_brush(&brush.label).contains(filter)
            || metadata.is_some_and(|g| {
                let category = g.category.name();
                category.contains(filter)
                    || crate::i18n::text(category)
                        .to_ascii_lowercase()
                        .contains(filter)
            }))
}

/// Anchor complete templates at their lowest available subtile so the low end
/// of a ramp or cliff can follow level-zero ground.
pub(super) fn choices(
    scene: &MapScene,
    category: Option<TerrainCategory>,
    group: Option<u16>,
    subtiles: bool,
    variants: bool,
    filter: &str,
) -> Vec<usize> {
    let mut seen = BTreeSet::new();
    let mut anchors = HashMap::new();
    if !subtiles {
        for (i, brush) in scene.brushes.iter().enumerate() {
            let key = brush.key;
            if !variants && key.variant != 0 {
                continue;
            }
            let Some(cell) = scene
                .palette
                .templates
                .get(&(key.tile_id, key.variant))
                .and_then(|t| t.cells.get(usize::from(key.sub_tile)))
                .and_then(|s| *s)
            else {
                continue;
            };
            let candidate = (cell.height, key.sub_tile, i);
            let best = anchors
                .entry((key.tile_id, key.variant))
                .or_insert(candidate);
            *best = (*best).min(candidate);
        }
    }
    scene
        .brushes
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            (variants || b.key.variant == 0)
                && matches_brush(scene, b, category, group, filter)
                && (subtiles || seen.insert((b.key.tile_id, b.key.variant)))
        })
        .map(|(i, b)| {
            anchors
                .get(&(b.key.tile_id, b.key.variant))
                .map_or(i, |&(_, _, anchor)| anchor)
        })
        .collect()
}

fn fill_choices(scene: &MapScene) -> Vec<usize> {
    scene
        .brushes
        .iter()
        .enumerate()
        .filter_map(|(index, brush)| {
            ra2_map_scene::fill_tools::material(scene, brush)
                .is_ok()
                .then_some(index)
        })
        .collect()
}

impl Editor {
    pub(super) fn terrain_placement_shortcuts(&mut self, ctx: &egui::Context, scene: &MapScene) {
        if self.gesture_active() || self.tool != Tool::Terrain || self.session.document.is_none() {
            return;
        }
        let delta = ctx.input_mut(|i| {
            if i.modifiers.any() {
                return 0;
            }
            i8::from(i.consume_key(egui::Modifiers::NONE, egui::Key::PageUp))
                - i8::from(i.consume_key(egui::Modifiers::NONE, egui::Key::PageDown))
        });
        if delta == 0 {
            return;
        }
        let manual = matches!(
            self.terrain_mode,
            TerrainMode::Subtile | TerrainMode::Template
        );
        let automatic = matches!(
            self.terrain_mode,
            TerrainMode::Plateau
                | TerrainMode::CliffOutline
                | TerrainMode::CliffPolyline
                | TerrainMode::RampEntrance
        );
        if !manual && !automatic {
            return;
        }
        let Some(doc) = self.session.document.as_ref() else {
            return;
        };
        let mut max = if self.terrain_mode == TerrainMode::CliffPolyline {
            127u8
        } else {
            123u8
        };
        let inferred = if manual {
            let Some(brush) = scene.brushes.get(self.brush) else {
                return;
            };
            let Some(t) = scene.palette.templates.get(&(brush.key.tile_id, 0)) else {
                return;
            };
            max = 127
                - t.cells
                    .iter()
                    .flatten()
                    .map(|s| s.height)
                    .max()
                    .unwrap_or(0)
                    .min(127);
            self.gesture
                .terrain_hover
                .map(|at| {
                    let old = terrain_tools::value(doc, scene, at);
                    if self.terrain_mode == TerrainMode::Template {
                        let relative = t
                            .cells
                            .get(brush.key.sub_tile as usize)
                            .and_then(|s| *s)
                            .map_or(0, |s| s.height);
                        terrain_tools::template_placement(doc, scene, brush, at, None)
                            .ok()
                            .and_then(|cells| cells.into_iter().find(|(cell, _)| *cell == at))
                            .map_or(old.level.saturating_sub(relative), |(_, v)| {
                                v.level.saturating_sub(relative)
                            })
                    } else {
                        scene
                            .palette
                            .raw_ids
                            .get(&old.tile)
                            .filter(|tile| {
                                scene
                                    .palette
                                    .groups
                                    .get(tile)
                                    .is_some_and(|g| g.category == TerrainCategory::Cliff)
                            })
                            .and_then(|tile| scene.palette.templates.get(&(*tile, 0)))
                            .and_then(|t| t.cells.get(old.sub as usize))
                            .and_then(|s| *s)
                            .map_or(old.level, |s| old.level.saturating_sub(s.height))
                    }
                })
                .unwrap_or(0)
        } else {
            self.gesture.terrain_hover.map_or(0, |at| {
                if self.terrain_mode == TerrainMode::CliffPolyline {
                    self.cliff_polyline_reference_level(scene, at)
                } else {
                    ra2_map_scene::cliff_authoring::infer_base(doc, scene, at)
                }
            })
        };
        let level = (i16::from(self.template_level.unwrap_or(inferred)) + i16::from(delta))
            .clamp(0, i16::from(max)) as u8;
        self.template_level = Some(level);
        self.status = tr!(terrain.placement_base_level_page_up_page, arg0 = level);
    }

    pub fn set_framework(&mut self, enabled: bool) {
        if self.gesture_active() {
            return;
        }
        self.framework = enabled;
        if self.ui_state.framework != enabled {
            self.ui_state.framework = enabled;
            self.ui_state.textures.clear();
            self.ui_state.template_textures.clear();
        }
    }
    pub fn prepare_cliff_smoke_preview(&mut self, scene: &MapScene) -> Result<()> {
        self.show_library(0, "", "");
        self.ui_state.terrain_category = Some(TerrainCategory::Cliff);
        self.ui_state.terrain_subtiles = false;
        self.brush = choices(scene, Some(TerrainCategory::Cliff), None, false, false, "")
            .into_iter()
            .find(|&i| {
                scene.palette.templates[&(scene.brushes[i].key.tile_id, 0)]
                    .cells
                    .iter()
                    .flatten()
                    .any(|s| s.height > 0)
            })
            .context(tr!(terrain.missing_multi_level_cliff_preview))?;
        self.tool = Tool::Terrain;
        self.terrain_mode = TerrainMode::Template;
        self.template_level = Some(2);
        Ok(())
    }

    fn reset_terrain_filters(&mut self) {
        self.ui_state.filters[0].clear();
        self.ui_state.terrain_category = None;
        self.ui_state.terrain_group = None;
    }

    pub(super) fn terrain_library(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        self.terrain_library_with_header(ui, scene, true, |_| {});
    }

    /// Compose pane controls and terrain filters in one row without disabling
    /// the pane's collapse button when editing is blocked.
    pub fn terrain_library_with_header(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        enabled: bool,
        header: impl FnOnce(&mut egui::Ui),
    ) {
        if self.tool == Tool::Terrain
            && (self.terrain_mode.planned()
                || self.terrain_mode.edits_height()
                || self.terrain_mode == TerrainMode::IceFill)
        {
            ui.horizontal(|ui| {
                header(ui);
                if !enabled {
                    ui.disable();
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(tr!(editing.tool_selects_terrain_current_theater)).small(),
                    )
                    .truncate(),
                );
            });
            return;
        }
        sync_palette(&mut self.ui_state, scene);
        self.set_framework(self.framework);
        let filling = self.terrain_mode == TerrainMode::Fill && self.tool == Tool::Terrain;
        let fill_items = filling.then(|| fill_choices(scene));
        let fill_groups: BTreeSet<_> = fill_items
            .iter()
            .flatten()
            .filter_map(|&i| {
                scene
                    .palette
                    .groups
                    .get(&scene.brushes[i].key.tile_id)
                    .map(|g| g.id)
            })
            .collect();
        let (matching, subtiles) = ui
            .horizontal(|ui| {
                header(ui);
                if !enabled {
                    ui.disable();
                }
                let filtered = !self.ui_state.filters[0].trim().is_empty()
                    || self.ui_state.terrain_category.is_some()
                    || self.ui_state.terrain_group.is_some();
                let filter_label = if filtered {
                    tr!(terrain.filtered)
                } else {
                    tr!(common.filter)
                };
                // Reserve the filter button before sizing the search field.
                // Optional count/selection text yields first on narrow panes.
                let filter_width = ui
                    .painter()
                    .layout_no_wrap(
                        filter_label.into(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        ui.visuals().text_color(),
                    )
                    .size()
                    .x
                    + ui.spacing().button_padding.x * 2.;
                let search_width =
                    (ui.available_width() - filter_width - ui.spacing().item_spacing.x * 2. - 4.)
                        .clamp(24., 240.);
                let can_clear_inline = search_width >= 90.;
                let mut input = egui::TextEdit::singleline(&mut self.ui_state.filters[0])
                    .align(egui::Align2::LEFT_CENTER)
                    .hint_text(tr!(common.filter_name_id))
                    .desired_width(search_width)
                    .min_size(egui::vec2(0., ui.spacing().interact_size.y));
                if can_clear_inline {
                    input = input.margin(egui::Margin {
                        left: 4,
                        right: 30,
                        top: 4,
                        bottom: 4,
                    });
                }
                let search = ui
                    .add(input)
                    .accessible_name(tr!(terrain.search_terrain_tiles))
                    .on_hover_text(tr!(common.filter_name_id));
                if can_clear_inline && !self.ui_state.filters[0].is_empty() {
                    let clear_rect = egui::Rect::from_min_max(
                        egui::pos2(search.rect.right() - 28., search.rect.top()),
                        search.rect.right_bottom(),
                    );
                    if ui
                        .put(clear_rect, egui::Button::new("×").frame(false))
                        .on_hover_text(tr!(common.clear_search))
                        .accessible_name(tr!(common.clear_search))
                        .clicked()
                    {
                        self.ui_state.filters[0].clear();
                        search.request_focus();
                    }
                }
                let text = RichText::new(filter_label);
                ui.menu_button(
                    if filtered {
                        text.color(theme::ACCENT)
                    } else {
                        text
                    },
                    |ui| {
                        ui.set_min_width(220.);
                        if ui
                            .add_enabled(
                                filtered,
                                egui::Button::new(tr!(terrain.reset_terrain_filters)),
                            )
                            .clicked()
                        {
                            self.reset_terrain_filters();
                        }
                        ui.separator();
                        egui::ComboBox::from_id_salt("terrain-category")
                            .width(ui.available_width())
                            .selected_text(
                                self.ui_state
                                    .terrain_category
                                    .map_or(tr!(terrain.all_terrain), |category| {
                                        crate::i18n::text(category.name())
                                    }),
                            )
                            .show_ui(ui, |ui| {
                                let old = self.ui_state.terrain_category;
                                ui.selectable_value(
                                    &mut self.ui_state.terrain_category,
                                    None,
                                    tr!(terrain.all_terrain),
                                );
                                for category in TerrainCategory::ALL {
                                    if scene.palette.groups.values().any(|g| {
                                        g.category == category
                                            && (!filling || fill_groups.contains(&g.id))
                                    }) {
                                        ui.selectable_value(
                                            &mut self.ui_state.terrain_category,
                                            Some(category),
                                            crate::i18n::text(category.name()),
                                        );
                                    }
                                }
                                if old != self.ui_state.terrain_category {
                                    self.ui_state.terrain_group = None;
                                }
                            });
                        let groups: BTreeMap<_, _> = scene
                            .palette
                            .groups
                            .values()
                            .filter(|g| !filling || fill_groups.contains(&g.id))
                            .filter(|g| {
                                self.ui_state
                                    .terrain_category
                                    .is_none_or(|c| c == g.category)
                            })
                            .map(|g| (g.id, g.name.as_str()))
                            .collect();
                        egui::ComboBox::from_id_salt("terrain-group")
                            .width(ui.available_width())
                            .selected_text(
                                self.ui_state
                                    .terrain_group
                                    .and_then(|id| groups.get(&id))
                                    .copied()
                                    .map(crate::labels::terrain)
                                    .unwrap_or_else(|| tr!(terrain.all_terrain_groups).into()),
                            )
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.ui_state.terrain_group,
                                    None,
                                    tr!(terrain.all_terrain_groups),
                                );
                                for (id, name) in &groups {
                                    ui.selectable_value(
                                        &mut self.ui_state.terrain_group,
                                        Some(*id),
                                        format!("{} · #{id}", crate::labels::terrain(name)),
                                    )
                                    .on_hover_text(*name);
                                }
                            });
                        ui.add_enabled_ui(!filling, |ui| {
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut self.ui_state.terrain_subtiles,
                                    false,
                                    tr!(terrain.full_terrain),
                                );
                                ui.selectable_value(
                                    &mut self.ui_state.terrain_subtiles,
                                    true,
                                    tr!(common.subtile),
                                );
                                ui.checkbox(
                                    &mut self.ui_state.terrain_variants,
                                    tr!(terrain.variants),
                                );
                            });
                        });
                    },
                )
                .response
                .on_hover_text(tr!(terrain.categories_template_options))
                .accessible_name(tr!(terrain.categories_template_options));
                let filter = self.ui_state.filters[0].trim().to_ascii_lowercase();
                let subtiles = self.ui_state.terrain_subtiles && !filling;
                let category = self.ui_state.terrain_category;
                let group = self.ui_state.terrain_group;
                let matching = if let Some(mut items) = fill_items {
                    items.retain(|&index| {
                        matches_brush(scene, &scene.brushes[index], category, group, &filter)
                    });
                    items
                } else {
                    choices(
                        scene,
                        category,
                        group,
                        subtiles,
                        self.ui_state.terrain_variants,
                        &filter,
                    )
                };
                if ui.available_width() > 80. {
                    ui.add(
                        egui::Label::new(
                            RichText::new(tr!(
                                terrain.item_count,
                                arg0 = matching.len(),
                                arg1 = if filling {
                                    tr!(terrain.tileable_surfaces)
                                } else if subtiles {
                                    tr!(common.subtile)
                                } else {
                                    tr!(terrain.full_templates)
                                }
                            ))
                            .small(),
                        )
                        .truncate(),
                    );
                }
                if ui.available_width() > 80.
                    && let Some(brush) = scene.brushes.get(self.brush)
                {
                    ui.add(
                        egui::Label::new(
                            RichText::new(crate::labels::terrain_brush(&brush.label))
                                .size(10.)
                                .color(theme::MUTED),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&brush.label);
                }
                (matching, subtiles)
            })
            .inner;
        let query = egui::Id::unique((
            "terrain-library-query",
            self.ui_state.terrain_palette,
            self.ui_state.filters[0].trim().to_ascii_lowercase(),
            self.ui_state.terrain_category.map(|c| c as u8),
            self.ui_state.terrain_group,
            subtiles,
            self.ui_state.terrain_variants,
            filling,
        ));
        let reset_scroll = self.ui_state.terrain_query.replace(query) != Some(query);
        ui.add_enabled_ui(enabled, |ui| {
            if matching.is_empty() {
                ui.label(tr!(terrain.no_matching_terrain_clear_search_select));
                if ui.button(tr!(terrain.reset_terrain_filters)).clicked() {
                    self.reset_terrain_filters();
                }
            }
            let columns = (ui.available_width() / 98.).floor().max(1.) as usize;
            let mut scroll = egui::ScrollArea::vertical()
                .id_salt("terrain-palette")
                .max_height((ui.available_height() - ui.spacing().item_spacing.y).max(0.))
                .min_scrolled_height(0.);
            if reset_scroll {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            scroll.show_rows(ui, 94., matching.len().div_ceil(columns), |ui, rows| {
                let width = (ui.available_width()
                    - ui.spacing().item_spacing.x * (columns - 1) as f32)
                    / columns as f32;
                for row in rows {
                    ui.horizontal(|ui| {
                        for &index in matching.iter().skip(row * columns).take(columns) {
                            let brush = &scene.brushes[index];
                            let key = brush.key;
                            let selected = self.tool == Tool::Terrain
                                && scene.brushes.get(self.brush).is_some_and(|b| {
                                    if subtiles {
                                        b.key == key
                                    } else {
                                        b.key.tile_id == key.tile_id && b.key.variant == key.variant
                                    }
                                });
                            let texture = if subtiles {
                                let cache_key = (key.tile_id, key.sub_tile, key.variant);
                                if !self.ui_state.textures.contains_key(&cache_key)
                                    && let Some(image) = if self.framework {
                                        &scene.palette.framework_images
                                    } else {
                                        &scene.palette.images
                                    }
                                    .get(&key)
                                {
                                    if self.ui_state.textures.len() >= 192 {
                                        self.ui_state.textures.clear();
                                    }
                                    self.ui_state.textures.insert(
                                        cache_key,
                                        ui.ctx().load_texture(
                                            format!("tile-{cache_key:?}"),
                                            egui::ColorImage::from_rgba_unmultiplied(
                                                [
                                                    image.info.width as usize,
                                                    image.info.height as usize,
                                                ],
                                                &image.rgba,
                                            ),
                                            egui::TextureOptions::NEAREST,
                                        ),
                                    );
                                }
                                self.ui_state.textures.get(&cache_key).cloned()
                            } else {
                                template_texture(&mut self.ui_state, ui.ctx(), scene, key)
                            };
                            let response =
                                ui.add_sized([width, 94.], egui::Button::selectable(selected, ""));
                            let response = response.accessible_name(tr!(
                                terrain.terrain_tile_id_name,
                                id = format!("{}:{}:v{}", key.tile_id, key.sub_tile, key.variant),
                                name = crate::labels::terrain_brush(&brush.label)
                            ));
                            let p = ui.painter().with_clip_rect(response.rect);
                            let image_rect = egui::Rect::from_min_max(
                                response.rect.min + egui::vec2(4., 4.),
                                response.rect.max - egui::vec2(4., 22.),
                            );
                            p.rect_filled(image_rect, 0, theme::BACKGROUND);
                            if let Some(texture) = texture {
                                let size = texture.resolution_vec2();
                                let factor = (image_rect.width() / size.x)
                                    .min(image_rect.height() / size.y)
                                    .min(2.);
                                p.image(
                                    texture.id(),
                                    egui::Rect::from_center_size(
                                        image_rect.center(),
                                        size * factor,
                                    ),
                                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                    Color32::WHITE,
                                );
                            }
                            // Paint last so edge-filling thumbnails cannot hide selection.
                            if selected {
                                p.rect_stroke(
                                    image_rect,
                                    0,
                                    egui::Stroke::new(1., theme::ACCENT),
                                    egui::StrokeKind::Inside,
                                );
                            }
                            let mut label = if subtiles {
                                format!("{}:{}", key.tile_id, key.sub_tile)
                            } else {
                                format!("#{}", key.tile_id)
                            };
                            if !filling && self.ui_state.terrain_variants {
                                label.push_str(&format!(" v{}", key.variant));
                            }
                            if let Some(group) = scene.palette.groups.get(&key.tile_id) {
                                label.push_str(" · ");
                                label.push_str(&crate::labels::terrain(&group.name));
                            }
                            let caption_color = if selected {
                                theme::ACCENT
                            } else {
                                theme::MUTED
                            };
                            let mut caption = egui::text::LayoutJob::simple(
                                label,
                                egui::FontId::proportional(11.),
                                caption_color,
                                (response.rect.width() - 8.).max(0.),
                            );
                            caption.wrap.max_rows = 1;
                            caption.wrap.break_anywhere = true;
                            let galley = p.layout_job(caption);
                            let pos = response.rect.center_bottom()
                                - egui::vec2(galley.size().x / 2., 10. + galley.size().y / 2.);
                            p.galley(pos, galley, caption_color);
                            let t = scene.palette.templates.get(&(key.tile_id, key.variant));
                            let hint = format!(
                                "{}\n{}\n{}",
                                crate::labels::terrain_brush(&brush.label),
                                t.map(|t| tr!(
                                    terrain.valid_subtiles,
                                    arg0 = t.width,
                                    arg1 = t.height,
                                    arg2 = t.cells.iter().flatten().count()
                                ))
                                .unwrap_or_default(),
                                if filling {
                                    tr!(terrain.click_select_fill_material_keep_fill)
                                } else if subtiles {
                                    tr!(terrain.click_use_subtile_brush)
                                } else {
                                    tr!(terrain.click_place_full_terrain_adjust_templates)
                                }
                            );
                            if response.on_hover_text(hint).clicked()
                                && let Err(error) =
                                    self.select_prepared_terrain_material(scene, index, subtiles)
                            {
                                self.status = error.to_string();
                            }
                        }
                    });
                }
            });
        });
    }

    pub(super) fn terrain_template_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        self.set_framework(self.framework);
        let Some(brush) = scene.brushes.get(self.brush) else {
            return;
        };
        let group = scene.palette.groups.get(&brush.key.tile_id);
        if let Some(group) = group {
            ui.label(format!(
                "{} · {}",
                crate::i18n::text(group.category.name()),
                crate::labels::terrain(&group.name)
            ))
            .on_hover_text(&group.name);
            let siblings = choices(scene, None, Some(group.id), false, false, "");
            if let Some(pos) = siblings
                .iter()
                .position(|&i| scene.brushes[i].key.tile_id == brush.key.tile_id)
            {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(pos > 0, egui::Button::new(tr!(terrain.previous)))
                        .clicked()
                    {
                        self.brush = siblings[pos - 1];
                    }
                    ui.small(format!("{}/{}", pos + 1, siblings.len()));
                    if ui
                        .add_enabled(
                            pos + 1 < siblings.len(),
                            egui::Button::new(tr!(terrain.next)),
                        )
                        .clicked()
                    {
                        self.brush = siblings[pos + 1];
                    }
                });
            }
        }
        let key = scene.brushes[self.brush].key;
        let Some(t) = scene.palette.templates.get(&(key.tile_id, key.variant)) else {
            return;
        };
        theme::field(
            ui,
            tr!(terrain.template_size),
            tr!(
                terrain.subtiles,
                arg0 = t.width,
                arg1 = t.height,
                arg2 = t.cells.iter().flatten().count()
            ),
        );
        let heights: Vec<_> = t.cells.iter().flatten().map(|s| s.height).collect();
        theme::field(
            ui,
            tr!(terrain.relative_height),
            tr!(
                terrain.min_max,
                min = heights.iter().min().unwrap_or(&0),
                max = heights.iter().max().unwrap_or(&0)
            ),
        );
        let mut fixed = self.template_level.is_some();
        ui.small(tr!(editing.page_up_page_down_adjusts_placement));
        if ui
            .checkbox(&mut fixed, tr!(common.set_template_base_height))
            .changed()
        {
            self.template_level = fixed.then_some(0);
        }
        if let Some(level) = &mut self.template_level {
            ui.add(egui::Slider::new(level, 0..=127).text(tr!(common.base_height)));
            ui.small(tr!(terrain.subtile_height_base_height_template_relative));
        } else {
            ui.small(tr!(terrain.height_follows_cell_under_pointer_anchor));
        }
        if let Some(texture) = template_texture(&mut self.ui_state, ui.ctx(), scene, key) {
            let size = texture.resolution_vec2();
            let scale = ((ui.available_width() - 8.) / size.x)
                .min(90. / size.y)
                .min(2.);
            ui.add(egui::Image::new(&texture).fit_to_exact_size(size * scale));
        }
        ui.small(tr!(terrain.click_diamond_below_select_subtile_aligned));
        if group.is_some_and(|g| g.category == TerrainCategory::Cliff) {
            ui.small(tr!(terrain.cliff_templates_align_their_lowest_subtile));
        }
        let scale = ((ui.available_width() - 8.) / (f32::from(t.width + t.height) * 30.)).min(0.75);
        let size = egui::vec2(
            f32::from(t.width + t.height) * 30.,
            f32::from(t.width + t.height) * 15.,
        ) * scale;
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        let origin = rect.left_top() + egui::vec2(f32::from(t.height) * 30., 15.) * scale;
        for (sub, cell) in t.cells.iter().enumerate() {
            let Some(cell) = cell else { continue };
            let col = sub as u16 % t.width;
            let row = sub as u16 / t.width;
            let center = origin
                + egui::vec2(
                    (f32::from(col) - f32::from(row)) * 30.,
                    f32::from(col + row) * 15.,
                ) * scale;
            let selected = sub == usize::from(key.sub_tile);
            let points = [[0., -14.], [28., 0.], [0., 14.], [-28., 0.]]
                .map(|[x, y]| center + egui::vec2(x, y) * scale);
            ui.painter().add(egui::Shape::convex_polygon(
                points.to_vec(),
                if selected {
                    theme::ACCENT
                } else {
                    theme::BACKGROUND
                },
                egui::Stroke::new(1., theme::MUTED),
            ));
            if scale >= 0.3 {
                ui.painter().text(
                    center,
                    egui::Align2::CENTER_CENTER,
                    cell.height,
                    egui::FontId::monospace(10.),
                    if selected {
                        Color32::BLACK
                    } else {
                        Color32::WHITE
                    },
                );
            }
            if response.clicked()
                && response.interact_pointer_pos().is_some_and(|p| {
                    let d = (p - center) / scale;
                    d.x.abs() / 30. + d.y.abs() / 15. <= 1.
                })
                && let Some(index) = scene.brushes.iter().position(|b| {
                    b.key
                        == TileKey {
                            sub_tile: sub as u8,
                            ..key
                        }
                })
            {
                self.brush = index;
            }
        }
        ui.small(tr!(terrain.numbers_show_relative_heights_highlight));
        if key.variant != 0 {
            ui.small(tr!(terrain.variants_previews_maps_save_base_terrain));
        }
        if group.is_some_and(|g| g.category == TerrainCategory::Bridge) {
            ui.small(tr!(terrain.places_terrain_templates_use_bridge_tool));
        }
    }
}
