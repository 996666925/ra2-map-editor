use super::*;
use crate::i18n::tr;
use crate::ui_theme::{self as theme, Icon};
use egui::{RichText, TextureHandle};
use ra2_map_document::{mission::schema::MAX_WAYPOINT_INDEX, region::OBJECT_SECTIONS};

#[derive(Default)]
pub(super) struct EditorUi {
    pub framework: bool,
    pub(super) layer_selection: super::bridge_layers::Selection,
    pub framework_textures: crate::framework_view::Textures,
    pub(super) tab: u8,
    pub(super) terrain_page: tool_palette::TerrainPage,
    pub(super) filters: [String; 5],
    object_category: Option<&'static str>,
    pub sprite_source: Option<Arc<ra2_map_assets::sprites::SpritePalette>>,
    pub sprites: HashMap<(String, String), TextureHandle>,
    pub map_sprites: HashMap<usize, TextureHandle>,
    pub textures: HashMap<(u16, u8, u8), TextureHandle>,
    pub terrain_choices: terrain_ui::TerrainChoices,
    pub template_textures: HashMap<(u16, u8), TextureHandle>,
    pub terrain_category: Option<ra2_map_assets::terrain_library::TerrainCategory>,
    pub terrain_group: Option<u16>,
    pub terrain_subtiles: bool,
    pub terrain_variants: bool,
}

pub(super) fn map_sprite_texture(
    cache: &mut HashMap<usize, TextureHandle>,
    ctx: &egui::Context,
    image: &Arc<ra2_map_assets::assets::DecodedImage>,
) -> egui::TextureId {
    let key = Arc::as_ptr(image) as usize;
    cache
        .entry(key)
        .or_insert_with(|| {
            ctx.load_texture(
                format!("map-object-{key}"),
                egui::ColorImage::from_rgba_unmultiplied(
                    [image.info.width as usize, image.info.height as usize],
                    &image.rgba,
                ),
                egui::TextureOptions::NEAREST,
            )
        })
        .id()
}

impl Editor {
    pub(super) fn height_change(&self) -> terrain_tools::HeightChange {
        if self.height_absolute {
            terrain_tools::HeightChange::To(self.height_target)
        } else {
            terrain_tools::HeightChange::Step(self.height_step)
        }
    }

