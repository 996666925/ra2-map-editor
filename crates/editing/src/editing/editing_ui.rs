use super::*;
use crate::i18n::tr;
use crate::ui_theme::{self as theme, Icon};
use egui::{RichText, TextureHandle};
use ra2_map_document::{mission::schema::MAX_WAYPOINT_INDEX, region::OBJECT_SECTIONS};

#[derive(Default)]
pub(super) struct EditorUi {
    pub framework: bool,
    pub framework_textures: crate::framework_view::Textures,
    pub(super) tab: u8,
    pub(super) terrain_page: tool_palette::TerrainPage,
    pub(super) filters: [String; 5],
    object_category: Option<&'static str>,
    pub sprite_source: Option<Arc<ra2_map_assets::sprites::SpritePalette>>,
    pub sprites: HashMap<(String, String), TextureHandle>,
    pub map_sprites: HashMap<usize, TextureHandle>,
    pub textures: HashMap<(u16, u8, u8), TextureHandle>,
    pub terrain_palette: usize,
    pub template_textures: HashMap<(u16, u8), TextureHandle>,
    pub terrain_category: Option<ra2_map_assets::terrain_library::TerrainCategory>,
    pub terrain_group: Option<u16>,
    pub terrain_subtiles: bool,
    pub terrain_variants: bool,
    pub terrain_query: Option<egui::Id>,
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
            ui.selectable_value(&mut self.height_absolute, false, tr!("按层数升降"));
            ui.selectable_value(&mut self.height_absolute, true, tr!("指定目标高度"));
        });
        if self.height_absolute {
            ui.add(
                egui::Slider::new(
                    &mut self.height_target,
                    0..=if self.smooth_heights { 12 } else { 127 },
                )
                .text(tr!("目标高度")),
            );
            ui.small(tr!("升高只抬高低于目标的地面，降低只压低高于目标的地面。"));
            if !self.smooth_heights {
                ui.small(tr!("悬崖以崖顶作为目标高度，完整模板保持相对高度差。"));
            }
        } else {
            ui.add(egui::Slider::new(&mut self.height_step, 1..=127).text(tr!("每笔升降层数")));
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
                    .on_hover_text(tr!("保存当前地图  Ctrl+S"))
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
                    doc.undo_name().map(str::to_owned),
                    doc.redo_name().map(str::to_owned),
                )
            })
            .unwrap_or_default();
        ui.add_enabled_ui(
            undo.is_some() || self.gesture_active() || self.object_properties_dirty(),
            |ui| {
                if theme::button_with_height(ui, Icon::Undo, "", 28., toolbar_button_height, false)
                    .on_hover_text(if self.gesture_active() {
                        tr!("取消当前一笔  Ctrl+Z / Esc").into()
                    } else if self.object_properties_dirty() {
                        tr!("取消当前属性输入  Ctrl+Z").into()
                    } else {
                        tr!(
                            "撤销  Ctrl+Z\n{arg0}",
                            arg0 = crate::i18n::text(&undo.unwrap_or_default())
                        )
                    })
                    .clicked()
                {
                    self.history(false, scene);
                }
            },
        );
        ui.add_enabled_ui(redo.is_some(), |ui| {
            if theme::button_with_height(ui, Icon::Redo, "", 28., toolbar_button_height, false)
                .on_hover_text(tr!(
                    "重做  Ctrl+Y\n{arg0}",
                    arg0 = crate::i18n::text(&redo.unwrap_or_default())
                ))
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
            (0, tr!("地形")),
            (1, tr!("对象")),
            (2, tr!("航点")),
            (3, tr!("覆盖物")),
            (4, tr!("动画")),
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
            ui.label(RichText::new(tr!("先打开一张地图")).color(theme::MUTED));
            ui.small(tr!("地形素材在独立面板显示，其他素材在工具参数中选择。"));
            return;
        };
        ui.add_space(4.);
        theme::section(ui, tr!("对称绘制"), "");
        let mut configuration = self.symmetry_configuration(scene);
        ui.add_enabled_ui(!self.gesture_active(), |ui| {
            use ra2_map_mcp::contracts::SymmetryMode as Mode;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut configuration.mode, Mode::Off, tr!("关闭"));
                ui.selectable_value(&mut configuration.mode, Mode::Horizontal, tr!("水平轴"));
                ui.selectable_value(&mut configuration.mode, Mode::Vertical, tr!("垂直轴"));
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
                    ui.label(tr!("轴偏移"));
                    ui.add(egui::DragValue::new(&mut *offset).range(-limit..=limit));
                    if ui
                        .add_enabled(*offset != 0, egui::Button::new(tr!("居中")))
                        .clicked()
                    {
                        *offset = 0;
                    }
                });
                ui.small(match configuration.mode {
                    Mode::Horizontal => tr!("按地图行移动，正值向下。"),
                    _ => tr!("按地图列移动，正值向右。"),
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
                        "{arg0} · 设置",
                        arg0 = crate::i18n::text(self.terrain_mode.name())
                    ))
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
                ui.small(tr!("此工具自动选用当前环境的地形，无需挑选素材。"));
            }
            if ui
                .add_enabled(
                    !self.gesture_active(),
                    egui::Button::new(tr!("手工拼贴地形…")),
                )
                .on_hover_text(tr!("切换到完整模板模式，自行选择悬崖、坡面等素材"))
                .clicked()
            {
                self.activate_terrain_mode(TerrainMode::Template);
            }
            return;
        }
        if !self.terrain_library_active() {
            theme::section(ui, tr!("素材库"), "");
            ui.add_enabled_ui(!self.gesture_active(), |ui| {
                // Long option rows above must not widen the catalog past its dock.
                ui.set_max_width(sidebar_width);
                self.asset_library(ui, Some(scene))
            });
        }
    }

    pub fn asset_library(&mut self, ui: &mut egui::Ui, scene: Option<&MapScene>) {
        let Some(scene) = scene else {
            ui.label(tr!("先打开一张地图"));
            return;
        };
        if !scene.sprites.complete {
            ui.small("完整素材库尚未就绪；地图尚未用到的对象暂不能放置。");
        }
        if self.ui_state.tab == 0
            && self.tool == Tool::Terrain
            && (self.terrain_mode.planned()
                || self.terrain_mode.edits_height()
                || self.terrain_mode == TerrainMode::IceFill)
        {
            ui.small(tr!("此工具自动选用当前环境的地形，无需挑选素材。"));
            return;
        }
        if self.ui_state.tab != 0 && self.ui_state.tab != 2 {
            ui.horizontal(|ui| {
                let search_width = if self.ui_state.tab == 1 {
                    (ui.available_width() - 144.).max(60.)
                } else {
                    ui.available_width()
                };
                ui.add(
                    egui::TextEdit::singleline(
                        &mut self.ui_state.filters[self.ui_state.tab as usize],
                    )
                    .hint_text(tr!("筛选名称或编号…"))
                    .desired_width(search_width),
                );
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
                    RichText::new(tr!(
                        "{arg0} / {arg1} 个对象",
                        arg0 = matching.len(),
                        arg1 = total
                    ))
                    .color(theme::MUTED)
                    .size(11.),
                );
                if animations {
                    ui.small(tr!("动画预览；游戏中的生成由规则或触发器控制。"));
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
                                            let detail = scene
                                                .sprites
                                                .get(section, id)
                                                .map(|p| p.detail.as_str())
                                                .unwrap_or(tr!("无图像"));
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
                                                    ui.label(detail);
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
                ui.small(tr!("墙、桥、箱子及其他覆盖物；每格一个类型。"));
                let entries: Vec<_> = scene
                    .catalog
                    .overlays
                    .iter()
                    .enumerate()
                    .filter(|(_, id)| scene.catalog.object_matches(id, &filter))
                    .collect();
                ui.small(tr!(
                    "{arg0} / {arg1} 个覆盖物",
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
                                            let detail = scene
                                                .sprites
                                                .get("Overlay", id)
                                                .map(|p| p.detail.as_str())
                                                .unwrap_or(tr!("无图像"));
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
                                                .on_hover_text(format!(
                                                    "{}\n{detail}",
                                                    scene.catalog.object_label(id)
                                                ));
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
                    RichText::new(tr!("遭遇战起点"))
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
                ui.label(RichText::new(tr!("地图航点")).color(theme::MUTED).size(11.));
                let entries: Vec<_> = self
                    .records
                    .iter()
                    .filter(|(_, r)| r.section == "Waypoints" && r.cell().is_some())
                    .map(|(&id, r)| (id, r.key.clone(), r.cell().unwrap()))
                    .collect();
                egui::ScrollArea::vertical()
                    .id_salt("waypoint-palette")
                    // Keep the catalog reachable by the outer sidebar scroll,
                    // even when the tool parameters use the available height.
                    .max_height((ui.clip_rect().bottom() - ui.cursor().top() - 12.).max(90.))
                    .show_rows(ui, 28., entries.len(), |ui, rows| {
                        for index in rows {
                            let (id, key, cell) = &entries[index];
                            if ui
                                .add_sized(
                                    [ui.available_width(), 28.],
                                    theme::catalog_row(
                                        tr!(
                                            "航点 {key}     {arg0}, {arg1}",
                                            key = key,
                                            arg0 = cell[0],
                                            arg1 = cell[1]
                                        ),
                                        self.selected == Some(*id),
                                    ),
                                )
                                .clicked()
                            {
                                self.select_from_canvas(Some(*id));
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
            if ui
                .checkbox(&mut self.flatten_fixed, tr!("固定目标高度"))
                .changed()
                && !self.flatten_fixed
            {
                self.gesture.picking_height = false;
            }
            if !self.flatten_fixed {
                ui.small(tr!("每笔从按下处取高，按住拖刷；松手提交，Esc 取消。"));
            }
        }
        let max = if self.terrain_mode == TerrainMode::Flatten && self.smooth_heights {
            12
        } else {
            127
        };
        if ui
            .add_enabled(
                !flatten || self.flatten_fixed,
                egui::Slider::new(&mut self.flatten_level, 0..=max).text(tr!("目标高度")),
            )
            .changed()
        {
            self.gesture.picking_height = false;
        }
        if ui
            .toggle_value(&mut self.gesture.picking_height, tr!("拾取高度"))
            .clicked()
            && flatten
            && self.gesture.picking_height
        {
            self.flatten_fixed = true;
        }
        if self.gesture.picking_height {
            ui.small(tr!("点击崖顶或地面拾取高度；此次点击不会修改地图。"));
        }
    }

    pub fn tool_options(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        if self.tool == Tool::Place {
            ui.horizontal(|ui| {
                ui.label(RichText::new(tr!("放置设置")).strong().size(13.));
                ui.small(tr!("操作帮助")).on_hover_ui(|ui| {
                    ui.small(tr!("轮廓显示实际占地；红色表示越界、占用或高低不平。"));
                    ui.small(tr!(
                        "按住左键拖动连刷，同一笔按占地去重；不可放置的位置自动跳过。"
                    ));
                    ui.small(tr!(
                        "按住 Shift 锁定地图轴向；松开恢复自由连刷，拖动中也可按下。"
                    ));
                    ui.small(tr!("松手提交，Esc / 右键取消整笔，Ctrl+Z 整笔撤销。"));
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
                        .unwrap_or(tr!("当前地图仅支持查看")),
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
            ui.label(RichText::new(tr!("笔刷大小")).color(theme::MUTED).size(11.));
            let max_size = self.max_brush_size();
            ui.add(egui::Slider::new(self.brush_size_mut(), 1..=max_size).text(tr!("格")));
        }
        match self.tool {
            Tool::Terrain => {
                if self.terrain_mode == TerrainMode::IceFill {
                    if scene.palette.bundled_ice_sets.is_some() {
                        self.fill_controls(ui);
                        ui.checkbox(&mut self.ice_soften_shore, tr!("临岸碎冰过渡"))
                            .on_hover_text(tr!(
                                "宽阔冰面接岸时留一格碎冰水域，不改岸线。需要冰面直接接岸时可关闭。"
                            ));
                        ui.checkbox(&mut self.ice_fill_growth, tr!("铺冰时标记可再冻结"));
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
                        egui::Label::new(RichText::new(&brush.label).size(11.).color(theme::MUTED))
                            .truncate(),
                    );
                }
                ui.add_space(6.);
                if !self.terrain_mode.planned() {
                    ui.checkbox(&mut self.auto_lat, tr!("自动地表过渡（LAT）"));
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
                    ui.checkbox(
                        &mut configuration.bridge_repair_huts,
                        tr!("添加桥梁维修小屋"),
                    )
                    .on_hover_text(tr!(
                        "在桥梁两端各放置一个中立维修小屋；需要桥头旁有平坦空地。"
                    ));
                    self.publish_terrain_configuration(&configuration);
                    if self.bridge_kind.high() {
                        ui.small(tr!("从一侧高地或悬崖拖到另一侧，端点自动贴合崖边。两岸等高，桥下地形可以继续降低。"));
                    } else {
                        ui.small(tr!("按住左键从一岸拖到另一岸，桥面预览随鼠标变长。未接岸时显示红色预览，接齐同高陆地后变绿，松开放置。"));
                    }
                    ui.small(tr!(
                        "拖动自动吸附两个地图轴向；桥头附近需留出足够宽的平坦通路。"
                    ));
                    ui.small(tr!(
                        "自动放置桥面；高桥同时替换桥头。绿色可放置，红色说明原因，Esc 取消。"
                    ));
                } else if self.terrain_mode.planned() {
                    self.plateau_options(ui, scene);
                } else if self.terrain_mode.edits_height() {
                    ui.checkbox(&mut self.smooth_heights, tr!("自动生成连续坡面"));
                    if self.smooth_heights {
                        ui.checkbox(&mut self.height_vertices, tr!("顶点模式 A"));
                        ui.small(tr!("Shift 陡坡；Ctrl+Shift 强制塑形；Alt+Shift 锁轴画线。"));
                    }
                    if self.terrain_mode == TerrainMode::Flatten {
                        self.height_pick_options(ui);
                        ui.small(tr!("鼠标所在处可用 ↑ / ↓ 升降一层；滚轮保持缩放地图。"));
                        if !self.smooth_heights {
                            ui.small(tr!("平整会保留悬崖高度；改变崖壁基准请使用修正悬崖高度。"));
                        }
                    } else {
                        self.height_change_options(ui);
                        if !self.height_vertices || !self.smooth_heights {
                            ui.small(tr!(
                                "点击悬崖直接整体升降；Ctrl 扩展到相连的同组悬崖，忽略笔刷大小。"
                            ));
                        }
                        if !self.smooth_heights {
                            ui.small(tr!("悬崖按完整模板一起升降，保持子块高度差；模板不完整或高度越界时拒绝修改。"));
                        }
                    }
                    ui.small(tr!("拖动选择区域，释放后整笔塑形。每格每笔只升降一次。"));
                } else if self.terrain_mode == TerrainMode::Template {
                    self.terrain_template_options(ui, scene);
                } else if self.terrain_mode == TerrainMode::Fill {
                    ui.small(tr!(
                        "保留每格高度；绿色为铺地范围，橙色为保留的坡道、悬崖、道路和水岸。"
                    ));
                    ui.small(tr!("自动 LAT 会修补边缘，浅蓝色标出范围外的过渡调整。"));
                } else {
                    if self.terrain_mode == TerrainMode::Subtile {
                        let mut fixed = self.template_level.is_some();
                        if ui.checkbox(&mut fixed, tr!("指定模板基准高度")).changed() {
                            self.template_level = fixed.then_some(0);
                        }
                        if let Some(level) = &mut self.template_level {
                            ui.add(egui::Slider::new(level, 0..=127).text(tr!("基准高度")));
                        }
                        ui.small(tr!(
                            "PageUp / PageDown 调整放置基准高度；取消指定高度可恢复跟随地面。"
                        ));
                    }
                    ui.small(tr!(
                        "拖动连续绘制；悬崖子块按低地基准加模板高度，重复绘制不会叠高。"
                    ));
                    ui.small(tr!(
                        "Ctrl 点击连通铺地；Alt 拖动直线；Ctrl+Shift 放置时关闭自动 LAT。"
                    ));
                }
                if !self.terrain_mode.planned()
                    && self.terrain_mode != TerrainMode::Fill
                    && !(self.terrain_mode.edits_height() && self.smooth_heights)
                {
                    ui.small(tr!(
                        "按住 Shift 锁定地图轴向；松开恢复自由绘制，拖动中也可按下。"
                    ));
                }
            }
            Tool::Ore | Tool::Gems => {
                ui.add_space(4.);
                ui.label(
                    RichText::new(tr!("矿石储量阶段"))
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
                    .unwrap_or(tr!("未知"));
                theme::field(ui, tr!("覆盖物"), scene.catalog.object_label(id));
                let frame_max = self.tool_overlay_frame_max(scene, self.tool);
                // Keep a long translated label from widening the sidebar and
                // pushing the restored catalog under the canvas.
                ui.label(tr!("帧 / 连接阶段"));
                ui.add(egui::Slider::new(&mut self.overlay_frame, 0..=frame_max))
                    .accessible_name(tr!("帧 / 连接阶段"));
                ui.checkbox(&mut self.auto_walls, tr!("自动连接同类墙体"));
                ui.small(tr!("拖动放置；桥梁连接帧需手动选择。"));
            }
            Tool::Region | Tool::Paste | Tool::RegionMove => {
                self.region_options(ui, scene);
            }
            Tool::Clone => {
                ui.checkbox(&mut self.allow_overlap, tr!("允许对象重叠"));
                ui.small(tr!("点击目标位置克隆完整属性，Esc 退出。"));
            }
            Tool::Place => {
                let houses = self.houses(scene);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(tr!("所属方")).size(11.).color(theme::MUTED));
                    ui.vertical(|ui| {
                        Self::house_picker(ui, "placement-owner", &mut self.owner, &houses);
                    });
                });
                if self.section == "Infantry" {
                    ui.horizontal(|ui| {
                        ui.label(tr!("子格"));
                        ui.add(egui::DragValue::new(&mut self.infantry_subcell).range(0..=4))
                            .accessible_name(tr!("步兵子格"));
                    });
                }
                ui.checkbox(&mut self.allow_overlap, tr!("允许对象重叠"));
            }
            Tool::Waypoint => {
                ui.add(
                    egui::DragValue::new(&mut self.waypoint)
                        .range(0..=MAX_WAYPOINT_INDEX)
                        .prefix(tr!("航点编号  ")),
                );
                ui.small(tr!("点击地图设置航点位置。0～7 用于出生点；9～120 人地图还使用扩展编号。可在“设置 → 地图信息”中增减数量。"));
            }
            Tool::Tunnel => self.tunnel_options(ui, scene),
            Tool::Move => {
                ui.checkbox(&mut self.allow_overlap, tr!("允许对象重叠"));
                ui.small(tr!("先选择对象，再点击地图上的目标位置。"));
            }
            Tool::Select => {
                ui.small(tr!(
                    "点击格子检查地形；点击对象或航点后拖动或再点击目标格移动。"
                ));
            }
            Tool::Pick => {
                ui.small(tr!("点击地图吸取地形，并切换到地形画笔。"));
            }
            Tool::Erase => {
                ui.add_enabled_ui(!self.gesture_active(), |ui| {
                    let layers = &mut self.erase_layers;
                    ui.checkbox(&mut layers.overlays, tr!("擦除覆盖物"))
                        .on_hover_text(tr!(
                            "拖动清除矿石、覆盖物及高桥桥头；桥头按完整模板擦除并补回悬崖。"
                        ));
                    ui.checkbox(&mut layers.terrain, tr!("擦除地形"))
                        .on_hover_text(tr!("将刷过的格子恢复为当前地图主题的基础地形。"));
                    ui.checkbox(&mut layers.height, tr!("擦除高度"))
                        .on_hover_text(tr!("将刷过的格子高度归零。"));
                    ui.checkbox(&mut layers.objects, tr!("擦除对象"))
                        .on_hover_text(tr!("删除笔刷碰到的建筑、单位、树木及污迹；保留航点。"));
                });
                if self.erase_layers.overlays || self.erase_layers.objects {
                    ui.checkbox(&mut self.auto_walls, tr!("自动重连剩余墙体"));
                }
            }
        }
    }
}
fn category(section: Option<&str>) -> &str {
    match section {
        None => tr!("全部"),
        Some("Structures") => tr!("建筑"),
        Some("Units") => tr!("车辆"),
        Some("Infantry") => tr!("步兵"),
        Some("Aircraft") => tr!("飞机"),
        Some("Terrain") => tr!("树木 / 地形对象"),
        Some("Smudge") => tr!("弹坑 / 污迹"),
        Some(section) => section,
    }
}

fn fit_size(size: egui::Vec2, bound: egui::Vec2) -> egui::Vec2 {
    size * (bound.x / size.x.max(1.))
        .min(bound.y / size.y.max(1.))
        .min(1.)
}
pub(super) fn sprite_texture(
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
