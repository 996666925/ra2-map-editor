//! Captions for the tool under the pointer and for the frozen gesture.
use super::*;

impl View<'_> {
    pub(super) fn idle(&self, editor: &Editor, labels: &mut MarkerLabels, at: Cell) {
        let width = match editor.terrain_mode {
            TerrainMode::CliffRepair => Some(editor.cliff_brush_width),
            TerrainMode::ShoreRepair => Some(editor.shore_brush_width),
            _ => None,
        };
        if let Some(width) = width {
            for cell in RepairBrush::footprint(self.doc, at, width) {
                self.brush_guide(cell, VALID);
            }
        }
        let hint = if editor.gesture.picking_height {
            tr!(terrain.click_cliff_ground_cell_pick_height)
        } else if editor.two_point_ramp_selected() {
            tr!(terrain.ramp_drag_hint)
        } else if editor.two_point_cut_selected() {
            tr!(terrain.start_low_ground_below_cliff)
        } else {
            match editor.terrain_mode {
                TerrainMode::CliffPolyline => tr!(terrain.click_inside_outside_map_add_vertices),
                TerrainMode::WaterPolyline => tr!(terrain.click_add_vertices_click_start_press),
                TerrainMode::RoadPolyline => tr!(terrain.click_drag_add_road_segments_enter),
                mode => crate::i18n::text(mode.name()),
            }
        };
        labels.terrain_hint(self.painter, hint, Color32::LIGHT_GREEN);
    }

    pub(super) fn waiting_for_endpoint(
        &self,
        gesture: &Gesture,
        labels: &mut MarkerLabels,
        at: Cell,
    ) -> bool {
        if at != gesture.start {
            return false;
        }
        if gesture.ramp.is_some() {
            self.brush_guide(at, VALID);
            labels.terrain_hint(self.painter, tr!(terrain.ramp_drag_hint), VALID);
            return true;
        }
        if gesture
            .cut
            .as_ref()
            .is_some_and(|cut| cut.is_current(self.doc, self.scene))
        {
            self.painter.circle_filled(self.surface(at), 3., VALID);
            labels.terrain_hint(
                self.painter,
                tr!(terrain.move_pointer_so_line_crosses_cliff),
                Color32::LIGHT_GREEN,
            );
            return true;
        }
        false
    }

    pub(super) fn plan_hint(
        &self,
        draft: &Draft<'_>,
        plan: &PlateauPlan,
        labels: &mut MarkerLabels,
    ) {
        if let Some(error) = draft.error {
            if draft.gesture.mode == TerrainMode::RoadPolyline {
                labels.terrain_hint(self.painter, error, Color32::LIGHT_RED);
            } else {
                let hint = tr!(
                    terrain.preview_deck_rows_e_red_blocks,
                    arg0 = plan.overlays.len() / 3,
                    e = error
                );
                labels.terrain_hint(self.painter, &hint, Color32::LIGHT_RED);
            }
            return;
        }
        let gesture = draft.gesture;
        let hint = match gesture.mode {
            _ if gesture.ramp.is_some() => tr!(
                terrain.ramp_preview,
                profile = self.height_hint(draft, plan),
                count = plan.edits.len()
            ),
            _ if gesture.cut.is_some() => tr!(
                terrain.cut_level_cells_changed_click_second,
                arg0 = draft.cut.height(plan.base),
                arg1 = plan.edits.len()
            ),
            TerrainMode::CliffPolyline => format!(
                "{} · {}",
                self.height_hint(draft, plan),
                tr!(terrain.click_inside_outside_map_add_vertices)
            ),
            TerrainMode::WaterPolyline => tr!(terrain.click_add_vertices_click_start_press).into(),
            TerrainMode::RoadPolyline => tr!(terrain.click_drag_add_road_segments_enter).into(),
            _ => tr!(
                terrain.cells_changed_terrain_templates_release,
                arg0 = plan.edits.len() + plan.overlays.len(),
                arg1 = plan.cliffs.len(),
                arg2 = self.height_hint(draft, plan)
            ),
        };
        labels.terrain_hint(self.painter, &hint, Color32::LIGHT_GREEN);
    }

    fn height_hint(&self, draft: &Draft<'_>, plan: &PlateauPlan) -> String {
        let g = draft.gesture;
        if let Some(options) = g.ramp_options() {
            let end = options.end_level.unwrap_or_else(|| self.level(draft.at));
            let info = tr!(
                terrain.ramp_profile,
                start = g.base,
                end = end,
                width = options.width
            );
            return if options.steep {
                format!("{info} · {}", tr!(terrain.ramp_steep_active))
            } else {
                info
            };
        }
        match g.mode {
            TerrainMode::CliffHeightRepair => tr!(
                terrain.low_ground_level_preserve_existing_cliff,
                arg0 = plan.base
            ),
            TerrainMode::HeightFill => tr!(
                terrain.target_level_preserve_existing_cliffs,
                arg0 = plan.base
            ),
            TerrainMode::CliffPolyline if plan.base < g.base => {
                tr!(terrain.pit_exterior_floor, arg0 = g.base, arg1 = plan.base)
            }
            TerrainMode::CliffPolyline if !plan.interior.is_empty() => tr!(
                terrain.plateau_exterior_interior,
                arg0 = g.base,
                arg1 = plan.base + 4
            ),
            TerrainMode::CliffRepair => {
                tr!(terrain.connect_gap_using_direction_height_adjacent).into()
            }
            TerrainMode::ShoreRepair => {
                let adjusted = plan
                    .edits
                    .iter()
                    .filter(|(at, new)| {
                        use ra2_map_scene::shore_tools::wet;
                        wet(self.scene, **new)
                            != wet(self.scene, terrain_tools::value(self.doc, self.scene, **at))
                    })
                    .count();
                if adjusted == 0 {
                    tr!(terrain.preserves_shoreline).into()
                } else {
                    tr!(terrain.adjusts_shoreline_cells, arg0 = adjusted)
                }
            }
            mode if mode.joining() => tr!(terrain.connect_terrain_original_height).into(),
            TerrainMode::Bridge if !g.bridge.high() => {
                tr!(terrain.deck_ground_level, arg0 = plan.base)
            }
            _ => tr!(
                terrain.low_ground_high_ground_levels,
                arg0 = plan.base,
                arg1 = plan.base + 4
            ),
        }
    }
}
