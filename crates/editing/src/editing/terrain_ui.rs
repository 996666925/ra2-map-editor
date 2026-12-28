//! Terrain authoring palette. Only cached resource data is accessed on the UI thread.
use super::*;
use crate::i18n::tr;
use crate::ui_theme as theme;
use egui::{RichText, TextureHandle};
use ra2_map_assets::{catalog::TerrainBrush, terrain_library::TerrainCategory};
use std::sync::Weak;
use vera20k_core::map::theater::TileKey;

// The library and the template inspector can both be visible. Keep their
// last results independently so neither evicts the other on each repaint.
#[derive(Default)]
pub(super) struct TerrainChoices {
    palette: Weak<ra2_map_assets::catalog::TerrainPalette>,
    brush_count: usize,
    library: Option<(egui::Id, Arc<[usize]>)>,
    siblings: Option<(u16, Vec<usize>)>,
    fill: Option<FillChoices>,
    cards: HashMap<usize, TerrainCard>,
    framework_subtiles: HashMap<(u16, u8, u8), TextureHandle>,
}

pub(super) fn sync_palette(state: &mut editing_ui::EditorUi, scene: &MapScene) {
    // Scene brushes are cloned from the immutable palette. A weak reference
    // prevents address reuse after reloading resources without retaining them.
    if state.terrain_choices.palette.as_ptr() != Arc::as_ptr(&scene.palette)
        || state.terrain_choices.brush_count != scene.brushes.len()
    {
        state.textures.clear();
        state.template_textures.clear();
        state.terrain_choices = TerrainChoices {
            palette: Arc::downgrade(&scene.palette),
            brush_count: scene.brushes.len(),
            ..Default::default()
        };
    }
}

pub(super) fn subtile_texture(
    state: &mut editing_ui::EditorUi,
    ctx: &egui::Context,
    scene: &MapScene,
    key: TileKey,
) -> Option<TextureHandle> {
    sync_palette(state, scene);
    cached_subtile(state, ctx, scene, key, false)
}

