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
                (Subtile, crate::i18n::source!(terrain.surface_brush)),
                (Fill, crate::i18n::source!(terrain.fill_g)),
                (Template, crate::i18n::source!(terrain.manual_templates)),
                (Raise, crate::i18n::source!(terrain.raise)),
                (Lower, crate::i18n::source!(terrain.lower)),
                (Flatten, crate::i18n::source!(terrain.flatten_height)),
            ],
            Self::Cliffs => &[
                (HeightFill, crate::i18n::source!(terrain.fill_high_ground)),
                (
                    CliffHeightRepair,
                    crate::i18n::source!(workspace.repair_cliff_heights),
                ),
                (CliffRepair, crate::i18n::source!(terrain.repair_cliff_line)),
                (CliffOutline, crate::i18n::source!(terrain.cliff_outline_c)),
                (CliffPolyline, crate::i18n::source!(terrain.cliff_polyline)),
                (Plateau, crate::i18n::source!(terrain.plateau_h)),
                (RampEntrance, crate::i18n::source!(terrain.ramp_entrance)),
                (PlateauCut, crate::i18n::source!(terrain.cut_plateau)),
            ],
            Self::Water => &[
                (WaterOutline, crate::i18n::source!(terrain.water_outline)),
                (WaterPolyline, crate::i18n::source!(terrain.water_polyline)),
                (Water, crate::i18n::source!(terrain.water_rectangle)),
                (LandFill, crate::i18n::source!(terrain.reclaim_land)),
                (ShoreRepair, crate::i18n::source!(terrain.repair_shore)),
                (CoastalCliff, crate::i18n::source!(terrain.coastal_cliffs)),
                (IceFill, crate::i18n::source!(terrain.breakable_ice)),
            ],
            Self::Roads => &[
                (Road, crate::i18n::source!(terrain.draw_roads)),
                (RoadPolyline, crate::i18n::source!(terrain.draw_road_route)),
                (RoadCut, crate::i18n::source!(terrain.remove_roads)),
                (Bridge, crate::i18n::source!(terrain.build_bridge)),
            ],
        }
    }
}

#[test]
fn dynamic_tool_and_history_labels_have_translations() {
    let check = |key: &str| {
        assert!(crate::i18n::has_source(key), "{key}");
    };
    for tool in interaction::TOOL_KEYS
        .map(|(_, tool, _)| tool)
        .into_iter()
        .chain([
            Tool::Paste,
            Tool::RegionMove,
            Tool::Clone,
            Tool::Gems,
            Tool::Overlay,
        ])
    {
        check(tool.name_key());
    }
    for mode in TerrainMode::ALL {
        check(mode.name());
        let &(_, label) = TerrainPage::for_mode(mode)
            .modes()
            .iter()
            .find(|(candidate, _)| *candidate == mode)
            .unwrap();
        check(label);
    }
    for category in ra2_map_assets::terrain_library::TerrainCategory::ALL {
        check(category.name());
    }
    for kind in ra2_map_scene::bridge_tools::BridgeKind::ALL {
        check(kind.name());
    }
    for key in [
        crate::i18n::source!(editing.paint_objects),
        crate::i18n::source!(editing.change_object_properties),
        crate::i18n::source!(editing.change_waypoint_number),
        crate::i18n::source!(editing.update_garrison_script),
        crate::i18n::source!(editing.delete_object_waypoint),
        crate::i18n::source!(terrain.delete_tunnel),
        crate::i18n::source!(terrain.change_tunnel_exit_direction),
        crate::i18n::source!(terrain.draw_tunnel),
        crate::i18n::source!(editing.cut_region),
        crate::i18n::source!(editing.delete_region),
        crate::i18n::source!(terrain.paint_breakable_ice),
        crate::i18n::source!(terrain.fill_brush),
        crate::i18n::source!(terrain.fill_rectangle),
        crate::i18n::source!(editing.mark_ice_growth),
        crate::i18n::source!(editing.clear_ice_growth_marks),
    ] {
        check(key);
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
            terrain.adjust_options_left_esc_cancels,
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
                    (Tool::Select, Icon::Select, tr!(common.select)),
                    (Tool::Region, Icon::Region, tr!(common.region)),
                    (Tool::Move, Icon::Move, tr!(common.move_label)),
                    (Tool::Terrain, Icon::Terrain, tr!(common.terrain)),
                    (Tool::Pick, Icon::Pick, tr!(common.picker)),
                    (Tool::Place, Icon::Building, tr!(common.objects)),
                    (Tool::Ore, Icon::Ore, tr!(common.ore)),
                    (Tool::Gems, Icon::Gem, tr!(common.gems)),
                    (Tool::Waypoint, Icon::Flag, tr!(common.waypoints)),
                    (Tool::Tunnel, Icon::Tunnel, tr!(common.tunnel)),
                    (Tool::Erase, Icon::Erase, tr!(common.erase)),
                ];
                // Measure the translated tools and their trailing menu.
                let menu = tr!(terrain.terrain_tools);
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
                        (TerrainMode::Subtile, tr!(terrain.brush)),
                        (TerrainMode::Fill, tr!(terrain.fill_g)),
                        (TerrainMode::CliffOutline, tr!(terrain.cliff_outline_c)),
                        (TerrainMode::CliffPolyline, tr!(terrain.cliff_polyline)),
                        (TerrainMode::Plateau, tr!(terrain.plateau_short)),
                        (TerrainMode::PlateauCut, tr!(terrain.cut_plateau)),
                        (TerrainMode::HeightFill, tr!(terrain.fill_high_ground)),
                        (TerrainMode::RampEntrance, tr!(terrain.ramps)),
                        (TerrainMode::WaterOutline, tr!(terrain.water)),
                        (TerrainMode::WaterPolyline, tr!(terrain.water_polyline)),
                        (TerrainMode::Road, tr!(terrain.roads)),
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
                (TerrainPage::Ground, tr!(terrain.ground)),
                (TerrainPage::Cliffs, tr!(terrain.cliffs)),
                (TerrainPage::Water, tr!(terrain.water)),
                (TerrainPage::Roads, tr!(terrain.roads_bridges)),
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
                                    tr!(terrain.freeze_flat_water_rectangle_brush_ice)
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
