//! Shared tool commands, cancellation and guidance for buttons and shortcuts.
use super::*;

pub const TOOL_KEYS: [(egui::Key, Tool, &str); 10] = [
    (egui::Key::V, Tool::Select, "V"),
    (egui::Key::R, Tool::Region, "R"),
    (egui::Key::B, Tool::Terrain, "B"),
    (egui::Key::I, Tool::Pick, "I"),
    (egui::Key::M, Tool::Move, "M"),
    (egui::Key::P, Tool::Place, "P"),
    (egui::Key::W, Tool::Waypoint, "W"),
    (egui::Key::T, Tool::Tunnel, "T"),
    (egui::Key::E, Tool::Erase, "E"),
    (egui::Key::O, Tool::Ore, "O"),
];

pub const TERRAIN_KEYS: [(egui::Key, TerrainMode, &str); 5] = [
    (egui::Key::F6, TerrainMode::Lower, "F6"),
    (egui::Key::F7, TerrainMode::Flatten, "F7"),
    (egui::Key::G, TerrainMode::Fill, "G"),
    (egui::Key::C, TerrainMode::CliffOutline, "C"),
    (egui::Key::H, TerrainMode::Plateau, "H"),
];

impl Tool {
    pub fn available_in_flat(self) -> bool {
        matches!(
            self,
            Self::Select | Self::Terrain | Self::Pick | Self::Tunnel
        )
    }

    pub fn agent_id(self) -> ra2_map_mcp::contracts::EditorTool {
        use ra2_map_mcp::contracts::EditorTool as Id;
        match self {
            Self::Select => Id::Select,
            Self::Region => Id::Region,
            Self::Paste => Id::Paste,
            Self::RegionMove => Id::RegionMove,
            Self::Clone => Id::Clone,
            Self::Terrain => Id::Terrain,
            Self::Ore => Id::Ore,
            Self::Gems => Id::Gems,
            Self::Overlay => Id::Overlay,
            Self::Erase => Id::Erase,
            Self::Place => Id::Place,
            Self::Move => Id::Move,
            Self::Waypoint => Id::Waypoint,
            Self::Pick => Id::Pick,
            Self::Tunnel => Id::Tunnel,
        }
    }

    pub fn from_agent(id: ra2_map_mcp::contracts::EditorTool) -> Self {
        use ra2_map_mcp::contracts::EditorTool as Id;
        match id {
            Id::Select => Self::Select,
            Id::Region => Self::Region,
            Id::Paste => Self::Paste,
            Id::RegionMove => Self::RegionMove,
            Id::Clone => Self::Clone,
            Id::Terrain => Self::Terrain,
            Id::Ore => Self::Ore,
            Id::Gems => Self::Gems,
            Id::Overlay => Self::Overlay,
            Id::Erase => Self::Erase,
            Id::Place => Self::Place,
            Id::Move => Self::Move,
            Id::Waypoint => Self::Waypoint,
            Id::Pick => Self::Pick,
            Id::Tunnel => Self::Tunnel,
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            Self::Select => tr!(editing.click_object_waypoint_drag_click_destination),
            Self::Region => tr!(editing.drag_select_shift_adds_alt_subtracts),
            Self::Paste => tr!(editing.click_paste_repeatedly_esc_right_click),
            Self::RegionMove => tr!(editing.click_destination_move_region_esc_right),
            Self::Clone => tr!(editing.click_clone_whole_object_repeatedly_esc),
            Self::Move => tr!(editing.drag_release_click_destination_place),
            Self::Place => {
                tr!(editing.click_drag_place_shift_locks_map)
            }
            Self::Pick => tr!(editing.click_pick_terrain_return_terrain_brush),
            Self::Waypoint => tr!(editing.click_set_waypoint_existing_number_moves),
            Self::Tunnel => tr!(editing.click_drag_draw_tunnel_route_save),
            Self::Erase => {
                tr!(editing.check_what_erase_drag_hold_shift)
            }
            Self::Terrain => {
                tr!(editing.choose_terrain_mode_shift_constrains)
            }
            Self::Ore | Self::Gems | Self::Overlay => {
                tr!(editing.drag_paint_shift_locks_map_axis)
            }
        }
    }
    pub fn shortcut(self) -> &'static str {
        TOOL_KEYS
            .iter()
            .find(|(_, tool, _)| *tool == self)
            .map_or("", |(_, _, key)| *key)
    }
}