    fn height_change_options(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.height_absolute, false, tr!(editing.change_levels));
            ui.selectable_value(
                &mut self.height_absolute,
                true,
                tr!(editing.set_target_height),
            );
        });
        if self.height_absolute {
            ui.add(
                egui::Slider::new(
                    &mut self.height_target,
                    0..=terrain_tools::MAX_TERRAIN_LEVEL,
                )
                .text(tr!(common.target_height)),
            );
            ui.small(tr!(editing.raise_lifts_ground_below_target_lower));
            if !self.smooth_heights {
                ui.small(tr!(editing.cliff_targets_refer_cliff_top_complete));
            }
        } else {
            ui.add(
                egui::Slider::new(&mut self.height_step, 1..=terrain_tools::MAX_TERRAIN_LEVEL)
                    .text(tr!(editing.levels_per_stroke)),
            );
        }
    }

    pub fn show_library(&mut self, tab: u8, section: &str, filter: &str) {
        self.ui_state.tab = tab;
        self.ui_state.filters[tab as usize] = filter.into();
        if tab == 0 {
            self.ui_state.terrain_group = None;
            self.ui_state.terrain_category = None;
            self.ui_state.terrain_variants = filter.starts_with('v');
        }
        if tab == 1 {
            self.ui_state.object_category = OBJECT_SECTIONS.into_iter().find(|id| *id == section);
        }
        if !section.is_empty() {
            self.section = section.into();
        }
    }
    pub fn document_actions(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        toolbar_button_height: f32,
    ) {
        ui.add_enabled_ui(
            self.session.document.is_some() && !self.saving && !self.gesture_active(),
            |ui| {
                if theme::button_with_height(ui, Icon::Save, "", 28., toolbar_button_height, false)
                    .on_hover_text(tr!(editing.save_current_map_ctrl_s))
                    .clicked()
                {
                    self.save_requested = Some(false);
                }
            },
        );
        let (undo, redo) = self
            .session
            .document
            .as_ref()
            .map(|doc| {
                (
                    doc.history_display_name(false).map(str::to_owned),
                    doc.history_display_name(true).map(str::to_owned),
                )
            })
            .unwrap_or_default();
        ui.add_enabled_ui(
            undo.is_some() || self.gesture_active() || self.object_properties_dirty(),
            |ui| {
                if theme::button_with_height(ui, Icon::Undo, "", 28., toolbar_button_height, false)
                    .on_hover_text(if self.gesture_active() {
                        tr!(editing.cancel_current_stroke_ctrl_z_esc).into()
                    } else if self.object_properties_dirty() {
                        tr!(editing.cancel_property_input_ctrl_z).into()
                    } else {
                        tr!(editing.undo_hint, arg0 = undo.unwrap_or_default())
                    })
                    .clicked()
                {
                    self.history(false, scene);
                }
            },
        );
        ui.add_enabled_ui(redo.is_some(), |ui| {
            if theme::button_with_height(ui, Icon::Redo, "", 28., toolbar_button_height, false)
                .on_hover_text(tr!(editing.redo_hint, arg0 = redo.unwrap_or_default()))
                .clicked()
            {
                self.history(true, scene);
            }
        });
    }
    fn library_tabs(&mut self, ui: &mut egui::Ui, enabled: bool) {
        // Keep each tab in the caller's wrap flow. A nested scope would make
        // every wrapped line start after the title, wasting narrow-pane space.
        let padding = ui.spacing().button_padding.x;
        let spacing = ui.spacing().item_spacing.x;
        ui.spacing_mut().button_padding.x = 4.;
        ui.spacing_mut().item_spacing.x = 3.;
        for (index, name) in [
            (0, tr!(common.terrain)),
            (1, tr!(common.objects)),
            (2, tr!(common.waypoints)),
            (3, tr!(editing.overlay)),
            (4, tr!(common.animations)),
        ] {
            if theme::navigation_tab(ui, name, self.ui_state.tab == index, enabled).clicked() {
                self.ui_state.tab = index;
                ui.ctx().request_repaint();
            }
        }
        ui.spacing_mut().button_padding.x = padding;
        ui.spacing_mut().item_spacing.x = spacing;
    }

    /// Terrain thumbnails have a separate workspace pane. Other catalogs
    /// remain in the authoring sidebar together with their category tabs.
    pub fn terrain_library_active(&self) -> bool {
        self.ui_state.tab == 0
    }

    pub fn toolbox(&mut self, ui: &mut egui::Ui, scene: Option<&MapScene>) {
        let sidebar_width = ui.available_width();
        ui.horizontal_wrapped(|ui| self.library_tabs(ui, !self.gesture_active()));
        if self.ui_state.tab == 0 {
            self.terrain_tools(
                ui,
                scene.is_some_and(|scene| scene.palette.bundled_ice_sets.is_some()),
            );
        }
        let Some(scene) = scene else {
            ui.add_space(24.);
            ui.label(RichText::new(tr!(editing.open_map_first)).color(theme::MUTED));
            ui.small(tr!(editing.terrain_tiles_appear_separate_panel_select));
            return;
        };
        ui.add_space(4.);
        theme::section(ui, tr!(editing.symmetry), "");
        let mut configuration = self.symmetry_configuration(scene);
        ui.add_enabled_ui(!self.gesture_active(), |ui| {
            use ra2_map_mcp::contracts::SymmetryMode as Mode;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut configuration.mode, Mode::Off, tr!(common.off));
                ui.selectable_value(
                    &mut configuration.mode,
                    Mode::Horizontal,
                    tr!(editing.horizontal_axis),
                );
                ui.selectable_value(
                    &mut configuration.mode,
                    Mode::Vertical,
                    tr!(editing.vertical_axis),
                );
            });
            let axis = match configuration.mode {
                Mode::Off => None,
                Mode::Horizontal => Some((
                    &mut configuration.horizontal_offset,
                    (scene.source.header.height as i16 - 1).max(0),
                )),
                Mode::Vertical => Some((
                    &mut configuration.vertical_offset,
                    (scene.source.header.width as i16 - 1).max(0),
                )),
            };
            if let Some((offset, limit)) = axis {
                ui.horizontal_wrapped(|ui| {
                    ui.label(tr!(editing.axis_offset));
                    ui.add(egui::DragValue::new(&mut *offset).range(-limit..=limit));
                    if ui
                        .add_enabled(*offset != 0, egui::Button::new(tr!(common.center)))
                        .clicked()
                    {
                        *offset = 0;
                    }
                });
                ui.small(match configuration.mode {
                    Mode::Horizontal => tr!(editing.move_map_rows_positive_values_move),
                    _ => tr!(editing.move_map_columns_positive_values_move),
                });
            }
        });
        if configuration != self.symmetry_configuration(scene) {
            self.set_symmetry_configuration(scene, configuration)
                .expect("GUI symmetry range");
        }
        if self.tool != Tool::Select {
            ui.add_space(4.);
            ui.add_enabled_ui(!self.gesture_active(), |ui| {
                if self.tool == Tool::Terrain && self.terrain_mode == TerrainMode::Fill {
                    self.fill_controls(ui);
                }
                if self.tool == Tool::Terrain
                    && matches!(
                        self.terrain_mode,
                        TerrainMode::Subtile | TerrainMode::Template | TerrainMode::Fill
                    )
                {
                    egui::CollapsingHeader::new(tr!(
                        editing.options,
                        arg0 = crate::i18n::text(self.terrain_mode.name())
                    ))
                    .id_salt(("terrain-mode-options", self.terrain_mode.name()))
                    .show(ui, |ui| self.tool_options(ui, scene));
                } else {
                    self.tool_options(ui, scene);
                }
            });
            ui.separator();
        }
        if self.ui_state.tab == 0
            && self.tool == Tool::Terrain
            && (self.terrain_mode.planned()
                || self.terrain_mode.edits_height()
                || self.terrain_mode == TerrainMode::IceFill)
        {
            if self.terrain_mode != TerrainMode::IceFill {
                ui.small(tr!(editing.tool_selects_terrain_current_theater));
            }
            if ui
                .add_enabled(
                    !self.gesture_active(),
                    egui::Button::new(tr!(editing.place_terrain_templates_manually)),
                )
                .on_hover_text(tr!(editing.switch_full_templates_select_cliffs_slopes))
                .clicked()
            {
                self.activate_terrain_mode(TerrainMode::Template);
            }
            return;
        }
        if !self.terrain_library_active() {
            theme::section(ui, tr!(editing.asset_library), "");
            ui.add_enabled_ui(!self.gesture_active(), |ui| {
                // Long option rows above must not widen the catalog past its dock.
                ui.set_max_width(sidebar_width);
                self.asset_library(ui, Some(scene))
            });
        }
    }

    pub fn asset_library(&mut self, ui: &mut egui::Ui, scene: Option<&MapScene>) {
        let Some(scene) = scene else {
            ui.label(tr!(editing.open_map_first));
            return;
        };
        if !scene.sprites.complete {
            ui.small(tr!(editing.full_asset_library_still_loading_place));
        }
        if self.ui_state.tab == 0
            && self.tool == Tool::Terrain
            && (self.terrain_mode.planned()
                || self.terrain_mode.edits_height()
                || self.terrain_mode == TerrainMode::IceFill)
        {
            ui.small(tr!(editing.tool_selects_terrain_current_theater));
            return;
        }
        if self.ui_state.tab != 0 && self.ui_state.tab != 2 {
            ui.horizontal(|ui| {
                let search_width = if self.ui_state.tab == 1 {
                    (ui.available_width() - 144.).max(60.)
                } else {
                    ui.available_width()
                };
                ui.add_sized(
                    [search_width, ui.spacing().interact_size.y],
                    theme::search(
                        &mut self.ui_state.filters[self.ui_state.tab as usize],
                        tr!(common.filter_name_id),
                    ),
                )
                .accessible_name(tr!(common.filter_name_id));
                if self.ui_state.tab == 1 {
                    egui::ComboBox::from_id_salt("palette-object-category")
                        .width(120_f32.min(ui.available_width()))
                        .selected_text(category(self.ui_state.object_category))
                        .show_ui(ui, |ui| {
                            for section in std::iter::once(None).chain(OBJECT_SECTIONS.map(Some)) {
                                ui.selectable_value(
                                    &mut self.ui_state.object_category,
                                    section,
                                    category(section),
                                );
                            }
                        });
                }
            });
        }
        let filter = self.ui_state.filters[self.ui_state.tab as usize]
            .trim()
            .to_ascii_lowercase();
        match self.ui_state.tab {
            0 => self.terrain_library(ui, scene),
            1 | 4 => {
                let animations = self.ui_state.tab == 4;
                let sections: &[&str] = if animations {
                    &["Animations"]
                } else if let Some(section) = &self.ui_state.object_category {
                    std::slice::from_ref(section)
                } else {
                    &OBJECT_SECTIONS
                };
                let mut total = 0;
                let mut matching = Vec::new();
                for &section in sections {
                    if let Some(types) = scene.catalog.object_types.get(section) {
                        total += types.len();
                        matching.extend(
                            types
                                .iter()
                                .filter(|id| scene.catalog.object_matches(id, &filter))
                                .map(|id| (section, id)),
                        );
                    }
                }
                matching.sort_by_key(|&(section, id)| {
                    scene
                        .sprites
                        .get(section, id)
                        .is_none_or(|p| p.image.is_none())
                });
                ui.label(
                    RichText::new(tr!(editing.objects, arg0 = matching.len(), arg1 = total))
                        .color(theme::MUTED)
                        .size(11.),
                );
                if animations {
                    ui.small(tr!(editing.animation_preview_game_spawning_controlled));
                }
                let columns = (ui.available_width() / 190.).floor().max(1.) as usize;
                egui::ScrollArea::vertical()
                    .id_salt("object-palette")
                    // Keep the catalog reachable by the outer sidebar scroll,
                    // even when the tool parameters use the available height.
                    .max_height((ui.clip_rect().bottom() - ui.cursor().top() - 12.).max(90.))
                    .show_rows(ui, 40., matching.len().div_ceil(columns), |ui, rows| {
                        let width = (ui.available_width()
                            - ui.spacing().item_spacing.x * (columns - 1) as f32)
                            / columns as f32;

                        for row in rows {
                            ui.horizontal(|ui| {
                                for &(section, id) in
                                    matching.iter().skip(row * columns).take(columns)
                                {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(width, 40.),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            let texture = sprite_texture(
                                                &mut self.ui_state.sprites,
                                                ui.ctx(),
                                                scene,
                                                section,
                                                id,
                                            );
                                            let detail = || {
                                                scene
                                                    .sprites
                                                    .get(section, id)
                                                    .map(|p| p.detail.to_string())
                                                    .unwrap_or_else(|| tr!(common.no_image).into())
                                            };
                                            theme::thumbnail(ui, texture.as_ref(), detail);
                                            let ready = scene.sprites.object_is_ready(section, id);
                                            if ui
                                                .add_enabled_ui(ready, |ui| {
                                                    ui.add_sized(
                                                        [ui.available_width(), 40.],
                                                        theme::catalog_row(
                                                            scene.catalog.object_label(id),
                                                            self.type_id == *id
                                                                && (animations
                                                                    || self.section == section),
                                                        ),
                                                    )
                                                })
                                                .inner
                                                .on_hover_ui(|ui| {
                                                    ui.label(scene.catalog.object_label(id));
                                                    ui.label(detail());
                                                    if let Some(texture) = sprite_texture(
                                                        &mut self.ui_state.sprites,
                                                        ui.ctx(),
                                                        scene,
                                                        section,
                                                        id,
                                                    ) {
                                                        ui.image((
                                                            texture.id(),
                                                            fit_size(
                                                                texture.resolution_vec2(),
                                                                egui::vec2(240., 180.),
                                                            ),
                                                        ));
                                                    }
                                                })
                                                .clicked()
                                            {
                                                if animations {
                                                    self.type_id = id.clone();
                                                    self.tool = Tool::Select;
                                                } else {
                                                    if let Err(error) = self
                                                        .select_object_material(scene, section, id)
                                                    {
                                                        self.status = error.to_string();
                                                    }
                                                }
                                            }
                                        },
                                    );
                                }
                            });
                        }
                    });
            }
            3 => {
                ui.small(tr!(editing.walls_bridges_crates_other_overlays_one));
                let entries: Vec<_> = scene
                    .catalog
                    .overlays
                    .iter()
                    .enumerate()
                    .filter(|(_, id)| scene.catalog.object_matches(id, &filter))
                    .collect();
                ui.small(tr!(
                    editing.overlays,
                    arg0 = entries.len(),
                    arg1 = scene.catalog.overlays.len()
                ));
                let columns = (ui.available_width() / 190.).floor().max(1.) as usize;
                egui::ScrollArea::vertical()
                    .id_salt("overlay-palette")
                    // Keep the catalog reachable by the outer sidebar scroll,
                    // even when the tool parameters use the available height.
                    .max_height((ui.clip_rect().bottom() - ui.cursor().top() - 12.).max(90.))
                    .show_rows(ui, 40., entries.len().div_ceil(columns), |ui, rows| {
                        let width = (ui.available_width()
                            - ui.spacing().item_spacing.x * (columns - 1) as f32)
                            / columns as f32;

                        for row in rows {
                            ui.horizontal(|ui| {
                                for &(index, id) in entries.iter().skip(row * columns).take(columns)
                                {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(width, 40.),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            let texture = sprite_texture(
                                                &mut self.ui_state.sprites,
                                                ui.ctx(),
                                                scene,
                                                "Overlay",
                                                id,
                                            );
                                            let detail = || {
                                                scene
                                                    .sprites
                                                    .get("Overlay", id)
                                                    .map(|p| p.detail.to_string())
                                                    .unwrap_or_else(|| tr!(common.no_image).into())
                                            };
                                            theme::thumbnail(ui, texture.as_ref(), detail);
                                            let ready = scene.sprites.complete
                                                || scene
                                                    .sprites
                                                    .overlay_frames
                                                    .contains_key(&(id.clone(), 0));
                                            let response = ui
                                                .add_enabled_ui(
                                                    ready
                                                        && self.document().is_some_and(|doc| {
                                                            index < doc.base.overlay_type_limit()
                                                        }),
                                                    |ui| {
                                                        ui.add_sized(
                                                            [ui.available_width(), 40.],
                                                            theme::catalog_row(
                                                                format!(
                                                                    "{index}: {}",
                                                                    scene.catalog.object_label(id)
                                                                ),
                                                                self.tool == Tool::Overlay
                                                                    && usize::from(self.overlay_id)
                                                                        == index,
                                                            ),
                                                        )
                                                    },
                                                )
                                                .inner
                                                .on_hover_ui(|ui| {
                                                    ui.label(scene.catalog.object_label(id));
                                                    ui.label(detail());
                                                });
                                            if response.clicked()
                                                && let Err(error) =
                                                    self.select_overlay_material(scene, id)
                                            {
                                                self.status = error.to_string();
                                            }
                                        },
                                    );
                                }
                            });
                        }
                    });
            }
            _ => {
                ui.label(
                    RichText::new(tr!(editing.skirmish_starts))
                        .color(theme::MUTED)
                        .size(11.),
                );
                egui::ScrollArea::vertical()
                    .id_salt("player-start-palette")
                    .max_height(110.)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for index in 0..u32::from(crate::new_map::MAX_PLAYERS) {
                                if ui
                                    .add_sized(
                                        [44., 30.],
                                        egui::Button::new(format!("{:02}", index))
                                            .selected(self.waypoint == index),
                                    )
                                    .clicked()
                                {
                                    self.waypoint = index;
                                    self.tool = Tool::Waypoint;
                                }
                            }
                        })
                    });
                ui.add_space(8.);
                ui.label(
                    RichText::new(tr!(editing.map_waypoints))
                        .color(theme::MUTED)
                        .size(11.),
                );
                let count = self.marker_cache.waypoint_count();
                egui::ScrollArea::vertical()
                    .id_salt("waypoint-palette")
                    // Keep the catalog reachable by the outer sidebar scroll,
                    // even when the tool parameters use the available height.
                    .max_height((ui.clip_rect().bottom() - ui.cursor().top() - 12.).max(90.))
                    .show_rows(ui, 28., count, |ui, rows| {
                        for index in rows {
                            let marker = self.marker_cache.waypoint_at_row(index);
                            let (id, cell) = (marker.id, marker.cell);
                            let key = &self.records[&id].key;
                            if ui
                                .add_sized(
                                    [ui.available_width(), 28.],
                                    theme::catalog_row(
                                        tr!(
                                            editing.waypoint_key,
                                            key = key,
                                            arg0 = cell[0],
                                            arg1 = cell[1]
                                        ),
                                        self.selected == Some(id),
                                    ),
                                )
                                .clicked()
                            {
                                self.select_from_canvas(Some(id));
                                self.tool = Tool::Select;
                            }
                        }
                    });
            }
        }
    }
    pub(super) fn height_pick_options(&mut self, ui: &mut egui::Ui) {
        let flatten = self.terrain_mode == TerrainMode::Flatten;
        if flatten {
            if crate::ui_theme::check(
                ui,
                &mut self.flatten_fixed,
                tr!(editing.fixed_target_height),
            )
            .changed()
                && !self.flatten_fixed
            {
                self.gesture.picking_height = false;
            }
            if !self.flatten_fixed {
                ui.small(tr!(editing.each_stroke_samples_pressed_cell_hold));
            }
        }
        if ui
            .add_enabled(
                !flatten || self.flatten_fixed,
                egui::Slider::new(
                    &mut self.flatten_level,
                    0..=terrain_tools::MAX_TERRAIN_LEVEL,
                )
                .text(tr!(common.target_height)),
            )
            .changed()
        {
            self.gesture.picking_height = false;
        }
        if ui
            .toggle_value(&mut self.gesture.picking_height, tr!(editing.pick_height))
            .clicked()
            && flatten
            && self.gesture.picking_height
        {
            self.flatten_fixed = true;
        }
        if self.gesture.picking_height {
            ui.small(tr!(terrain.click_cliff_ground_cell_pick_height));
        }
    }

    pub fn tool_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        if self.tool == Tool::Place {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(tr!(editing.placement_settings))
                        .strong()
                        .size(13.),
                );
                ui.small(tr!(common.controls_help)).on_hover_ui(|ui| {
                    ui.small(tr!(editing.outlines_show_footprint_red_indicates_bounds));
                    ui.small(tr!(editing.left_drag_place_repeatedly_once_per));
                    ui.small(tr!(editing.axis_lock_stroke_hint));
                    ui.small(tr!(editing.release_apply_esc_right_click_cancels));
                });
            });
            ui.add_space(2.);
        } else {
            theme::section(
                ui,
                if self.tool == Tool::Terrain {
                    crate::i18n::text(self.terrain_mode.name())
                } else {
                    self.tool.name()
                },
                "",
            );
        }
        if self.session.document.is_none() {
            ui.label(
                RichText::new(
                    scene
                        .source
                        .edit_base
                        .as_ref()
                        .err()
                        .map(String::as_str)
                        .unwrap_or(tr!(editing.map_read)),
                )
                .color(theme::MUTED),
            );
            return;
        }
        if self.tool.brush()
            && !(self.tool == Tool::Terrain
                && (self.terrain_mode == TerrainMode::Template
                    || self.terrain_mode.uses_fill_gesture()
                    || self.terrain_mode.planned()))
        {
            ui.add_space(4.);
            ui.label(
                RichText::new(tr!(editing.brush_size))
                    .color(theme::MUTED)
                    .size(11.),
            );
            let max_size = self.max_brush_size();
            ui.add(egui::Slider::new(self.brush_size_mut(), 1..=max_size).text(tr!(editing.cells)));
        }
        match self.tool {
            Tool::Terrain => {
                if self.terrain_mode == TerrainMode::IceFill {
                    if scene.palette.bundled_ice_sets.is_some() {
                        self.fill_controls(ui);
                        crate::ui_theme::check(
                            ui,
                            &mut self.ice_soften_shore,
                            tr!(editing.broken_ice_shores),
                        )
                        .on_hover_text(tr!(editing.leave_one_cell_broken_ice_water));
                        crate::ui_theme::check(
                            ui,
                            &mut self.ice_fill_growth,
                            tr!(editing.mark_painted_ice_regrowth),
                        );
                    }
                    return;
                }
                if self.terrain_mode == TerrainMode::Fill {
                    self.prepare_fill_material(scene);
                }
                if let Some(brush) = scene.brushes.get(self.brush)
                    && !self.terrain_mode.planned()
                {
                    ui.add(
                        egui::Label::new(
                            RichText::new(crate::labels::terrain_brush(&brush.label))
                                .size(11.)
                                .color(theme::MUTED),
                        )
                        .truncate(),
                    );
                }
                ui.add_space(6.);
                if !self.terrain_mode.planned() {
                    crate::ui_theme::check(
                        ui,
                        &mut self.auto_lat,
                        tr!(editing.automatic_terrain_transitions_lat),
                    );
                }
                if self.terrain_mode == TerrainMode::Bridge {
                    let mut configuration = self.terrain_configuration();
                    egui::ComboBox::from_id_salt("bridge-kind")
                        .selected_text(crate::i18n::text(self.bridge_kind.name()))
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            for kind in ra2_map_scene::bridge_tools::BridgeKind::ALL {
                                let identity = Self::bridge_kind_identity(kind);
                                ui.selectable_value(
                                    &mut configuration.bridge_kind,
                                    identity,
                                    crate::i18n::text(kind.name()),
                                );
                            }
                        });
                    crate::ui_theme::check(
                        ui,
                        &mut configuration.bridge_repair_huts,
                        tr!(editing.add_bridge_repair_huts),
                    )
                    .on_hover_text(tr!(editing.places_one_neutral_repair_hut_each));
                    self.publish_terrain_configuration(&configuration);
                    if self.bridge_kind.high() {
                        self.bridge_layer_options(ui, scene);
                        if self.bridge_layers {
                            ui.small(tr!(landscape.layer_help));
                            return;
                        }
                        ui.small(tr!(editing.drag_between_plateaus_cliffs_snap_their));
                    } else {
                        ui.small(tr!(editing.left_drag_between_banks_extend_bridge));
                    }
                    ui.small(tr!(editing.dragging_snaps_both_map_axes_leave));
                    ui.small(tr!(editing.places_deck_automatically_elevated_bridges));
                } else if self.terrain_mode.planned() {
                    self.plateau_options(ui, scene);
                } else if self.terrain_mode.edits_height() {
                    crate::ui_theme::check(
                        ui,
                        &mut self.smooth_heights,
                        tr!(editing.generate_continuous_slopes_automatically),
                    );
                    if self.smooth_heights {
                        crate::ui_theme::check(
                            ui,
                            &mut self.height_vertices,
                            tr!(editing.vertex_mode),
                        );
                        ui.small(tr!(editing.shift_steep_slopes_ctrl_shift_force));
                    }
                    if self.terrain_mode == TerrainMode::Flatten {
                        self.height_pick_options(ui);
                        ui.small(tr!(editing.use_up_down_cursor_raise_lower));
                        if !self.smooth_heights {
                            ui.small(tr!(editing.flattening_preserves_cliff_heights_use));
                        }
                    } else {
                        self.height_change_options(ui);
                        if !self.height_vertices || !self.smooth_heights {
                            ui.small(tr!(editing.click_cliff_raise_lower_whole_template));
                        }
                        if !self.smooth_heights {
                            ui.small(tr!(editing.raise_lower_each_complete_cliff_template));
                        }
                    }
                    ui.small(tr!(editing.drag_select_area_release_reshape_one));
                } else if self.terrain_mode == TerrainMode::Template {
                    self.terrain_template_options(ui, scene);
                } else if self.terrain_mode == TerrainMode::Fill {
                    ui.small(tr!(editing.preserves_cell_heights_green_shows_fill));
                    ui.small(tr!(editing.automatic_lat_repairs_edges_light_blue));
                } else {
                    if self.terrain_mode == TerrainMode::Subtile {
                        let mut fixed = self.template_level.is_some();
                        if crate::ui_theme::check(
                            ui,
                            &mut fixed,
                            tr!(common.set_template_base_height),
                        )
                        .changed()
                        {
                            self.template_level = fixed.then_some(0);
                        }
                        if let Some(level) = &mut self.template_level {
                            ui.add(egui::Slider::new(level, 0..=127).text(tr!(common.base_height)));
                        }
                        ui.small(tr!(editing.page_up_page_down_adjusts_placement));
                    }
                    ui.small(tr!(editing.drag_paint_cliff_subtiles_include_their));
                    ui.small(tr!(editing.ctrl_click_fills_connected_ground_alt));
                }
                if !self.terrain_mode.planned()
                    && self.terrain_mode != TerrainMode::Fill
                    && !(self.terrain_mode.edits_height() && self.smooth_heights)
                {
                    ui.small(tr!(editing.hold_shift_lock_map_axis_release));
                }
            }
            Tool::Ore | Tool::Gems => {
                ui.add_space(4.);
                ui.label(
                    RichText::new(tr!(editing.ore_amount_stage))
                        .color(theme::MUTED)
                        .size(11.),
                );
                let frame_max = self.tool_overlay_frame_max(scene, self.tool);
                ui.add(egui::Slider::new(&mut self.overlay_frame, 0..=frame_max));
            }
            Tool::Overlay => {
                let id = scene
                    .catalog
                    .overlays
                    .get(self.overlay_id as usize)
                    .map(String::as_str)
                    .unwrap_or(tr!(common.unknown));
                theme::field(ui, tr!(editing.overlay), scene.catalog.object_label(id));
                let frame_max = self.tool_overlay_frame_max(scene, self.tool);
                // Keep a long translated label from widening the sidebar and
                // pushing the restored catalog under the canvas.
                ui.label(tr!(editing.frame_connection_stage));
                ui.add(egui::Slider::new(&mut self.overlay_frame, 0..=frame_max))
                    .accessible_name(tr!(editing.frame_connection_stage));
                crate::ui_theme::check(
                    ui,
                    &mut self.auto_walls,
                    tr!(editing.automatically_connect_matching_walls),
                );
                ui.small(tr!(editing.drag_place_choose_bridge_connection_frames));
            }
            Tool::Region | Tool::Paste | Tool::RegionMove => {
                self.region_options(ui, scene);
            }
            Tool::Clone => {
                crate::ui_theme::check(
                    ui,
                    &mut self.allow_overlap,
                    tr!(editing.allow_overlapping_objects),
                );
                ui.small(tr!(editing.click_destination_clone_all_properties_esc));
            }
            Tool::Place => {
                let houses = self.houses(scene);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(tr!(common.house))
                            .size(11.)
                            .color(theme::MUTED),
                    );
                    ui.vertical(|ui| {
                        Self::house_picker(ui, "placement-owner", &mut self.owner, &houses);
                    });
                });
                if self.section == "Infantry" {
                    ui.horizontal(|ui| {
                        ui.label(tr!(editing.subcell));
                        ui.add(egui::DragValue::new(&mut self.infantry_subcell).range(0..=4))
                            .accessible_name(tr!(editing.infantry_subcell));
                    });
                }
                crate::ui_theme::check(
                    ui,
                    &mut self.allow_overlap,
                    tr!(editing.allow_overlapping_objects),
                );
            }
            Tool::Waypoint => {
                ui.add(
                    egui::DragValue::new(&mut self.waypoint)
                        .range(0..=MAX_WAYPOINT_INDEX)
                        .prefix(tr!(editing.waypoint_number_field)),
                );
                ui.small(tr!(editing.click_map_position_waypoint_0_7));
            }
            Tool::Tunnel => self.tunnel_options(ui, scene),
            Tool::Move => {
                crate::ui_theme::check(
                    ui,
                    &mut self.allow_overlap,
                    tr!(editing.allow_overlapping_objects),
                );
                ui.small(tr!(editing.select_object_click_destination_map));
            }
            Tool::Select => {
                ui.small(tr!(editing.click_cell_inspect_terrain_click_object));
            }
            Tool::Pick => {
                ui.small(tr!(editing.click_map_pick_terrain_switch_terrain));
            }
            Tool::Erase => {
                ui.add_enabled_ui(!self.gesture_active(), |ui| {
                    let layers = &mut self.erase_layers;
                    crate::ui_theme::check(ui, &mut layers.overlays, tr!(editing.erase_overlays))
                        .on_hover_text(tr!(editing.drag_erase_ore_overlays_high_bridgeheads));
                    crate::ui_theme::check(ui, &mut layers.terrain, tr!(editing.erase_terrain))
                        .on_hover_text(tr!(editing.restore_brushed_cells_theater_base));
                    crate::ui_theme::check(ui, &mut layers.height, tr!(editing.erase_height))
                        .on_hover_text(tr!(editing.set_elevation_brushed_cells_zero));
                    crate::ui_theme::check(ui, &mut layers.objects, tr!(editing.erase_objects))
                        .on_hover_text(tr!(editing.remove_buildings_units_trees_smudges_touched));
                });
                if self.erase_layers.overlays || self.erase_layers.objects {
                    crate::ui_theme::check(
                        ui,
                        &mut self.auto_walls,
                        tr!(editing.reconnect_remaining_walls_automatically),
                    );
                }
            }
        }
    }
}
pub(super) fn category(section: Option<&str>) -> &str {
    match section {
        None => tr!(common.all),
        Some("Structures") => tr!(common.buildings),
        Some("Units") => tr!(editing.vehicles),
        Some("Infantry") => tr!(editing.infantry),
        Some("Aircraft") => tr!(editing.aircraft),
        Some("Terrain") => tr!(editing.trees_terrain_objects),
        Some("Smudge") => tr!(editing.craters_smudges),
        Some(section) => section,
    }
}

