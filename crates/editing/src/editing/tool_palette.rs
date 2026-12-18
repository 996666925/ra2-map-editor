//! Direct tool entry points shared by the workbench and terrain workspace.
use super::*;
use crate::i18n::tr;
use crate::ui_theme::{self as theme, Icon};

mod terrain_icons;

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
                let tools = [
                    (Tool::Select, Icon::Select, tr!("选择")),
                    (Tool::Region, Icon::Region, tr!("框选")),
                    (Tool::Move, Icon::Move, tr!("移动")),
                    (Tool::Terrain, Icon::Terrain, tr!("地形")),
                    (Tool::Pick, Icon::Pick, tr!("吸管")),
                    (Tool::Place, Icon::Building, tr!("对象")),
                    (Tool::Ore, Icon::Ore, tr!("矿石")),
                    (Tool::Gems, Icon::Gem, tr!("宝石")),
                    (Tool::Waypoint, Icon::Flag, tr!("航点")),
                    (Tool::Tunnel, Icon::Tunnel, tr!("隧道")),
                    (Tool::Erase, Icon::Erase, tr!("擦除")),
                ];
                // Measure the translated tools and their trailing menu.
                let menu = tr!("地形工具 ▾");
                let spacing = ui.spacing().item_spacing.x;
                let labels: f32 = tools
                    .iter()
                    .map(|(_, _, label)| theme::icon_button_width(ui, label, 61.) + spacing)
                    .sum();
                let menu_width = ui
                    .painter()
                    .layout_no_wrap(
                        menu.into(),
                        egui::TextStyle::Button.resolve(ui.style()),
                        theme::TEXT,
                    )
                    .size()
                    .x
                    + 2. * ui.spacing().button_padding.x;
                const SEPARATOR_WIDTH: f32 = 5.;
                let separators = 5. * (SEPARATOR_WIDTH + spacing);
                // Leave a gap before the right-aligned actions, including room for
                // pixel rounding across the row of individually sized controls.
                let actions_gap = 12.;
                let tool_space = ui.available_width() - menu_width - separators - actions_gap;
                let compact = tool_space < labels;
                // Keep the publication label and play button visible on narrow windows.
                let icon_width = (tool_space / tools.len() as f32 - spacing)
                    .floor()
                    .clamp(26., 32.);
                for (tool, icon, label) in tools {
                    if matches!(
                        tool,
                        Tool::Terrain | Tool::Place | Tool::Waypoint | Tool::Erase
                    ) {
                        ui.add(egui::Separator::default().spacing(SEPARATOR_WIDTH));
                    }
                    if theme::button_with_height(
                        ui,
                        icon,
                        if compact { "" } else { label },
                        if compact { icon_width } else { 61. },
                        button_height,
                        self.tool == tool,
                    )
                    .accessible_name(label)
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
                ui.add(egui::Separator::default().spacing(SEPARATOR_WIDTH));
                ui.menu_button(menu, |ui| {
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
                            ui.close();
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
        self.terrain_mode_buttons(ui, ice_available);
    }

    fn terrain_mode_buttons(&mut self, ui: &mut egui::Ui, ice_available: bool) {
        let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.;
        ui.add_enabled_ui(
            self.session.document.is_some() && !self.gesture_active(),
            |ui| {
                let modes = self.ui_state.terrain_page.modes();
                let visible = |mode| mode != TerrainMode::IceFill || ice_available;
                ui.spacing_mut().button_padding.x = 5.;
                let font = egui::FontId::proportional(12.);
                // Keep both columns aligned. Drop the icons as a group before
                // wrapping a translated label in a narrow dock.
                let widest = modes
                    .iter()
                    .filter(|&&(mode, _)| visible(mode))
                    .map(|&(_, key)| {
                        ui.painter()
                            .layout_no_wrap(
                                crate::i18n::text(key).into(),
                                font.clone(),
                                theme::TEXT,
                            )
                            .size()
                            .x
                    })
                    .fold(0., f32::max);
                let show_icons = width
                    >= widest
                        + 2. * ui.spacing().button_padding.x
                        + 16.
                        + ui.spacing().item_spacing.x
                        + 2.;
                for pair in modes.chunks(2) {
                    if !pair.iter().any(|&(mode, _)| visible(mode)) {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        for &(mode, label) in pair {
                            if !visible(mode) {
                                continue;
                            }
                            let selected = self.tool == Tool::Terrain && self.terrain_mode == mode;
                            let label =
                                egui::RichText::new(crate::i18n::text(label)).font(font.clone());
                            let button = if show_icons {
                                egui::Button::new((
                                    terrain_icons::symbol(mode, selected),
                                    label,
                                    egui::Atom::grow(),
                                ))
                            } else {
                                egui::Button::new(label)
                            };
                            if ui
                                .add_sized([width, 26.], button.wrap().selected(selected))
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