impl Editor {
    pub fn tunnel_draft(&self) -> TunnelEdit {
        self.gesture.tunnel_edit.clone()
    }
    pub fn publish_tunnel_draft(&mut self, draft: TunnelEdit) {
        self.gesture.tunnel_edit = draft;
    }
    /// Complete one exact explicit handoff without cancelling any other GUI interaction.
    pub(crate) fn complete_tunnel_draft(
        &mut self,
        completion: &super::tunnel_edit::TunnelDraftCompletion,
    ) -> serde_json::Value {
        completion.complete(
            self.session.document.as_ref().unwrap(),
            &mut self.gesture.tunnel_edit,
        )
    }
    /// Validate against planned selection so GUI and atomic Agent batches share prerequisites.
    pub fn validate_tool_activation(
        &self,
        tool: Tool,
        selected: Option<u64>,
        region_empty: bool,
    ) -> Result<()> {
        self.validate_planned_tool_activation(
            tool,
            selected,
            region_empty,
            self.gesture.region.clipboard().is_some(),
        )
    }
    pub fn validate_planned_tool_activation(
        &self,
        tool: Tool,
        selected: Option<u64>,
        region_empty: bool,
        clipboard_present: bool,
    ) -> Result<()> {
        ensure!(
            !self.gesture_active(),
            tr!(editing.finish_current_operation_first)
        );
        ensure!(
            !matches!(tool, Tool::Move | Tool::Clone) || selected.is_some(),
            tr!(editing.click_select_object_waypoint_first)
        );
        if tool == Tool::Clone
            && selected
                .and_then(|id| self.records.get(&id))
                .is_some_and(|r| r.section == "Waypoints")
        {
            anyhow::bail!(tr!(editing.create_waypoints_waypoint_tool_copy_them));
        }
        if tool == Tool::Paste && !clipboard_present {
            anyhow::bail!(tr!(editing.select_region_press_ctrl_c_copy));
        }
        if tool == Tool::RegionMove && region_empty {
            anyhow::bail!(tr!(editing.select_region_move_first));
        }
        if matches!(tool, Tool::Move | Tool::Clone | Tool::Place) && self.object_properties_dirty()
        {
            anyhow::bail!(tr!(editing.finish_cancel_current_object_property_input));
        }
        Ok(())
    }

    pub fn activate_tool(&mut self, tool: Tool) {
        if let Err(error) =
            self.validate_tool_activation(tool, self.selected, self.gesture.region.cells.is_empty())
        {
            self.status = error.to_string();
            return;
        }
        self.tool = tool;
        self.gesture.pending_symmetry = None;
        self.gesture.move_pickup = None;
        if tool == Tool::Tunnel && !self.gesture.tunnel_edit.has_draft() {
            self.gesture.tunnel_edit.begin_new();
        }
        self.gesture.feedback.clear();
        self.status = tool.hint().into();
        self.ui_state.tab = match tool {
            Tool::Terrain | Tool::Pick => 0,
            Tool::Place => 1,
            Tool::Waypoint | Tool::Tunnel => 2,
            Tool::Ore | Tool::Gems | Tool::Overlay | Tool::Erase => 3,
            _ => return,
        };
    }

    /// Cancel just the in-progress transaction; never pop committed history.
    pub fn cancel_active(&mut self, scene: &MapScene) -> bool {
        if self.sketch.drawing() {
            return self.sketch.cancel();
        }
        if self.gesture_active() {
            self.gesture.cancel();
            if let Some(doc) = &mut self.session.document {
                doc.cancel();
            }
            self.cache(scene);
            self.status = tr!(editing.operation_canceled_completed_changes_kept).into();
            return true;
        }
        if self.tool == Tool::Move {
            self.gesture.cancel();
            self.tool = Tool::Select;
            self.status = tr!(editing.operation_canceled_completed_changes_kept).into();
            return true;
        }
        false
    }

    pub fn cancel_operation(&mut self, scene: &MapScene) {
        if self.sketch.active {
            self.sketch.cancel();
            return;
        }
        if self.cancel_active(scene) {
            return;
        }
        self.gesture.cancel();
        self.tool = Tool::Select;
        self.status = tr!(editing.returned_selection_tool).into();
    }

