//! Direct tool entry points shared by the workbench and terrain workspace.
use super::*;
use crate::i18n::tr;
use crate::ui_theme::{self as theme, Icon};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum TerrainPage {
    #[default]
    Ground,
    Cliffs,
    Water,
    Roads,
}

impl TerrainPage {
    fn for_mode(mode: TerrainMode) -> Self {
        match mode {
            TerrainMode::Subtile
            | TerrainMode::Template
            | TerrainMode::Fill
            | TerrainMode::Raise
            | TerrainMode::Lower
            | TerrainMode::Flatten => Self::Ground,
            TerrainMode::HeightFill
            | TerrainMode::CliffHeightRepair
            | TerrainMode::CliffRepair
            | TerrainMode::Plateau
            | TerrainMode::CliffOutline
            | TerrainMode::CliffPolyline
            | TerrainMode::PlateauCut
            | TerrainMode::RampEntrance => Self::Cliffs,
            TerrainMode::Water
            | TerrainMode::WaterOutline
            | TerrainMode::WaterPolyline
            | TerrainMode::IceFill
            | TerrainMode::LandFill
            | TerrainMode::ShoreRepair
            | TerrainMode::CoastalCliff => Self::Water,
            TerrainMode::Road
            | TerrainMode::RoadPolyline
            | TerrainMode::RoadCut
            | TerrainMode::Bridge => Self::Roads,
        }
    }

    fn modes(self) -> &'static [(TerrainMode, &'static str)] {
        use TerrainMode::*;
        match self {
            Self::Ground => &[
                (Subtile, "地表画笔"),
                (Fill, "铺地 G"),
                (Template, "手工模板"),
                (Raise, "升高"),
                (Lower, "降低"),
                (Flatten, "平整高度"),
            ],
            Self::Cliffs => &[
                (HeightFill, "填高地"),
                (CliffHeightRepair, "修正悬崖高度"),
                (CliffRepair, "修复悬崖线"),
                (CliffOutline, "围合悬崖 C"),
                (CliffPolyline, "折线悬崖"),
                (Plateau, "矩形高台 H"),
                (RampEntrance, "坡道入口"),
                (PlateauCut, "切除高台"),
            ],
            Self::Water => &[
                (WaterOutline, "围合水域"),
                (WaterPolyline, "折线水域"),
                (Water, "矩形水域"),
                (LandFill, "回填陆地"),
                (ShoreRepair, "修复岸线"),
                (CoastalCliff, "临水悬崖"),
                (IceFill, "可破裂冰面"),
            ],
            Self::Roads => &[
                (Road, "绘制道路"),
                (RoadPolyline, "连续画路"),
                (RoadCut, "切除道路"),
                (Bridge, "架设桥梁"),
            ],
        }
    }
}

impl Editor {
    pub fn activate_terrain_mode(&mut self, mode: TerrainMode) {
        if self.session.document.is_none() || self.gesture_active() {
            return;
        }
        if self.tool != Tool::Terrain || self.terrain_mode != mode {
            self.gesture.picking_height = mode == TerrainMode::HeightFill;
        }
        if mode == TerrainMode::Fill && (self.tool != Tool::Terrain || self.terrain_mode != mode) {
            self.show_library(0, "", "");
        }
        if matches!(
            mode,
            TerrainMode::Subtile | TerrainMode::Template | TerrainMode::Fill
        ) {
            self.ui_state.terrain_subtiles = mode == TerrainMode::Subtile;
        }
        self.activate_tool(Tool::Terrain);
        self.gesture.plateau.cancel();
        self.gesture.flatten.cancel();
        self.gesture.fill.cancel();
        self.gesture.object_brush.cancel();
        self.terrain_mode = mode;
        self.ui_state.terrain_page = TerrainPage::for_mode(mode);
        self.status = tr!(
            "{arg0}；在左侧调整参数，Esc 取消当前操作。",
            arg0 = crate::i18n::text(mode.name())
        );
    }

    /// Selecting a fill material keeps rectangular ground painting active.
    pub(super) fn select_terrain_material(&mut self, index: usize, subtiles: bool) {
        if self.session.document.is_none() || self.gesture_active() {
            return;
        }
        let mode = if self.tool == Tool::Terrain && self.terrain_mode == TerrainMode::Fill {
            TerrainMode::Fill
        } else if subtiles {
            TerrainMode::Subtile
        } else {
            TerrainMode::Template
        };
        self.activate_terrain_mode(mode);
        self.brush = index;
    }