fn fit_size(size: egui::Vec2, bound: egui::Vec2) -> egui::Vec2 {
    size * (bound.x / size.x.max(1.))
        .min(bound.y / size.y.max(1.))
        .min(1.)
}
pub fn sprite_texture(
    cache: &mut HashMap<(String, String), TextureHandle>,
    ctx: &egui::Context,
    scene: &MapScene,
    section: &str,
    id: &str,
) -> Option<TextureHandle> {
    sprite_texture_frame(cache, ctx, scene, section, id, None)
}
pub(super) fn sprite_texture_frame(
    cache: &mut HashMap<(String, String), TextureHandle>,
    ctx: &egui::Context,
    scene: &MapScene,
    section: &str,
    id: &str,
    frame: Option<u8>,
) -> Option<TextureHandle> {
    let key = (format!("{section}:{frame:?}"), id.to_owned());
    if let Some(texture) = cache.get(&key) {
        return Some(texture.clone());
    }
    let image = if let Some(frame) = frame {
        scene.sprites.overlay_frames.get(&(id.to_owned(), frame))?
    } else {
        // Map appearances include building bib/attached art and voxel gun parts.
        // Keep raw previews as a fallback for animations and other standalone art.
        scene
            .sprites
            .objects
            .get(&(section.to_owned(), id.to_owned()))
            .map(|object| object.image(0))
            .or_else(|| scene.sprites.get(section, id)?.image.as_ref())?
    };
    if cache.len() >= 192 {
        cache.clear();
    }
    let texture = ctx.load_texture(
        format!("sprite-{section}-{id}"),
        egui::ColorImage::from_rgba_unmultiplied(
            [image.info.width as usize, image.info.height as usize],
            &image.rgba,
        ),
        egui::TextureOptions::NEAREST,
    );
    cache.insert(key, texture.clone());
    Some(texture)
}
