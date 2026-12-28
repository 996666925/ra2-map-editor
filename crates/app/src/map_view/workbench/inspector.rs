//! The navigator and tab strip stay reachable while the active page scrolls.
use super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Page {
    Selection,
    #[default]
    Layers,
    Map,
}

#[derive(Default)]
pub(super) struct Inspector {
    page: Page,
    object: Option<u64>,
    cell: Option<usize>,
}

impl Inspector {
    pub(super) fn show_selection(&mut self) {
        self.page = Page::Selection;
    }
}

impl MapView {
    pub fn inspector(&mut self, ui: &mut egui::Ui) {
        if self.workbench.management.open {
            theme::section(ui, tr!(common.multiple_maps), "");
            ui.label(tr!(map.select_map_left_drag_whole_main));
            return;
        }
        if self.workbench.map_settings.open || self.editor.structural_refresh_pending() {
            ui.disable();
        }
        if self.scene.is_none() {
            self.workbench.inspector = Inspector::default();
            ui.strong(tr!(map.nothing_selected));
            ui.weak(tr!(map.open_map_navigate_inspect_cells_edit));
            return;
        }

        if self.editor.sketch.active {
            if ui.available_height() > 380. {
                self.navigator_section(ui);
            }
            egui::ScrollArea::vertical()
                .id_salt("sketch-inspector")
                .show(ui, |ui| {
                    self.editor.sketch.inspector(ui);
                    if let Some(scene) = &self.scene {
                        self.editor.sketch_slope_preview(ui, scene);
                    }
                });
            return;
        }
        // Painting updates the last cell too. Leave the user's layer controls in
        // place unless they actually select a cell or a different object.
        let state = &mut self.workbench.inspector;
        let changed = (self.editor.selected.is_some() && self.editor.selected != state.object)
            || (self.editor.selected.is_none()
                && self.selected.is_some()
                && self.editor.tool == Tool::Select
                && (self.selected != state.cell || state.object.is_some()));
        state.object = self.editor.selected;
        state.cell = self.selected;
        if changed {
            state.page = Page::Selection;
        }

        let compact = ui.available_height() < 300.;
        if !compact {
            self.navigator_section(ui);
        }
        let page = &mut self.workbench.inspector.page;
        let pending = self.editor.object_properties_dirty();
        egui::Frame::new()
            .fill(theme::TAB_BAR)
            .corner_radius(0)
            .inner_margin(1)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.;
                    let tabs = [
                        (Page::Selection, tr!(map.selection)),
                        (Page::Layers, tr!(layout.layers)),
                        (Page::Map, tr!(common.map)),
                    ];
                    let font = egui::TextStyle::Button.resolve(ui.style());
                    let text_width: f32 = tabs
                        .iter()
                        .map(|(_, label)| {
                            ui.painter()
                                .layout_no_wrap((*label).to_owned(), font.clone(), theme::TEXT)
                                .size()
                                .x
                        })
                        .sum();
                    ui.spacing_mut().button_padding.x =
                        ((ui.available_width() - text_width - 5.) / 6.).max(2.);
                    for (target, label) in tabs {
                        if ui
                            .add_enabled(
                                !pending || target == Page::Selection,
                                theme::workspace_tab(label, *page == target),
                            )
                            .on_disabled_hover_text(tr!(editing.finish_cancel_property_input_first))
                            .clicked()
                        {
                            *page = target;
                        }
                    }
                });
            });
        let page = *page;
        ui.add_space(4.);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt(("inspector-scroll", page))
            .auto_shrink([false, false])
            .min_scrolled_height(20.);
        if changed && page == Page::Selection {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            if compact {
                self.navigator_section(ui);
            }
            match page {
                Page::Selection => self.selection_inspector(ui),
                Page::Layers => self.layer_inspector(ui),
                Page::Map => self.map_inspector(ui),
            }
        });
    }

    fn selection_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &self.scene else { return };
        if self.editor.selected.is_some() {
            self.editor.selection_properties(ui, scene);
        } else if let Some(cell) = self.selected.and_then(|i| scene.cells.get(i)) {
            let value = self
                .editor
                .document()
                .map(|doc| ra2_map_scene::terrain_tools::value(doc, scene, [cell.rx, cell.ry]));
            theme::field(
                ui,
                tr!(map.cell_coordinates),
                format!("{}, {}", cell.rx, cell.ry),
            );
            theme::field(
                ui,
                tr!(map.terrain_subtile),
                value.map_or_else(
                    || format!("{} : {}", cell.tile_id, cell.sub_tile),
                    |v| {
                        format!(
                            "{} : {}",
                            scene
                                .palette
                                .raw_ids
                                .get(&v.tile)
                                .copied()
                                .map_or(v.tile, i32::from),
                            v.sub
                        )
                    },
                ),
            );
            theme::field(
                ui,
                tr!(common.height),
                value.map_or(cell.z, |v| v.level) as i8,
            );
            theme::badge(
                ui,
                if scene.is_playable(cell) {
                    tr!(map.inside_playable_area)
                } else {
                    tr!(map.border_fill_area)
                },
                theme::BLUE,
            );
        } else {
            ui.label(
                RichText::new(tr!(map.select_cell_object_canvas))
                    .color(theme::MUTED)
                    .size(12.),
            );
        }
    }

    fn layer_inspector(&mut self, ui: &mut egui::Ui) {
        theme::section(ui, tr!(map.visible_layers), "");
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            ui.spacing_mut().interact_size.y = 21.;
            theme::layer_visibility(ui, &mut self.editor.map_boundaries, tr!(map.map_boundaries))
                .on_hover_text(tr!(map.red_full_map_bounds_size_blue));
            if self.editor.framework {
                ui.small(tr!(map.framework_2d_terrain_views_mutually));
            }
            if self.editor.flat_view {
                theme::layer_visibility(
                    ui,
                    &mut self.workbench.flat_view.heights,
                    tr!(map.value_2d_height_numbers),
                );
                theme::layer_visibility(
                    ui,
                    &mut self.workbench.flat_view.templates,
                    tr!(map.value_2d_template_boundaries_ids),
                );
                ui.small(tr!(map.gold_lines_height_changes_blue_lines));
            } else {
                for (index, label) in [
                    (0, tr!(map.ore_overlays)),
                    (1, tr!(map.object_previews_markers)),
                    (2, tr!(map.waypoints_player_starts)),
                ] {
                    theme::layer_visibility(ui, &mut self.editor.layers[index], label);
                }
                theme::layer_visibility(
                    ui,
                    &mut self.editor.task_labels,
                    tr!(map.mission_tags_cell_triggers),
                );
                theme::layer_visibility(
                    ui,
                    &mut self.editor.base_nodes_visible,
                    tr!(map.base_nodes_build_order),
                );
            }
            theme::layer_visibility(ui, &mut self.editor.tunnels_visible, tr!(map.tunnel_paths));
            if !self.editor.flat_view {
                theme::section(ui, tr!(preview.display_settings), "");
                theme::check(ui, &mut self.editor.remap, tr!(map.house_colors));
                theme::check(ui, &mut self.editor.lighting, tr!(map.base_map_lighting));
            }
        });
    }

    fn map_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &self.scene else { return };
        egui::CollapsingHeader::new(tr!(common.map_information))
            .id_salt("workbench-map-information")
            .default_open(true)
            .show_unindented(ui, |ui| {
                let header = &scene.source.header;
                ui.add(
                    egui::Label::new(RichText::new(&scene.source.title).color(theme::BLUE))
                        .truncate(),
                );
                theme::field(ui, tr!(common.theater), theater_label(&header.theater));
                theme::field(
                    ui,
                    tr!(map.map_size),
                    format!("{} × {}", header.width, header.height),
                );
                theme::field(
                    ui,
                    tr!(map.playable_size),
                    format!("{} × {}", header.local_width, header.local_height),
                );
                theme::field(ui, tr!(map.terrain_cells), scene.cells.len());
            });
        ui.separator();
        let issues: Vec<_> = scene
            .diagnostics
            .iter()
            .filter(|d| d.code != "EDITOR_PREVIEW")
            .collect();
        egui::CollapsingHeader::new(tr!(map.map_diagnostics, arg0 = issues.len()))
            .id_salt("workbench-map-diagnostics")
            .default_open(!issues.is_empty())
            .show_unindented(ui, |ui| {
                if issues.is_empty() {
                    ui.label(
                        RichText::new(tr!(map.no_asset_map_format_errors_found))
                            .size(11.)
                            .color(theme::GREEN),
                    );
                }
                for diagnostic in issues {
                    if ui
                        .small_button(format!(
                            "{}{}",
                            diagnostic.code,
                            diagnostic
                                .cell
                                .map(|c| format!("  {}, {}", c[0], c[1]))
                                .unwrap_or_default()
                        ))
                        .clicked()
                        && let Some(at) = diagnostic.cell
                        && let Some((index, c)) = scene
                            .cells
                            .iter()
                            .enumerate()
                            .find(|(_, c)| [c.rx, c.ry] == at)
                    {
                        self.selected = Some(index);
                        // Keep the list open while stepping through diagnostics.
                        self.workbench.inspector.cell = self.selected;
                        self.center = egui::pos2(c.screen_x + 30., c.screen_y + 15.);
                        self.zoom = 1. / ui.ctx().pixels_per_point();
                        self.fit = false;
                    }
                    ui.label(&diagnostic.message);
                    ui.add_space(4.);
                }
                ui.add_space(6.);
                ui.weak(tr!(map.static_scenes_use_shared_pixel_depth));
            });
    }

    fn navigator_section(&mut self, ui: &mut egui::Ui) {
        egui::CollapsingHeader::new(tr!(common.navigator))
            .id_salt("inspector-navigator")
            .default_open(true)
            .show_unindented(ui, |ui| self.overview(ui));
    }

    fn overview(&mut self, ui: &mut egui::Ui) {
        let Some(scene) = &self.scene else { return };
        if let Err(error) = self
            .workbench
            .update_overview(ui.ctx(), scene, &self.editor)
        {
            ui.small(error.to_string());
            return;
        }
        let bounds = self.workbench.overview_bounds.unwrap_or(scene.bounds);
        let width = ui.available_width();
        let (frame, _) = ui.allocate_exact_size(
            egui::vec2(
                width,
                (width * 112. / 192.).min(if ui.ctx().content_rect().height() < 700. {
                    105.
                } else {
                    130.
                }),
            ),
            egui::Sense::hover(),
        );
        // Letterbox rectangular maps instead of stretching their geography.
        let scale = (frame.width() / bounds.width()).min(frame.height() / bounds.height());
        let rect = egui::Rect::from_center_size(frame.center(), bounds.size() * scale);
        self.workbench.overview_rect = Some(rect);
        let response = ui.interact(
            rect,
            ui.scope_id().with("map-navigator"),
            egui::Sense::click_and_drag(),
        );
        ui.painter().rect_filled(frame, 4, theme::CHROME);
        if (response.clicked() || response.dragged())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let position = navigator_point(bounds, rect, pointer);
            self.center = if self.editor.flat_view {
                position
            } else {
                ra2_map_scene::radar::canvas_position(scene, self.editor.document(), position)
            };
            self.fit = false;
        }
        let p = ui.painter().with_clip_rect(rect);
        p.image(
            self.workbench.overview.as_ref().unwrap().id(),
            rect,
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
            egui::Color32::WHITE,
        );
        if self.editor.sketch.active {
            self.editor.sketch.draw_navigator(&p, rect, bounds);
        }
        let project = |pos: egui::Pos2| {
            rect.min
                + egui::vec2(
                    (pos.x - bounds.left()) / bounds.width() * rect.width(),
                    (pos.y - bounds.top()) / bounds.height() * rect.height(),
                )
        };
        let screen = ui.ctx().content_rect();
        // The precise canvas extent is retained from its last layout pass.
        let extent = self.workbench.canvas_extent.unwrap_or(screen.size());
        let radar_center = if self.editor.flat_view {
            self.center
        } else {
            ra2_map_scene::radar::radar_position(scene, self.center)
        };
        let world = egui::Rect::from_center_size(radar_center, extent / self.zoom);
        let visible = egui::Rect::from_min_max(project(world.min), project(world.max))
            .intersect(rect.shrink(1.));
        if visible.is_positive() {
            p.rect_filled(visible, 0, theme::ACCENT.gamma_multiply(0.10));
            p.rect_stroke(
                visible,
                0,
                egui::Stroke::new(1., theme::ACCENT),
                egui::StrokeKind::Inside,
            );
        }
        response.on_hover_text(tr!(map.click_drag_navigate_map));
    }
}