    pub fn quick_tools(&mut self, ui: &mut egui::Ui, button_height: f32) {
        ui.add_enabled_ui(
            self.session.document.is_some() && !self.gesture_active(),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(tr!("工具")).color(theme::MUTED));
                    for (tool, icon, label) in [
                        (Tool::Select, Icon::Select, tr!("选择")),
                        (Tool::Region, Icon::Select, tr!("框选")),
                        (Tool::Move, Icon::Move, tr!("移动")),
                        (Tool::Terrain, Icon::Terrain, tr!("地形")),
                        (Tool::Pick, Icon::Pick, tr!("吸管")),
                        (Tool::Place, Icon::Building, tr!("对象")),
                        (Tool::Ore, Icon::Ore, tr!("矿石")),
                        (Tool::Gems, Icon::Gem, tr!("宝石")),
                        (Tool::Waypoint, Icon::Flag, tr!("航点")),
                        (Tool::Tunnel, Icon::Move, tr!("隧道")),
                        (Tool::Erase, Icon::Erase, tr!("擦除")),
                    ] {
                        if theme::button_with_height(
                            ui,
                            icon,
                            label,
                            72.,
                            button_height,
                            self.tool == tool,
                        )
                        .on_hover_text(format!(
                            "{}  {}\n{}",
                            tool.name(),
                            tool.shortcut(),
                            tool.hint()
                        ))
                        .clicked()
                        {
                            self.activate_tool(tool);
                        }
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new(tr!("地形")).color(theme::MUTED));
                    for (mode, label) in [
                        (TerrainMode::Subtile, tr!("画笔")),
                        (TerrainMode::Fill, tr!("铺地 G")),
                        (TerrainMode::CliffOutline, tr!("围合悬崖 C")),
                        (TerrainMode::CliffPolyline, tr!("折线悬崖")),
                        (TerrainMode::Plateau, tr!("高台 H")),
                        (TerrainMode::PlateauCut, tr!("切除高台")),
                        (TerrainMode::HeightFill, tr!("填高地")),
                        (TerrainMode::RampEntrance, tr!("坡道")),
                        (TerrainMode::WaterOutline, tr!("水域")),
                        (TerrainMode::WaterPolyline, tr!("折线水域")),
                        (TerrainMode::Road, tr!("道路")),
                    ] {
                        if ui
                            .add(
                                egui::Button::new(label).selected(
                                    self.tool == Tool::Terrain && self.terrain_mode == mode,
                                ),
                            )
                            .on_hover_text(crate::i18n::text(mode.name()))
                            .clicked()
                        {
                            self.activate_terrain_mode(mode);
                        }
                    }
                });
            },
        );
    }

    pub(super) fn terrain_tools(&mut self, ui: &mut egui::Ui, ice_available: bool) {
        ui.horizontal_wrapped(|ui| {
            for (page, label) in [
                (TerrainPage::Ground, tr!("地表")),
                (TerrainPage::Cliffs, tr!("悬崖")),
                (TerrainPage::Water, tr!("水域")),
                (TerrainPage::Roads, tr!("道路 / 桥")),
            ] {
                ui.selectable_value(&mut self.ui_state.terrain_page, page, label);
            }
        });
        if self.ui_state.terrain_page == TerrainPage::Ground
            && self.tool == Tool::Terrain
            && matches!(
                self.terrain_mode,
                TerrainMode::Subtile | TerrainMode::Template | TerrainMode::Fill
            )
        {
            egui::CollapsingHeader::new(tr!("画笔、填充与高度工具"))
                .show(ui, |ui| self.terrain_mode_buttons(ui, ice_available));
        } else {
            self.terrain_mode_buttons(ui, ice_available);
        }
    }

    fn terrain_mode_buttons(&mut self, ui: &mut egui::Ui, ice_available: bool) {
        let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
        ui.add_enabled_ui(
            self.session.document.is_some() && !self.gesture_active(),
            |ui| {
                for pair in self.ui_state.terrain_page.modes().chunks(2) {
                    let visible = |mode| mode != TerrainMode::IceFill || ice_available;
                    if !pair.iter().any(|&(mode, _)| visible(mode)) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        for &(mode, label) in pair {
                            if !visible(mode) {
                                continue;
                            }
                            if ui
                                .add_sized(
                                    [width, 28.],
                                    egui::Button::new(crate::i18n::text(label)).wrap().selected(
                                        self.tool == Tool::Terrain && self.terrain_mode == mode,
                                    ),
                                )
                                .on_hover_text(if mode == TerrainMode::IceFill {
                                    tr!("框选或涂抹冻结平坦水面，自动拼接冰缘。橙色格会保留。")
                                } else {
                                    crate::i18n::text(mode.name())
                                })
                                .clicked()
                            {
                                self.activate_terrain_mode(mode);
                            }
                        }
                    });
                }
            },
        );
    }
}