fn cached_subtile(
    state: &mut editing_ui::EditorUi,
    ctx: &egui::Context,
    scene: &MapScene,
    key: TileKey,
    framework: bool,
) -> Option<TextureHandle> {
    // A canvas preview can still request the original image while the
    // terrain library displays framework thumbnails.
    let (cache, images) = if framework {
        (
            &mut state.terrain_choices.framework_subtiles,
            &scene.palette.framework_images,
        )
    } else {
        (&mut state.textures, &scene.palette.images)
    };
    let id = (key.tile_id, key.sub_tile, key.variant);
    if let Some(texture) = cache.get(&id) {
        return Some(texture.clone());
    }
    let image = images.get(&key)?;
    if cache.len() >= 192 {
        cache.clear();
    }
    let texture = ctx.load_texture(
        format!("tile-{id:?}"),
        egui::ColorImage::from_rgba_unmultiplied(
            [image.info.width as usize, image.info.height as usize],
            &image.rgba,
        ),
        egui::TextureOptions::NEAREST,
    );
    cache.insert(id, texture.clone());
    Some(texture)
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

#[derive(Default)]
struct FillChoices {
    items: Vec<usize>,
    groups: BTreeSet<u16>,
}

impl TerrainChoices {
    fn fill(&mut self, scene: &MapScene) -> &FillChoices {
        self.fill.get_or_insert_with(|| {
            let mut fill = FillChoices::default();
            for (i, brush) in scene.brushes.iter().enumerate() {
                if ra2_map_scene::fill_tools::material(scene, brush).is_ok() {
                    fill.items.push(i);
                    if let Some(group) = scene.palette.groups.get(&brush.key.tile_id) {
                        fill.groups.insert(group.id);
                    }
                }
            }
            fill
        })
    }

    fn siblings(&mut self, scene: &MapScene, group: u16) -> &[usize] {
        if self.siblings.as_ref().is_some_and(|(id, _)| *id != group) {
            self.siblings = None;
        }
        &self
            .siblings
            .get_or_insert_with(|| (group, choices(scene, None, Some(group), false, false, "")))
            .1
    }
}

impl editing_ui::EditorUi {
    pub(super) fn terrain_matches(
        &mut self,
        scene: &MapScene,
        filling: bool,
    ) -> (Arc<[usize]>, bool) {
        sync_palette(self, scene);
        let filter = self.filters[0].trim().to_ascii_lowercase();
        let category = self.terrain_category;
        let group = self.terrain_group;
        let subtiles = self.terrain_subtiles && !filling;
        let query = egui::Id::unique((
            "terrain-library-query",
            crate::i18n::selected_language().code(),
            &filter,
            category.map(|c| c as u8),
            group,
            subtiles,
            self.terrain_variants,
            filling,
        ));
        let cache = &mut self.terrain_choices;
        if let Some((previous, items)) = &cache.library
            && *previous == query
        {
            return (items.clone(), false);
        }
        let items: Arc<[usize]> = if filling {
            cache
                .fill(scene)
                .items
                .iter()
                .copied()
                .filter(|&i| matches_brush(scene, &scene.brushes[i], category, group, &filter))
                .collect()
        } else {
            choices(
                scene,
                category,
                group,
                subtiles,
                self.terrain_variants,
                &filter,
            )
            .into()
        };
        // A new query may change language, card format and placement hints.
        // Populate only cards encountered as the user scrolls this result.
        cache.cards.clear();
        cache.library = Some((query, items.clone()));
        (items, true)
    }

    fn terrain_card(&mut self, scene: &MapScene, index: usize, filling: bool) -> &TerrainCard {
        self.terrain_choices.cards.entry(index).or_insert_with(|| {
            TerrainCard::new(
                scene,
                index,
                self.terrain_subtiles && !filling,
                self.terrain_variants,
                filling,
            )
        })
    }
}

struct TerrainCard {
    title: String,
    accessible_name: String,
    caption: String,
    hint: String,
}

impl TerrainCard {
    fn new(scene: &MapScene, index: usize, subtiles: bool, variants: bool, filling: bool) -> Self {
        let brush = &scene.brushes[index];
        let key = brush.key;
        let brush_label = crate::labels::terrain_brush(&brush.label);
        let accessible_name = tr!(
            terrain.terrain_tile_id_name,
            id = format!("{}:{}:v{}", key.tile_id, key.sub_tile, key.variant),
            name = brush_label
        );
        let mut label = if subtiles {
            format!("{}:{}", key.tile_id, key.sub_tile)
        } else {
            format!("#{}", key.tile_id)
        };
        if !filling && variants {
            label.push_str(&format!(" v{}", key.variant));
        }
        if let Some(group) = scene.palette.groups.get(&key.tile_id) {
            label.push_str(" · ");
            label.push_str(&crate::labels::terrain(&group.name));
        }
        let t = scene.palette.templates.get(&(key.tile_id, key.variant));
        let hint = format!(
            "{}\n{}\n{}",
            brush_label,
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

        Self {
            title: brush_label.into_owned(),
            accessible_name,
            caption: label,
            hint,
        }
    }

    fn paint(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        texture: Option<TextureHandle>,
        selected: bool,
    ) {
        let p = ui.painter().with_clip_rect(rect);
        let image_rect = egui::Rect::from_min_max(
            rect.min + egui::vec2(4., 4.),
            rect.max - egui::vec2(4., 22.),
        );
        p.rect_filled(image_rect, 4, theme::CHROME);
        if let Some(texture) = texture {
            let size = texture.resolution_vec2();
            let factor = (image_rect.width() / size.x)
                .min(image_rect.height() / size.y)
                .min(2.);
            p.image(
                texture.id(),
                egui::Rect::from_center_size(image_rect.center(), size * factor),
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE,
            );
        }
        // Paint last so edge-filling thumbnails cannot hide selection.
        if selected {
            p.rect_stroke(
                image_rect,
                4,
                egui::Stroke::new(1.5, theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        let caption_color = if selected {
            Color32::WHITE
        } else {
            theme::TEXT
        };
        let mut caption = egui::text::LayoutJob::simple(
            self.caption.clone(),
            egui::FontId::proportional(11.),
            caption_color,
            (rect.width() - 8.).max(0.),
        );
        caption.wrap.max_rows = 1;
        caption.wrap.break_anywhere = true;
        let galley = p.layout_job(caption);
        let pos =
            rect.center_bottom() - egui::vec2(galley.size().x / 2., 10. + galley.size().y / 2.);
        p.galley(pos, galley, caption_color);
    }
}

impl Editor {
    pub(super) fn terrain_placement_shortcuts(&mut self, ctx: &egui::Context, scene: &MapScene) {
        if self.gesture_active()
            || self.tool != Tool::Terrain
            || self.session.document.is_none()
            || self.two_point_ramp_selected()
        {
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
            // Only template previews share cache keys between display modes.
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
        let (matching, reset_scroll) = ui
            .horizontal(|ui| {
                header(ui);
                if !enabled {
                    ui.disable();
                }
                self.terrain_search(ui, scene, filling);
                let (matching, reset_scroll) = self.ui_state.terrain_matches(scene, filling);
                self.terrain_summary(ui, scene, filling, matching.len());
                (matching, reset_scroll)
            })
            .inner;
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
                            self.terrain_button(ui, scene, index, width, filling);
                        }
                    });
                }
            });
        });
    }

    fn terrain_search(&mut self, ui: &mut egui::Ui, scene: &MapScene, filling: bool) {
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
        let mut input = theme::search(&mut self.ui_state.filters[0], tr!(common.filter_name_id))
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
            .add_sized([search_width, ui.spacing().interact_size.y], input)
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
            |ui| self.terrain_filter_menu(ui, scene, filtered, filling),
        )
        .response
        .on_hover_text(tr!(terrain.categories_template_options))
        .accessible_name(tr!(terrain.categories_template_options));
    }

    fn terrain_filter_menu(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        filtered: bool,
        filling: bool,
    ) {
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
        let fill_groups = if filling {
            Some(&self.ui_state.terrain_choices.fill(scene).groups)
        } else {
            None
        };
        let allowed = |id| fill_groups.is_none_or(|groups| groups.contains(&id));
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
                    if scene
                        .palette
                        .groups
                        .values()
                        .any(|g| g.category == category && allowed(g.id))
                    {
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
            .filter(|g| allowed(g.id))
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
                crate::ui_theme::check(
                    ui,
                    &mut self.ui_state.terrain_variants,
                    tr!(terrain.variants),
                );
            });
        });
    }

    fn terrain_summary(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        filling: bool,
        count: usize,
    ) {
        let subtiles = self.ui_state.terrain_subtiles && !filling;
        if ui.available_width() > 80. {
            ui.add(
                egui::Label::new(
                    RichText::new(tr!(
                        terrain.item_count,
                        arg0 = count,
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
                    RichText::new(&self.ui_state.terrain_card(scene, self.brush, filling).title)
                        .size(10.)
                        .color(theme::MUTED),
                )
                .truncate(),
            )
            .on_hover_text(&brush.label);
        }
    }

    fn terrain_button(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        index: usize,
        width: f32,
        filling: bool,
    ) {
        let key = scene.brushes[index].key;
        let subtiles = self.ui_state.terrain_subtiles && !filling;
        let selected = self.tool == Tool::Terrain
            && scene.brushes.get(self.brush).is_some_and(|b| {
                b.key.tile_id == key.tile_id
                    && b.key.variant == key.variant
                    && (!subtiles || b.key.sub_tile == key.sub_tile)
            });
        let response = ui.add_sized([width, 94.], egui::Button::selectable(selected, ""));
        // show_rows can include a clipped row. Keep widget IDs, accessibility
        // and keyboard activation, but skip its uploads and text layout.
        let visible = ui.is_rect_visible(response.rect);
        let texture = if !visible {
            None
        } else if subtiles {
            cached_subtile(&mut self.ui_state, ui.ctx(), scene, key, self.framework)
        } else {
            template_texture(&mut self.ui_state, ui.ctx(), scene, key)
        };
        let card = self.ui_state.terrain_card(scene, index, filling);
        let response = response.accessible_name(&card.accessible_name);
        if visible {
            card.paint(ui, response.rect, texture, selected);
        }
        if response.on_hover_text(&card.hint).clicked()
            && let Err(error) = self.select_prepared_terrain_material(scene, index, subtiles)
        {
            self.status = error.to_string();
        }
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
            sync_palette(&mut self.ui_state, scene);
            let siblings = self.ui_state.terrain_choices.siblings(scene, group.id);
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
        let mut heights = t.cells.iter().flatten().map(|s| s.height);
        let first = heights.next().unwrap_or(0);
        let (min, max) = heights.fold((first, first), |(min, max), h| (min.min(h), max.max(h)));
        theme::field(
            ui,
            tr!(terrain.relative_height),
            tr!(terrain.min_max, min = min, max = max),
        );
        let mut fixed = self.template_level.is_some();
        ui.small(tr!(editing.page_up_page_down_adjusts_placement));
        if crate::ui_theme::check(ui, &mut fixed, tr!(common.set_template_base_height)).changed() {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framework_toggle_keeps_subtiles_separate_and_refreshes_templates() {
        let scene = crate::test_support::terrain_scene();
        let (mut editor, ctx, root) = crate::test_support::editor();
        let key = scene.brushes[0].key;
        let original = subtile_texture(&mut editor.ui_state, &ctx, &scene, key).unwrap();
        let preview = template_texture(&mut editor.ui_state, &ctx, &scene, key).unwrap();

        editor.set_framework(true);
        let schematic = cached_subtile(&mut editor.ui_state, &ctx, &scene, key, true).unwrap();
        assert_ne!(schematic.id(), original.id());
        assert_eq!(
            subtile_texture(&mut editor.ui_state, &ctx, &scene, key)
                .unwrap()
                .id(),
            original.id()
        );
        assert_ne!(
            template_texture(&mut editor.ui_state, &ctx, &scene, key)
                .unwrap()
                .id(),
            preview.id()
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn terrain_cards_follow_the_current_query_and_language() {
        let mut scene = crate::test_support::terrain_scene();
        scene.brushes[0].label = "Water Cliffs · cliff01.tem · 0:0 · v0".into();
        let mut state = editing_ui::EditorUi::default();
        state.terrain_matches(&scene, false);
        assert!(state.terrain_choices.cards.is_empty());
        let card = state.terrain_card(&scene, 0, false);
        assert!(card.accessible_name.contains("水面悬崖"));
        assert!(
            card.hint
                .contains(tr!(terrain.click_place_full_terrain_adjust_templates))
        );
        assert!(card.caption.starts_with('#'));
        let caption = card.caption.as_ptr();
        state.terrain_matches(&scene, false);
        assert_eq!(
            state.terrain_card(&scene, 0, false).caption.as_ptr(),
            caption
        );
        state.terrain_subtiles = true;
        state.terrain_variants = true;
        state.terrain_matches(&scene, false);
        let card = state.terrain_card(&scene, 0, false);
        assert!(card.caption.contains(":0 v0"));
        assert!(card.hint.contains(tr!(terrain.click_use_subtile_brush)));
        state.terrain_matches(&scene, true);
        let card = state.terrain_card(&scene, 0, true);
        assert!(!card.caption.contains(" v0"));
        assert!(
            card.hint
                .contains(tr!(terrain.click_select_fill_material_keep_fill))
        );
        let _english = crate::i18n::enter(crate::i18n::Language::English);
        state.terrain_matches(&scene, true);
        let card = state.terrain_card(&scene, 0, true);
        assert!(card.accessible_name.contains("Water Cliffs"));
        assert!(
            card.hint
                .contains(tr!(terrain.click_select_fill_material_keep_fill))
        );
    }
}