    pub(crate) fn tool_shortcuts(&mut self, ctx: &egui::Context) {
        if self.gesture_active() {
            return;
        }
        if self.tool == Tool::Terrain
            && self.terrain_mode.edits_height()
            && self.smooth_heights
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::A))
        {
            self.height_vertices = !self.height_vertices;
        }
        let tool = ctx.input_mut(|i| {
            if i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt || i.modifiers.shift {
                return None;
            }
            TOOL_KEYS.iter().find_map(|&(key, tool, _)| {
                i.consume_key(egui::Modifiers::NONE, key).then_some(tool)
            })
        });
        if let Some(tool) = tool {
            if tool == Tool::Terrain {
                self.activate_terrain_mode(TerrainMode::Subtile);
            } else {
                self.activate_tool(tool);
            }
        }
        let mode = ctx.input_mut(|i| {
            if i.modifiers.command || i.modifiers.ctrl || i.modifiers.alt || i.modifiers.shift {
                return None;
            }
            if self.tool == Tool::Terrain && i.consume_key(egui::Modifiers::NONE, egui::Key::F5) {
                return Some(TerrainMode::Raise);
            }
            TERRAIN_KEYS.iter().find_map(|&(key, mode, _)| {
                i.consume_key(egui::Modifiers::NONE, key).then_some(mode)
            })
        });
        if let Some(mode) = mode {
            self.activate_terrain_mode(mode);
        }
        if matches!(
            self.tool,
            Tool::Ore | Tool::Gems | Tool::Overlay | Tool::Erase
        ) || self.tool == Tool::Terrain
            && (self.terrain_mode == ra2_map_scene::terrain_tools::TerrainMode::Subtile
                || self.terrain_mode.edits_height())
        {
            let max_size = self.max_brush_size();
            let size = self.brush_size_mut();
            ctx.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, egui::Key::OpenBracket) {
                    *size = size.saturating_sub(1).max(1);
                }
                if i.consume_key(egui::Modifiers::NONE, egui::Key::CloseBracket) {
                    *size = (*size + 1).min(max_size);
                }
            });
        }
    }

    pub fn context_actions(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        if ui.button(tr!(editing.selection_tool_v)).clicked() {
            self.activate_tool(Tool::Select);
            ui.close();
        }
        for (tool, label) in [
            (Tool::Move, tr!(editing.move_selected_object_m)),
            (Tool::Clone, tr!(editing.clone_selected_object_ctrl_d)),
        ] {
            let available = self
                .selected
                .and_then(|id| self.records.get(&id))
                .is_some_and(|r| tool != Tool::Clone || r.section != "Waypoints");
            if ui
                .add_enabled(available, egui::Button::new(label))
                .clicked()
            {
                self.activate_tool(tool);
                ui.close();
            }
        }
        if ui
            .add_enabled(
                self.selected.is_some(),
                egui::Button::new(tr!(editing.delete_selected_object_waypoint)),
            )
            .clicked()
        {
            self.delete(scene);
            ui.close();
        }
        ui.separator();
        for (action, label, available) in [
            (
                super::region_edit::Action::Copy,
                tr!(editing.copy_selected_region_ctrl_c),
                !self.gesture.region.cells.is_empty(),
            ),
            (
                super::region_edit::Action::Cut,
                tr!(editing.cut_selected_region_ctrl_x),
                !self.gesture.region.cells.is_empty(),
            ),
            (
                super::region_edit::Action::Move,
                tr!(editing.move_selected_region),
                !self.gesture.region.cells.is_empty(),
            ),
            (
                super::region_edit::Action::Paste,
                tr!(editing.paste_copied_region_ctrl_v),
                self.gesture.region.clipboard().is_some(),
            ),
        ] {
            if ui
                .add_enabled(available, egui::Button::new(label))
                .clicked()
            {
                self.region_action(scene, action);
                if matches!(
                    action,
                    super::region_edit::Action::Copy | super::region_edit::Action::Cut
                ) {
                    self.export_region_clipboard(ui.ctx());
                }
                ui.close();
            }
        }
    }
}

#[cfg(test)]
mod tests;
