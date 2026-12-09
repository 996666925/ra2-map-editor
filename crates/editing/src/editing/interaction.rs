//! Shared tool commands, cancellation and guidance for buttons and shortcuts.
use crate::editing::{Editor, Tool};
use crate::i18n::tr;
use crate::map::MapScene;
use eframe::egui;
use ra2_map_scene::terrain_tools::TerrainMode;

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
    pub fn hint(self) -> &'static str {
        match self {
            Self::Select => tr!(
                "点击对象或航点后拖动或再点击目标格移动；Esc / 右键取消，Ctrl+D 克隆，Delete 删除"
            ),
            Self::Region => tr!("拖动框选；Shift 添加，Alt 减选；Ctrl+C/X/V 复制、剪切、粘贴"),
            Self::Paste => tr!("单击放置区域，可连续粘贴；Esc 或右键退出"),
            Self::RegionMove => tr!("单击目标位置移动整个区域；Esc 或右键取消"),
            Self::Clone => tr!("单击克隆完整对象，可连续放置；Esc 或右键退出"),
            Self::Move => tr!("拖到目标格松手，或单击目标格放下所选对象 / 航点；Esc 或右键取消"),
            Self::Place => {
                tr!("单击放置，拖动连刷；按住 Shift 锁定地图轴向，松手提交，Esc 或右键取消")
            }
            Self::Pick => tr!("单击吸取地形，随后回到地形画笔"),
            Self::Waypoint => tr!("单击设置当前航点；编号已存在时会移动该航点"),
            Self::Tunnel => tr!("点击或拖动依次绘制隧道路径；完成后在左侧保存"),
            Self::Erase => {
                tr!("勾选要擦除的内容后拖动；按住 Shift 锁定地图轴向，Ctrl+Z 撤销整笔")
            }
            Self::Terrain => {
                tr!(
                    "选择地形模式后绘制；放置画笔 Shift 锁轴，连续坡面 Shift 陡坡；松开提交，Esc 取消"
                )
            }
            Self::Ore | Self::Gems | Self::Overlay => {
                tr!("拖动绘制；按住 Shift 锁定地图轴向，[ / ] 调整笔刷，松开提交，Esc 取消")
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
    pub fn activate_tool(&mut self, tool: Tool) {
        if self.stroking {
            return;
        }
        if matches!(tool, Tool::Move | Tool::Clone) && self.selected.is_none() {
            self.status = tr!("请先单击选择对象或航点。").into();
            return;
        }
        if tool == Tool::Clone
            && self
                .selected
                .and_then(|id| self.records.get(&id))
                .is_some_and(|r| r.section == "Waypoints")
        {
            self.status = tr!("航点请使用航点工具新建，或随区域复制。").into();
            return;
        }
        if tool == Tool::Paste && self.region.clipboard.is_none() {
            self.status = tr!("请先框选区域，再按 Ctrl+C 复制。").into();
            return;
        }
        if tool == Tool::RegionMove && self.region.cells.is_empty() {
            self.status = tr!("请先框选需要移动的区域。").into();
            return;
        }
        if matches!(tool, Tool::Move | Tool::Clone | Tool::Place) && self.object_properties_dirty()
        {
            self.status = tr!("请先完成或取消当前对象的属性输入。").into();
            return;
        }
        self.tool = tool;
        self.pending_symmetry = None;
        self.move_press = None;
        if tool == Tool::Tunnel && !self.tunnel_edit.has_draft() {
            self.tunnel_edit.begin_new();
        }
        self.feedback.clear();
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
        if self.tool == Tool::Move {
            self.pending_symmetry = None;
            self.move_press = None;
            self.region.cancel();
            self.feedback.clear();
            self.tool = Tool::Select;
            self.status = tr!("已取消当前操作；之前完成的修改已保留。").into();
            return true;
        }
        if !self.stroking {
            return false;
        }
        self.plateau.cancel();
        self.flatten.cancel();
        self.height_edit.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        self.region.cancel();
        self.tunnel_edit.cancel_draft();
        if let Some(doc) = &mut self.doc {
            doc.cancel();
        }
        self.pending_symmetry = None;
        self.stroking = false;
        self.last = None;
        self.feedback.clear();
        self.stroke = None;
        self.brush_segment = None;
        self.stroke_cells.clear();
        self.cache(scene);
        self.status = tr!("已取消当前操作；之前完成的修改已保留。").into();
        true
    }

    pub fn cancel_operation(&mut self, scene: &MapScene) {
        self.pending_symmetry = None;
        self.move_press = None;
        if self.cancel_active(scene) {
            return;
        }
        self.plateau.cancel();
        self.flatten.cancel();
        self.height_edit.cancel();
        self.fill.cancel();
        self.object_brush.cancel();
        self.region.cancel();
        self.tunnel_edit.cancel_draft();
        self.feedback.clear();
        self.tool = Tool::Select;
        self.status = tr!("已返回选择工具。").into();
    }

    pub(crate) fn tool_shortcuts(&mut self, ctx: &egui::Context) {
        if self.stroking {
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
        if ui.button(tr!("选择工具   V")).clicked() {
            self.activate_tool(Tool::Select);
            ui.close();
        }
        for (tool, label) in [
            (Tool::Move, tr!("移动所选对象   M")),
            (Tool::Clone, tr!("克隆所选对象   Ctrl+D")),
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
                egui::Button::new(tr!("删除所选对象 / 航点")),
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
                tr!("复制所选区域   Ctrl+C"),
                !self.region.cells.is_empty(),
            ),
            (
                super::region_edit::Action::Cut,
                tr!("剪切所选区域   Ctrl+X"),
                !self.region.cells.is_empty(),
            ),
            (
                super::region_edit::Action::Move,
                tr!("移动所选区域"),
                !self.region.cells.is_empty(),
            ),
            (
                super::region_edit::Action::Paste,
                tr!("粘贴已复制区域   Ctrl+V"),
                self.region.clipboard.is_some(),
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
