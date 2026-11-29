//! Map information, geometry planning, automatic lighting/crate edits and read-only previews.
use crate::i18n::tr;
use crate::{editing::Editor, map::MapScene};
use eframe::egui;
use ra2_map_document::{
    document::{MapDocument, Snapshot},
    lighting::{COMPONENTS, Draft, Profile},
    map_settings::{self, Footprints, Options, Plan},
    new_map::{MAX_MAP_DIMENSION, MAX_MAP_SPAN, MIN_MAP_DIMENSION},
    production_settings::{self, Restriction, Restrictions},
};
use std::time::{Duration, Instant};

#[cfg(test)]
#[path = "map_ui_layout/workspace_tests.rs"]
mod layout_workspace_tests;

#[derive(Clone, Copy)]
enum LayoutCommand {
    Save(bool),
    Playtest,
    Undo,
    Redo,
    Leave,
}

#[derive(Default)]
pub(crate) struct MapSettingsUi {
    pub open: bool,
    pub tab: u8,
    identity: Option<(u64, u64)>,
    options: Option<Options>,
    room_options: Option<crate::room_options_ui::Draft>,
    original_room_options: Option<crate::room_options_ui::Draft>,
    original: Option<Options>,
    light: Option<Draft>,
    original_light: Option<Draft>,
    crates: Option<ra2_map_document::crate_settings::Draft>,
    original_crates: Option<ra2_map_document::crate_settings::Draft>,
    info: Option<ra2_map_document::map_information::Draft>,
    original_info: Option<ra2_map_document::map_information::Draft>,
    ui_layout: Option<crate::map_ui_layout::Draft>,
    original_ui_layout: Option<crate::map_ui_layout::Draft>,
    layout_command: Option<LayoutCommand>,
    layout_confirm_leave: bool,
    layout_edit_focus: Option<egui::Id>,
    layout_geometry_active: bool,
    layout_art_import: Option<crate::map_ui_layout::art_import::Pending>,
    layout_art_resources: Option<std::path::PathBuf>,
    production: Restrictions,
    original_production: Restrictions,
    name: Option<String>,
    original_name: Option<String>,
    author: String,
    original_author: String,
    players: u8,
    original_players: u8,
    pub profile: Profile,
    preview: bool,
    due: Option<Instant>,
    blocked: Vec<map_settings::Affected>,
    worker: Option<std::sync::mpsc::Receiver<anyhow::Result<Plan>>>,
    message: String,
    completion: crate::form_edit::EditCompletion,
    finish_close: Option<egui::Id>,
    light_editing: bool,
    crates_editing: bool,
    info_editing: bool,
}
impl MapSettingsUi {
    pub(crate) fn smoke_preview(&mut self, doc: &MapDocument, profile: Profile) {
        self.load(doc);
        self.open = true;
        self.tab = 1;
        self.profile = profile;
        self.preview = true;
        let light = self.light.as_mut().unwrap();
        light.values.insert("IonAmbient".into(), "0.45".into());
        light
            .values
            .insert("DominatorAmbient".into(), "0.25".into());
        light.values.insert("IonBlue".into(), "0.7".into());
        light.values.insert("DominatorRed".into(), "0.6".into());
    }
    pub(crate) fn apply_lighting(&self, doc: &mut MapDocument) -> anyhow::Result<()> {
        self.light.as_ref().unwrap().apply(doc)
    }
    pub fn dirty(&self) -> bool {
        self.room_options != self.original_room_options
            || self.options != self.original
            || self.light != self.original_light
            || self.crates != self.original_crates
            || self.info != self.original_info
            || self.ui_layout != self.original_ui_layout
            || self.production != self.original_production
            || self.name != self.original_name
            || self.author != self.original_author
            || self.players != self.original_players
    }
    pub fn allow_leave(&mut self) -> bool {
        if self.layout_art_import.is_some() {
            self.message = tr!("正在导入图片…").into();
            return false;
        }
        if self.dirty() {
            self.open = true;
            self.message = tr!("请完成地图设置中的修改，或关闭窗口放弃未生效的修改。").into();
            false
        } else {
            true
        }
    }
    fn load(&mut self, doc: &MapDocument) {
        self.identity = Some((doc.id, doc.state_id));
        self.options = Some(Options::from_document(doc));
        self.room_options = Some(crate::room_options_ui::Draft::read(doc));
        self.original_room_options = self.room_options.clone();
        self.original = self.options.clone();
        self.light = Some(Draft::read(doc));
        self.original_light = self.light.clone();
        self.crates = Some(ra2_map_document::crate_settings::Draft::read(doc));
        self.original_crates = self.crates.clone();
        self.info = Some(ra2_map_document::map_information::Draft::read(doc));
        self.original_info = self.info.clone();
        self.ui_layout = Some(crate::map_ui_layout::Draft::read(doc));
        self.original_ui_layout = self.ui_layout.clone();
        self.layout_command = None;
        self.layout_confirm_leave = false;
        self.layout_edit_focus = None;
        self.layout_geometry_active = false;
        self.production = production_settings::read(doc);
        self.original_production = self.production.clone();
        self.name = Some(doc.ini_text("Basic", "Name"));
        self.original_name = self.name.clone();
        self.author = doc.ini_text("Basic", "Author");
        self.original_author = self.author.clone();
        self.players = ra2_map_document::player_starts::from_document(doc)
            .len()
            .clamp(2, 30) as u8;
        self.original_players = self.players;
        self.blocked.clear();
        self.worker = None;
        self.completion = Default::default();
        self.finish_close = None;
        self.light_editing = false;
        self.crates_editing = false;
        self.info_editing = false;
    }
    pub(crate) fn finish_edits(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edits_inner(ctx, editor, scene, false);
    }
    pub(crate) fn finish_for_save(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edits_inner(ctx, editor, scene, true);
    }
    fn finish_edits_inner(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        force: bool,
    ) {
        if self.layout_workspace_active() {
            if force && self.layout_art_import.is_none() {
                self.sync_ui_layout(editor, scene);
            }
            return;
        }
        if self.light_editing
            && self.tab == 1
            && self.light != self.original_light
            && self.options == self.original
            && self.crates == self.original_crates
            && self.info == self.original_info
            && self.author == self.original_author
            && self.name == self.original_name
            && self.players == self.original_players
            && !editor.stroking
            && (force
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            let result = (|| -> anyhow::Result<()> {
                let doc = editor
                    .doc
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!(tr!("没有地图")))?;
                anyhow::ensure!(
                    self.identity == Some((doc.id, doc.state_id)),
                    tr!("文档已变化，请关闭地图设置后重新编辑")
                );
                self.apply_lighting(doc)
            })();
            match result {
                Ok(()) => {
                    editor.commit(scene, "地图光照");
                    self.identity = editor.doc.as_ref().map(|doc| (doc.id, doc.state_id));
                    self.original_light = self.light.clone();
                    self.light_editing = false;
                    self.message = tr!("光照已自动生效，可撤销。").into();
                }
                Err(error) => {
                    self.message = tr!("尚未生效：{error}", error = format!("{:#}", error))
                }
            }
        }
        if self.crates_editing
            && self.tab == 2
            && self.crates != self.original_crates
            && self.options == self.original
            && self.light == self.original_light
            && self.info == self.original_info
            && self.author == self.original_author
            && self.name == self.original_name
            && self.players == self.original_players
            && !editor.stroking
            && (force
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            let result = (|| -> anyhow::Result<()> {
                let doc = editor
                    .doc
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!(tr!("没有地图")))?;
                anyhow::ensure!(
                    self.identity == Some((doc.id, doc.state_id)),
                    tr!("文档已变化，请关闭地图设置后重新编辑")
                );
                self.crates.as_ref().unwrap().apply(doc)
            })();
            match result {
                Ok(()) => {
                    editor.commit(scene, "箱子设置");
                    self.identity = editor.doc.as_ref().map(|doc| (doc.id, doc.state_id));
                    // Read back normalized values and removed overrides.
                    self.crates = editor
                        .doc
                        .as_ref()
                        .map(ra2_map_document::crate_settings::Draft::read);
                    self.original_crates = self.crates.clone();
                    self.crates_editing = false;
                    self.message = tr!("箱子设置已自动生效，可撤销。").into();
                }
                Err(error) => {
                    self.message = tr!("尚未生效：{error}", error = format!("{:#}", error))
                }
            }
        }
        if self.info_editing
            && self.tab == 3
            && (self.name != self.original_name
                || self.players != self.original_players
                || self.author != self.original_author
                || self.info != self.original_info)
            && self.options == self.original
            && self.light == self.original_light
            && self.crates == self.original_crates
            && !editor.stroking
            && (force
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            let result = (|| -> anyhow::Result<()> {
                let doc = editor
                    .doc
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!(tr!("没有地图")))?;
                anyhow::ensure!(
                    self.identity == Some((doc.id, doc.state_id)),
                    tr!("文档已变化，请关闭地图设置后重新编辑")
                );
                doc.atomic(|doc| {
                    if self.name != self.original_name {
                        map_settings::rename(doc, self.name.as_deref().unwrap())?;
                    }
                    if self.author != self.original_author {
                        map_settings::set_author(doc, &self.author)?;
                    }
                    if self.players != self.original_players {
                        ra2_map_document::player_starts::set_count(doc, self.players)?;
                    }
                    self.info.as_ref().unwrap().apply(doc)?;
                    Ok(())
                })
            })();
            match result {
                Ok(()) => {
                    editor.commit(scene, "修改地图信息");
                    let doc = editor.doc.as_ref().unwrap();
                    self.identity = Some((doc.id, doc.state_id));
                    self.name = Some(doc.ini_text("Basic", "Name"));
                    self.original_name = self.name.clone();
                    self.author = doc.ini_text("Basic", "Author");
                    self.original_author = self.author.clone();
                    self.original_players = self.players;
                    self.info = Some(ra2_map_document::map_information::Draft::read(doc));
                    self.original_info = self.info.clone();
                    self.info_editing = false;
                    self.message = tr!("地图信息已自动生效，可撤销。").into();
                }
                Err(error) => {
                    self.message = tr!("尚未生效：{error}", error = format!("{:#}", error))
                }
            }
        }
        self.completion.observe(ctx);
    }
    pub fn preview_snapshot(&self, doc: &MapDocument) -> anyhow::Result<(Snapshot, Profile)> {
        if self.open
            && self.tab == 1
            && self.preview
            && let Some(light) = &self.light
        {
            Ok((light.snapshot(doc)?, self.profile))
        } else {
            Ok((doc.snapshot(), Profile::Normal))
        }
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        scene_pending: bool,
    ) {
        // Map-owned UI is edited in the main workspace, not in this settings
        // dialog. `show_layout_workspace` is rendered by the central panel.
        if !self.open || self.tab == 7 {
            return;
        }
        let Some(doc) = editor.doc.as_ref() else {
            return;
        };
        if self.identity.is_none_or(|(id, _)| id != doc.id)
            || (self.identity != Some((doc.id, doc.state_id)) && !self.dirty())
        {
            self.load(doc);
        }
        let state_before = doc.state_id;
        let finish_close = self.finish_close.take();
        if let Some(field) = finish_close {
            ctx.memory_mut(|memory| memory.surrender_focus(field));
        } else {
            self.finish_edits(ctx, editor, scene);
        }
        let doc = editor.doc.as_ref().unwrap();
        let scene_pending = scene_pending || doc.state_id != state_before;
        let light_before = self.light.clone();
        let crates_before = self.crates.clone();
        let name_before = self.name.clone();
        let author_before = self.author.clone();
        let players_before = self.players;
        let info_before = self.info.clone();
        let mut requested_tab = self.tab;
        let mut open = true;
        let mut apply_map = false;
        let mut apply_production = false;
        let mut apply_room_options = false;
        let mut changed = false;
        let mut undo = false;
        let mut redo = false;
        let window = crate::ui_theme::window(ctx,tr!("地图设置"),"map-properties",egui::vec2(750.,690.)).max_height(690.).open(&mut open).show(ctx,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.add_enabled_ui(!self.dirty() && finish_close.is_none(), |ui| {
                    for (tab, label) in [
                        (3, tr!("地图信息")),
                        (0, tr!("尺寸与可玩区域")),
                        (1, tr!("光照")),
                        (2, tr!("箱子设置")),
                        (4, tr!("生产限制")),
                        (5, tr!("房间初始值")),
                        (6, tr!("房间锁定值")),
                    ] {
                        if ui.add(crate::ui_theme::tab(label, requested_tab == tab)).clicked() {
                            requested_tab = tab;
                        }
                    }
                });
                if self.dirty(){
                    crate::ui_theme::badge(ui,match self.tab{1=>tr!("光照输入待完成"),2=>tr!("箱子设置输入待完成"),3=>tr!("地图信息输入待完成"),4=>tr!("有未应用的生产限制"),5|6=>tr!("房间选项有未应用的修改"),_=>tr!("有未应用尺寸设置")},egui::Color32::YELLOW);
                }
            });
            ui.add_space(8.0);
            // Finish the focused field while its page is still visible.
            if requested_tab != self.tab
                && ctx.text_edit_focused()
                && let Some(field) = ctx.memory(|memory| memory.focused())
                && ctx.read_response(field).is_some_and(|response| response.layer_id == ui.layer_id())
            {
                ctx.memory_mut(|memory| memory.surrender_focus(field));
            }
            egui::ScrollArea::vertical().max_height((ui.available_height()-100.).max(140.)).show(ui,|ui|{
                if self.tab <= 4 {
                    let (title, description, badge) = match self.tab {
                        0 => (tr!("尺寸与可玩区域"), tr!("当前尺寸：{arg0} × {arg1}；宽＋高 ≤ {MAX_MAP_SPAN}。", arg0 = doc.base.header.width, arg1 = doc.base.header.height, MAX_MAP_SPAN = MAX_MAP_SPAN), None),
                        1 => (tr!("光照"), tr!("光照参数结束输入后自动生效。关闭面板恢复普通光照预览，保存与发布使用当前参数。空值使用引擎默认值。").to_owned(), Some((tr!("自动生效"), crate::ui_theme::GREEN))),
                        2 => (tr!("箱子设置"), tr!("控制本张地图的箱子数量与刷新。结束输入后自动生效；保存地图后保留设置。").to_owned(), Some((tr!("自动生效"), crate::ui_theme::GREEN))),
                        3 => (tr!("地图信息"), tr!("结束输入后自动生效。选择“使用默认值”会删除对应覆盖。").to_owned(), Some((tr!("自动生效"), crate::ui_theme::GREEN))),
                        _ => (tr!("生产限制"), tr!("空军包括飞机、飞行步兵和飞行载具。海军按 Naval 标记识别。预置和任务直接生成的对象仍可使用。").to_owned(), None),
                    };
                    crate::ui_theme::page_header(ui, title, &description, badge);
                    ui.add_space(10.0);
                }
                if self.tab==0 {
                    let options=self.options.as_mut().unwrap();
                    crate::ui_theme::section_frame().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        crate::ui_theme::section(ui, tr!("地图几何"), "");
                        ui.add_space(8.0);
                        ui.add_enabled_ui(self.worker.is_none(), |ui| {
                            egui::Grid::new("map-dimensions").num_columns(2).spacing([18.0, 10.0]).show(ui,|ui|{
                                let previous_size = [options.width, options.height];
                                let mut margins = local_margins(previous_size, options.local);
                                for (name,value) in [(tr!("新宽度"),&mut options.width),(tr!("新高度"),&mut options.height)]{ui.label(name);changed|=crate::form_edit::number(ui,egui::DragValue::new(value).range(MIN_MAP_DIMENSION..=MAX_MAP_DIMENSION),name).changed();ui.end_row();}
                                ui.label(tr!("原图移动"))
                                    .on_hover_text(tr!("按投影地图格数移动。负数向左或向上。"));
                                ui.horizontal(|ui| {
                                    let limit = i32::from(MAX_MAP_SPAN);
                                    let names = [tr!("原图向右移动"), tr!("原图向下移动")];
                                    for (value, name) in options.offset.iter_mut().zip(names) {
                                        changed |= crate::form_edit::number(
                                            ui,
                                            egui::DragValue::new(value).range(-limit..=limit),
                                            name,
                                        )
                                        .changed();
                                    }
                                    let hint = tr!("单位为格，负数向左或向上。如 (5, -3) 表示右移 5 格、上移 3 格。");
                                    ui.add_sized(
                                        [ui.available_width(), ui.spacing().interact_size.y],
                                        egui::Label::new(
                                            egui::RichText::new(hint)
                                                .small()
                                                .color(crate::ui_theme::MUTED),
                                        )
                                        .truncate(),
                                    )
                                    .on_hover_text(hint);
                                });
                                ui.end_row();
                                ui.label(tr!("扩展区域清地高度"));changed|=crate::form_edit::number(ui,egui::DragValue::new(&mut options.fill_level).range(0..=127),tr!("扩展区域清地高度")).changed();ui.end_row();
                                let map_size = [options.width, options.height];
                                ui.label(tr!("可玩区域（左、上、右、下）"))
                                    .on_hover_text(tr!("可玩区域距地图四边的距离"));
                                let mut local_changed = false;
                                ui.horizontal_wrapped(|ui| {
                                    let names = [
                                        tr!("可玩区域左侧"),
                                        tr!("可玩区域顶部"),
                                        tr!("可玩区域右侧"),
                                        tr!("可玩区域底部"),
                                    ];
                                    for (value, name) in margins.iter_mut().zip(names) {
                                        local_changed |= crate::form_edit::number(
                                            ui,
                                            egui::DragValue::new(value)
                                                .range(0..=MAX_MAP_DIMENSION)
                                                .clamp_existing_to_range(false),
                                            name,
                                        )
                                        .changed();
                                    }
                                });
                                if local_changed || map_size != previous_size {
                                    options.local = local_from_margins(map_size, margins);
                                    changed = true;
                                }
                                ui.end_row();
                            });
                            ui.horizontal_wrapped(|ui|{
                                if ui.button(tr!("可玩区域铺满有效边距")).clicked(){options.local=[2,4,i32::from(options.width)-4,i32::from(options.height)-10];changed=true;}
                                if ui.button(tr!("居中放置原图")).clicked(){options.offset=[(i32::from(options.width)-doc.base.header.width as i32)/2,(i32::from(options.height)-doc.base.header.height as i32)/2];changed=true;}
                            });
                            changed|=ui.checkbox(&mut options.delete_outside,tr!("应用时删除可移除的越界内容")).changed();
                        });
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(egui::RichText::new(tr!("裁切可删除越界对象、覆盖物、格子标签、基地节点和整条隧道。越界航点、桥梁、脚本目的格和任务可视矩形须先调整；共享标签保留。建筑按当前美术配置中的占地检查。")).small().color(crate::ui_theme::MUTED)).wrap());
                        if let Err(error) = options.validate() {
                            ui.add_space(6.0);
                            ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
                        }
                    });
                    if !changed && !self.blocked.is_empty() {
                        ui.add_space(10.0);
                        crate::ui_theme::section_frame().show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            crate::ui_theme::section(ui, tr!("迁移检查"), &tr!("{count} 项", count = self.blocked.len()));
                            ui.add_space(8.0);
                            ui.label(tr!("有 {count} 项越界内容阻止应用。", count = self.blocked.len()));
                            for affected in self.blocked.iter().take(100) {
                                let (color, hint) = if affected.blocking {
                                    (egui::Color32::LIGHT_RED, tr!("请先调整"))
                                } else {
                                    (egui::Color32::YELLOW, tr!("可勾选删除"))
                                };
                                ui.colored_label(color, format!("{} {:?} · {}", affected.source, affected.cell, hint));
                            }
                        });
                    }
                }else if self.tab==1{
                    crate::ui_theme::section_frame().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        crate::ui_theme::section(ui, tr!("光照配置"), "");
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui|{
                            for p in Profile::ALL {
                                if ui.add(crate::ui_theme::tab(crate::i18n::text(p.label()), self.profile == p)).clicked() {
                                    self.profile = p;
                                    changed = true;
                                }
                            }
                            changed|=ui.checkbox(&mut self.preview,tr!("在画布实时预览")).changed();
                        });
                    });
                    ui.add_space(10.0);
                    crate::ui_theme::section_frame().show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        crate::ui_theme::section(ui, tr!("光照参数"), crate::i18n::text(self.profile.label()));
                        ui.add_space(8.0);
                        let light=self.light.as_mut().unwrap();
                        egui::Grid::new("lighting-components").num_columns(2).spacing([18.0, 10.0]).show(ui,|ui|{
                            for component in COMPONENTS{let key=format!("{}{component}",self.profile.prefix());let label=crate::labels::field(&key);ui.label(label).on_hover_text(&key);changed|=ui.text_edit_singleline(light.values.get_mut(&key).unwrap()).accessible_name(label).changed();ui.end_row();}
                            for key in ["DominatorAmbientChangeRate","NukeAmbientChangeRate"]{let label=crate::labels::field(key);ui.label(label).on_hover_text(key);changed|=ui.text_edit_singleline(light.values.get_mut(key).unwrap()).accessible_name(label).changed();ui.end_row();}
                        });
                        ui.add_space(10.0);
                        ui.add(egui::Label::new(egui::RichText::new(tr!("环境亮度与红绿蓝分量按 1%=1 单位量化；地面与每层高度亮度补偿按 0.001 量化。心灵控制器顶部层高使用原生核爆参数（每层补偿 0.1）。过渡间隔只编辑，不模拟动态淡入淡出。")).small().color(crate::ui_theme::MUTED)).wrap());
                        if let Ok(p)=light.effective(doc,self.profile){ui.add(egui::Label::new(egui::RichText::new(tr!("实际量化：环境亮度 {arg0}%，红绿蓝 {arg1}%，地面补偿 {arg2} / 每层补偿 {arg3}（千分单位）", arg0 = p.units.ambient_percent, arg1 = format!("{:?}", [p.units.red_percent,p.units.green_percent,p.units.blue_percent]), arg2 = p.units.ground_units, arg3 = p.units.level_units)).small().color(crate::ui_theme::BLUE)).wrap());}
                        if let Err(e)=light.validate(){ui.colored_label(egui::Color32::LIGHT_RED,e.to_string());}
                        ui.add_space(8.0);
                        crate::ui_theme::right_to_left(ui, |ui| {
                            if ui.button(tr!("所选配置使用引擎默认")).clicked(){for c in COMPONENTS{light.values.insert(format!("{}{c}",self.profile.prefix()),String::new());}changed=true;}
                        });
                    });
                }else if self.tab==3{
                    crate::map_information_ui::show(ui,self.info.as_mut().unwrap(),self.original_info.as_ref().unwrap(),doc,scene,
                        crate::map_information_ui::IdentityFields { name:self.name.as_mut().unwrap(),author:&mut self.author,players:&mut self.players });
                }else if self.tab==5 || self.tab==6 {
                    changed |= crate::room_options_ui::show(ui,self.room_options.as_mut().unwrap(),self.tab==6);
                }else if self.tab==4 {
                    production_fields(
                        ui, &mut self.production, &self.original_production, doc,
                        scene.catalog.production_inventory.as_deref(), editor.stroking || scene_pending,
                    );
                }else{
                    crate_fields(ui,self.crates.as_mut().unwrap());
                }
            });
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                undo=ui.add_enabled(!self.dirty(),egui::Button::new(tr!("撤销"))).clicked();
                redo=ui.add_enabled(!self.dirty(),egui::Button::new(tr!("取消撤销"))).clicked();
                if matches!(self.tab, 0 | 4 | 5 | 6) {
                    crate::ui_theme::right_to_left(ui, |ui| {
                        match self.tab {
                            0 => {
                                apply_map = ui
                                    .add_enabled(self.worker.is_none(), crate::ui_theme::primary(tr!("应用地图设置")))
                                    .clicked();
                                if self.worker.is_some() {
                                    ui.spinner();
                                }
                            }
                            4 => {
                                let inventory = scene.catalog.production_inventory.as_deref();
                                let available = inventory.is_some_and(|types| !types.is_empty());
                                let blocked = editor.stroking || scene_pending;
                                let outdated = !blocked
                                    && self.production == self.original_production
                                    && inventory.is_some_and(|types| production_settings::needs_apply(doc, &self.production, types));
                                let enabled = !blocked
                                    && (self.production != self.original_production || outdated)
                                    && (available || self.production.is_empty());
                                let button = if enabled {
                                    crate::ui_theme::primary(tr!("应用生产限制"))
                                } else {
                                    egui::Button::new(tr!("应用生产限制")).min_size(egui::vec2(90.0, 30.0))
                                };
                                apply_production = ui.add_enabled(enabled, button).clicked();
                            }
                            _ => {
                                apply_room_options = ui
                                    .add(crate::ui_theme::primary(tr!("应用房间选项")))
                                    .clicked();
                            }
                        }
                    });
                }
            });
            ui.label(&self.message);
        });
        if changed {
            if self.tab == 0 && self.worker.is_none() {
                self.blocked.clear();
                self.message.clear();
            }
            if self.tab == 1 {
                self.due = Some(Instant::now());
            }
        }
        if undo || redo {
            editor.history(redo, scene);
            self.load(editor.doc.as_ref().unwrap());
        }
        if self.light != light_before {
            self.light_editing = true;
        }
        if self.crates != crates_before {
            self.crates_editing = true;
        }
        if self.name != name_before
            || self.players != players_before
            || self.author != author_before
            || self.info != info_before
        {
            self.info_editing = true;
        }
        if apply_room_options && self.room_options != self.original_room_options {
            let doc = editor.doc.as_mut().unwrap();
            if self.identity != Some((doc.id, doc.state_id)) {
                self.message = tr!("文档已变化，请关闭地图设置后重新编辑").into();
            } else {
                match self.room_options.as_ref().unwrap().apply(doc) {
                    Ok(()) => {
                        editor.commit(scene, "房间选项");
                        self.load(editor.doc.as_ref().unwrap());
                        self.message = tr!("已应用房间选项。").into();
                    }
                    Err(error) => {
                        self.message = tr!("尚未生效：{error}", error = format!("{error:#}"))
                    }
                }
            }
        }
        if apply_production {
            self.apply_production(editor, scene);
        }
        // An accessibility click can close the window without blurring the field.
        // Draw the numeric editor once more after surrendering focus so it can publish its value.
        if !open
            && finish_close.is_none()
            && self.tab == 3
            && ctx.text_edit_focused()
            && let Some(field) = ctx.memory(|memory| memory.focused())
            && let Some(window) = window
            && ctx
                .read_response(field)
                .is_some_and(|response| response.layer_id == window.response.layer_id)
        {
            self.finish_close = Some(field);
            ctx.request_repaint();
            return;
        }
        let closing = !open || finish_close.is_some();
        let switching_tabs = requested_tab != self.tab;
        self.finish_edits_inner(ctx, editor, scene, closing || switching_tabs);
        if closing {
            self.load(editor.doc.as_ref().unwrap());
            self.message.clear();
            self.open = false;
            self.due = None;
            editor.refresh = true;
            return;
        }
        if apply_map && self.options != self.original {
            self.start_apply(ctx, editor.doc.as_ref().unwrap(), scene);
        } else {
            self.poll_apply(ctx, editor, scene);
        }
        if switching_tabs && !self.dirty() {
            if self.tab == 1 || requested_tab == 1 {
                self.due = Some(Instant::now());
            }
            self.tab = requested_tab;
            if self.tab == 0 && self.worker.is_none() {
                self.blocked.clear();
                self.message.clear();
            }
            ctx.request_repaint();
        }
        if let Some(start) = self.due {
            if start.elapsed() >= Duration::from_millis(250) {
                if self.preview_snapshot(editor.doc.as_ref().unwrap()).is_ok() {
                    editor.refresh = true;
                }
                self.due = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
    }

    pub(crate) fn layout_workspace_active(&self) -> bool {
        self.open && self.tab == 7
    }

    pub(crate) fn enter_layout_workspace(&mut self, doc: &MapDocument) {
        if !self.open || self.tab != 7 || self.ui_layout.is_none() {
            self.load(doc);
        }
        self.open = true;
        self.tab = 7;
        self.message.clear();
    }

    pub(crate) fn leave_layout_workspace(&mut self) {
        self.ui_layout = self.original_ui_layout.clone();
        self.layout_command = None;
        self.layout_confirm_leave = false;
        self.layout_edit_focus = None;
        self.layout_geometry_active = false;
        self.open = false;
        self.message.clear();
    }

    pub(crate) fn show_layout_components(&mut self, ui: &mut egui::Ui) {
        if !self.layout_workspace_active() {
            return;
        }
        if self
            .ui_layout
            .as_mut()
            .is_some_and(|draft| crate::map_ui_layout::show_components(ui, draft))
        {
            self.message.clear();
        }
    }

    pub(crate) fn show_layout_properties(
        &mut self,
        ui: &mut egui::Ui,
        resources: Option<&ra2_map_assets::mission_resources::MissionResources>,
    ) {
        if !self.layout_workspace_active() {
            return;
        }
        if self
            .ui_layout
            .as_mut()
            .is_some_and(|draft| crate::map_ui_layout::show_properties(ui, draft, resources))
        {
            if self.layout_edit_focus.is_none() && ui.ctx().text_edit_focused() {
                self.layout_edit_focus = ui.ctx().memory(|memory| memory.focused());
            }
            self.message.clear();
        }
    }

    /// Workspace-wide actions are drawn before the side panels, so the artboard
    /// retains its space and the controls never compete with inspector widths.
    pub(crate) fn show_layout_toolbar(&mut self, ui: &mut egui::Ui, editor: &Editor) {
        if !self.layout_workspace_active() {
            return;
        }
        let Some(doc) = editor.doc.as_ref() else {
            return;
        };
        if self.identity.is_none_or(|(id, _)| id != doc.id)
            || (self.identity != Some((doc.id, doc.state_id)) && !self.dirty())
        {
            self.load(doc);
        }
        crate::map_ui_layout::art_import::publish(
            ui.ctx(),
            doc.id,
            editor.target.as_deref(),
            self.layout_art_import.is_some(),
        );
        crate::map_ui_layout::begin_session(ui.ctx(), doc.id);
        crate::map_ui_layout::reconcile_selection(ui.ctx(), self.ui_layout.as_ref().unwrap());
        let import_busy = self.layout_art_import.is_some();
        if import_busy {
            ui.disable();
        }
        let dirty = self.ui_layout != self.original_ui_layout;
        let error = self
            .ui_layout
            .as_ref()
            .and_then(|draft| draft.validate().err())
            .map(|error| format!("{error:#}"));
        let mut command = None;
        ui.horizontal(|ui| {
            if ui.button(tr!("返回地图")).clicked() {
                command = Some(LayoutCommand::Leave);
            }
            ui.separator();
            ui.label(egui::RichText::new(tr!("地图界面编辑")).size(15.).strong());
            let (status, color) = if error.is_some() {
                (tr!("检查属性"), egui::Color32::from_rgb(235, 145, 113))
            } else if dirty {
                (tr!("编辑中"), crate::ui_theme::ACCENT)
            } else if doc.dirty() {
                (tr!("未保存"), crate::ui_theme::ACCENT)
            } else {
                (tr!("已保存"), crate::ui_theme::MUTED)
            };
            let status = ui.label(egui::RichText::new(status).size(11.).color(color));
            if let Some(error) = error.as_ref() {
                status.on_hover_text(error);
            } else if !self.message.is_empty() {
                status.on_hover_text(&self.message);
            }
            crate::ui_theme::right_to_left(ui, |ui| {
                if ui
                    .add_enabled_ui(error.is_none() && !editor.stroking, |ui| {
                        crate::ui_theme::button(
                            ui,
                            crate::ui_theme::Icon::Play,
                            tr!("试玩"),
                            76.,
                            false,
                        )
                    })
                    .inner
                    .on_hover_text(tr!("试玩配置…"))
                    .clicked()
                {
                    command = Some(LayoutCommand::Playtest);
                }
                if ui
                    .add_enabled_ui(error.is_none() && !editor.stroking, |ui| {
                        crate::ui_theme::button(ui, crate::ui_theme::Icon::Save, "", 32., false)
                    })
                    .inner
                    .accessible_name(tr!("保存地图"))
                    .on_hover_text(tr!("保存地图 · Ctrl+S"))
                    .clicked()
                {
                    command = Some(LayoutCommand::Save(false));
                }
                if ui
                    .add_enabled_ui(!dirty && doc.redo_name().is_some(), |ui| {
                        crate::ui_theme::button(ui, crate::ui_theme::Icon::Redo, "", 32., false)
                    })
                    .inner
                    .accessible_name(tr!("重做"))
                    .on_hover_text(tr!("重做 · Ctrl+Y"))
                    .clicked()
                {
                    command = Some(LayoutCommand::Redo);
                }
                if ui
                    .add_enabled_ui(dirty || doc.undo_name().is_some(), |ui| {
                        crate::ui_theme::button(ui, crate::ui_theme::Icon::Undo, "", 32., false)
                    })
                    .inner
                    .accessible_name(tr!("撤销"))
                    .on_hover_text(tr!("撤销 · Ctrl+Z"))
                    .clicked()
                {
                    command = Some(LayoutCommand::Undo);
                }
            });
        });
        // Detailed validation belongs in the property inspector. Keep the
        // workspace toolbar single-line, including while a draft is invalid.
        if command.is_none() && !import_busy && !self.layout_confirm_leave {
            if let Some(as_new) = crate::form_edit::take_save_shortcut(ui.ctx()) {
                command = Some(LayoutCommand::Save(as_new));
            }
        }
        if let Some(command) = command {
            // Inspector inputs still need this frame's final Text/IME events.
            self.layout_command = Some(command);
        }
    }

    /// The canvas and inspector mutate one draft; commands run after those edits
    /// have published, preserving one history transaction for each user action.
    /// Returns whether the shared playtest setup should open for the current map.
    pub(crate) fn show_layout_workspace(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) -> bool {
        if !self.layout_workspace_active() {
            return false;
        }
        let Some(doc) = editor.doc.as_ref() else {
            return false;
        };
        if self.identity.is_none_or(|(id, _)| id != doc.id)
            || (self.identity != Some((doc.id, doc.state_id)) && !self.dirty())
        {
            self.load(doc);
        }
        self.poll_layout_art_import(ctx, editor, scene);
        let import_busy = self.layout_art_import.is_some();
        let keyboard = !import_busy
            && !ctx.text_edit_focused()
            && !ctx.input(|input| input.pointer.any_down())
            && !self.layout_confirm_leave
            && !crate::form_edit::popup_open(ctx);
        if keyboard && !crate::map_ui_layout::modal_open(ctx) && self.layout_command.is_none() {
            // consume_key permits extra Shift, so match the specific shortcut first.
            if ctx.input_mut(|input| {
                input.consume_key(
                    egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
                    egui::Key::Z,
                ) || input.consume_key(egui::Modifiers::COMMAND, egui::Key::Y)
            }) {
                self.layout_command = Some(LayoutCommand::Redo);
            } else if ctx
                .input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::Z))
            {
                self.layout_command = Some(LayoutCommand::Undo);
            } else if ctx
                .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.layout_command = Some(LayoutCommand::Leave);
            }
        }
        // Complete a field before the canvas begins another gesture. Do not
        // flush a geometry release here: its final pointer delta paints below.
        let field_finished = self.layout_edit_focus.is_some_and(|focused| {
            ctx.memory(|memory| memory.focused()) != Some(focused)
                || ctx.read_response(focused).is_some_and(|response| {
                    ctx.input(|input| {
                        input.pointer.any_pressed()
                            && input
                                .pointer
                                .interact_pos()
                                .is_some_and(|pos| !response.rect.contains(pos))
                    })
                })
        });
        if field_finished
            && !import_busy
            && self.layout_command.is_none()
            && !self.layout_geometry_active
            && !crate::form_edit::popup_open(ctx)
        {
            if let Some(focused) = self.layout_edit_focus {
                ctx.memory_mut(|memory| memory.surrender_focus(focused));
            }
            self.sync_ui_layout(editor, scene);
            self.layout_edit_focus = None;
        }
        let gesture_active = crate::map_ui_layout::show_preview(
            ui,
            self.ui_layout.as_mut().unwrap(),
            Some(&scene.mission_resources),
        );
        self.layout_geometry_active = gesture_active;
        let mut playtest = false;
        // A file chooser may enqueue an import after the toolbar was drawn.
        // Do not execute a queued Save As/leave/undo against that in-flight job.
        let command = self.layout_command.take().filter(|_| !import_busy);
        if let Some(command) = command {
            if let Some(focused) = ctx.memory(|memory| memory.focused()) {
                ctx.memory_mut(|memory| memory.surrender_focus(focused));
            }
            match command {
                LayoutCommand::Save(as_new) => {
                    if self.sync_ui_layout(editor, scene) {
                        editor.save_requested = Some(as_new);
                    }
                }
                LayoutCommand::Playtest => {
                    playtest = self.sync_ui_layout(editor, scene);
                }
                LayoutCommand::Redo => {
                    // A new edit invalidates redo. Never commit a draft merely
                    // to attempt a redo whose stack that commit would erase.
                    if self.ui_layout == self.original_ui_layout {
                        let previous = self.ui_layout.clone().unwrap();
                        editor.history(true, scene);
                        self.load(editor.doc.as_ref().unwrap());
                        crate::map_ui_layout::restore_selection(
                            ctx,
                            &previous,
                            self.ui_layout.as_ref().unwrap(),
                        );
                    }
                }
                LayoutCommand::Undo => {
                    if self.sync_ui_layout(editor, scene) {
                        let previous = self.ui_layout.clone().unwrap();
                        editor.history(false, scene);
                        self.load(editor.doc.as_ref().unwrap());
                        crate::map_ui_layout::restore_selection(
                            ctx,
                            &previous,
                            self.ui_layout.as_ref().unwrap(),
                        );
                    } else {
                        // Invalid, unfinished input has not reached map history.
                        self.ui_layout = self.original_ui_layout.clone();
                        self.message.clear();
                    }
                }
                LayoutCommand::Leave => {
                    if self.sync_ui_layout(editor, scene) {
                        self.leave_layout_workspace();
                    } else {
                        self.layout_confirm_leave = true;
                    }
                }
            }
            ctx.request_repaint();
        } else if !import_busy
            && !self.layout_confirm_leave
            && !gesture_active
            && !ctx.input(|input| input.pointer.any_down())
            && !ctx.text_edit_focused()
            && !crate::form_edit::popup_open(ctx)
        {
            self.sync_ui_layout(editor, scene);
        }
        if self.layout_confirm_leave {
            let mut discard = false;
            let mut cancel = false;
            crate::ui_theme::modal(ctx, "map-interface-confirm-leave", |ui| {
                ui.set_width(350.0_f32.min(ctx.content_rect().width() - 60.));
                ui.heading(tr!("属性尚未填写完整"));
                ui.add_space(6.);
                ui.label(&self.message);
                ui.add_space(12.);
                ui.horizontal(|ui| {
                    discard = ui.button(tr!("放弃未完成的输入")).clicked();
                    cancel = ui.button(tr!("继续编辑")).clicked();
                });
            });
            cancel |=
                ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            if discard {
                self.leave_layout_workspace();
            } else if cancel {
                self.layout_confirm_leave = false;
            }
        }
        crate::map_ui_layout::art_import::feedback(ctx, import_busy);
        playtest
    }

    pub(crate) fn take_layout_art_resources(&mut self) -> Option<std::path::PathBuf> {
        self.layout_art_resources.take()
    }

    fn poll_layout_art_import(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        use crate::map_ui_layout::art_import;
        if let Some(request) = art_import::take_request(ctx) {
            if self.layout_art_import.is_none()
                && editor
                    .doc
                    .as_ref()
                    .is_some_and(|doc| doc.id == request.document)
                && editor.target.as_ref() == Some(&request.map)
            {
                let reserved = scene
                    .mission_resources
                    .choices
                    .get("UiArt")
                    .into_iter()
                    .flatten()
                    .map(|(name, _)| name.clone())
                    .collect();
                match art_import::Pending::start(request, reserved, ctx.clone()) {
                    Ok(job) => self.layout_art_import = Some(job),
                    Err(error) => art_import::error(ctx, format!("{error:#}")),
                }
            }
        }
        let Some(result) = self.layout_art_import.as_ref().and_then(|job| job.poll()) else {
            return;
        };
        let job = self.layout_art_import.take().unwrap();
        // A worker finishing after a document switch or Save As must never
        // replace an unrelated component's Art or its resource identity.
        if !editor
            .doc
            .as_ref()
            .is_some_and(|doc| doc.id == job.request.document)
            || editor.target.as_ref() != Some(&job.request.map)
        {
            return;
        }
        match result {
            Ok(image) => {
                self.layout_art_resources = Some(image.folder);
                if art_import::apply(self.ui_layout.as_mut().unwrap(), &job.request, &image.name) {
                    self.sync_ui_layout(editor, scene);
                }
                let message = if image.partial_alpha {
                    tr!("已导入 {name}（半透明已转为二值透明）", name = image.name)
                } else {
                    tr!("已导入 {name}", name = image.name)
                };
                editor.status = message.clone();
                self.message = message;
            }
            Err(error) => art_import::error(ctx, format!("{error:#}")),
        }
    }

    /// Publish one completed edit to the same history as all other map edits.
    /// Pointer gestures and focused fields stay in the live draft until done.
    fn sync_ui_layout(&mut self, editor: &mut Editor, scene: &MapScene) -> bool {
        if self.ui_layout == self.original_ui_layout {
            return true;
        }
        let Some(doc) = editor.doc.as_mut() else {
            return false;
        };
        if self.identity != Some((doc.id, doc.state_id)) {
            self.message = tr!("文档已变化，请关闭地图设置后重新编辑").into();
            return false;
        }
        match self
            .ui_layout
            .as_ref()
            .unwrap()
            .apply(self.original_ui_layout.as_ref().unwrap(), doc)
        {
            Ok(()) => {
                editor.commit(scene, "地图界面布局");
                // Re-read source names after renames; the next edit must address
                // the section that now exists, not its pre-rename name.
                self.load(editor.doc.as_ref().unwrap());
                true
            }
            Err(error) => {
                self.message = format!("{error:#}");
                false
            }
        }
    }

    fn apply_production(&mut self, editor: &mut Editor, scene: &MapScene) {
        let doc = editor.doc.as_mut().unwrap();
        if self.identity != Some((doc.id, doc.state_id)) {
            self.message = tr!("文档已变化，请关闭地图设置后重新编辑").into();
            return;
        }
        match production_settings::apply(
            doc,
            &self.production,
            scene.catalog.production_inventory.as_deref(),
        ) {
            Ok(count) => {
                editor.commit(scene, "生产限制");
                self.load(editor.doc.as_ref().unwrap());
                self.message = tr!("已应用生产限制，涉及 {count} 种类型。", count = count);
            }
            Err(error) => {
                self.message = tr!("尚未生效：{error}", error = format!("{error:#}"));
            }
        }
    }

    fn start_apply(&mut self, ctx: &egui::Context, doc: &MapDocument, scene: &MapScene) {
        let footprints = footprints(scene, doc);
        let mut scratch = doc.fork();
        scratch.id = doc.id;
        scratch.state_id = doc.state_id;
        let options = self.options.clone().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        self.worker = Some(rx);
        self.blocked.clear();
        self.message = tr!("正在后台检查迁移…").into();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(map_settings::plan(&scratch, options, &footprints));
            ctx.request_repaint();
        });
    }

    fn poll_apply(&mut self, ctx: &egui::Context, editor: &mut Editor, scene: &MapScene) {
        let Some(worker) = &self.worker else {
            return;
        };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.worker = None;
                self.message = tr!("迁移检查线程意外结束。").into();
                ctx.request_repaint();
                return;
            }
        };
        self.worker = None;
        ctx.request_repaint();
        match result {
            Ok(plan) if Some(&plan.options) != self.options.as_ref() => {
                self.message = tr!("设置已改变，请重新应用。").into();
            }
            Ok(plan) if !plan.can_apply() => {
                self.blocked = plan
                    .summary
                    .affected
                    .into_iter()
                    .filter(|item| item.blocking || !plan.options.delete_outside)
                    .collect();
                self.message.clear();
            }
            Ok(plan) => match plan.apply(editor.doc.as_mut().unwrap()) {
                Ok(did_change) => {
                    if did_change {
                        editor.structural_changed(scene);
                    }
                    self.load(editor.doc.as_ref().unwrap());
                    self.message = if did_change {
                        tr!("已应用地图设置。").into()
                    } else {
                        String::new()
                    };
                }
                Err(error) => self.message = format!("{error:#}"),
            },
            Err(error) => self.message = format!("{error:#}"),
        }
    }
}
fn crate_fields(ui: &mut egui::Ui, draft: &mut ra2_map_document::crate_settings::Draft) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(tr!(
                "留空表示继承游戏或 Mod 规则，字段提示中的原版参考值仅供参考。"
            ))
            .color(crate::ui_theme::MUTED),
        )
        .wrap(),
    );
    ui.add_space(8.);
    crate::ui_theme::section_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        crate::ui_theme::section(
            ui,
            tr!("随机箱子"),
            &tr!("{count} 项", count = ra2_map_document::crate_settings::FIELDS.len()),
        );
        ui.add_space(8.);
        egui::Grid::new("crate-settings")
            .num_columns(2)
            .spacing([18., 10.])
            .show(ui, |ui| {
                for field in &ra2_map_document::crate_settings::FIELDS {
                    ui.label(crate::i18n::text(field.label))
                        .on_hover_text(format!(
                            "[CrateRules] {}\n{}",
                            field.key,
                            crate::i18n::text(field.hint)
                        ));
                    ui.add(
                        egui::TextEdit::singleline(draft.values.get_mut(field.key).unwrap())
                            .desired_width(180.)
                            .hint_text(tr!("继承游戏 / Mod")),
                    )
                    .accessible_name(crate::i18n::text(field.label))
                    .on_hover_text(crate::i18n::text(field.hint));
                    ui.end_row();
                }
            });
        ui.add_space(12.);
        ui.add(
            egui::Label::new(egui::RichText::new(tr!(
                "固定开局数量：将最少和最多箱子数设为相同值；最多设为 0 可禁止开局随机生成。"
            )).color(crate::ui_theme::MUTED))
            .wrap(),
        );
        ui.add(
            egui::Label::new(egui::RichText::new(tr!("初始数量按人类玩家人数限制在上下限之间，实际生成还取决于可放置位置。刷新间隔越小，未拾取箱子换位置越频繁；实际间隔在约 0.5～2 倍之间随机，拾取后会尝试立即补充。")).small().color(crate::ui_theme::MUTED))
            .wrap(),
        );
        ui.add(
            egui::Label::new(egui::RichText::new(tr!(
                "遭遇战或试玩需同时开启“随机箱子”。单人任务中预放的箱子不使用随机刷新机制。"
            )).small().color(crate::ui_theme::MUTED))
            .wrap(),
        );
        if let Err(error) = draft.validate() {
            ui.add_space(6.);
            ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
        }
        ui.add_space(8.);
        crate::ui_theme::right_to_left(ui, |ui| {
            if ui.button(tr!("全部继承游戏 / Mod 规则")).clicked() {
                for value in draft.values.values_mut() {
                    value.clear();
                }
            }
        });
    });
}

fn production_fields(
    ui: &mut egui::Ui,
    selected: &mut Restrictions,
    original: &Restrictions,
    doc: &ra2_map_document::document::MapDocument,
    inventory: Option<&production_settings::Inventory>,
    blocked: bool,
) {
    let available = inventory.is_some_and(|types| !types.is_empty());
    crate::ui_theme::section_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        crate::ui_theme::section(
            ui,
            tr!("限制类型"),
            &tr!("{count} 项", count = selected.len()),
        );
        ui.add_space(8.);
        for restriction in Restriction::ALL {
            let mut enabled = selected.contains(&restriction);
            let mut row_changed = false;
            egui::Frame::new()
                .fill(crate::ui_theme::BACKGROUND)
                .stroke(ui.visuals().window_stroke)
                .corner_radius(6)
                .inner_margin(10.)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        row_changed = ui
                            .add_enabled(
                                available || enabled,
                                egui::Checkbox::new(
                                    &mut enabled,
                                    egui::RichText::new(crate::i18n::text(restriction.label()))
                                        .strong(),
                                ),
                            )
                            .changed();
                        if let Some(types) = inventory {
                            let count = types
                                .values()
                                .filter(|groups| groups.contains(&restriction))
                                .count();
                            crate::ui_theme::badge(
                                ui,
                                &tr!("{count} 种类型", count = count),
                                crate::ui_theme::MUTED,
                            );
                        }
                    });
                });
            ui.add_space(6.);
            if row_changed {
                if enabled {
                    selected.insert(restriction);
                } else {
                    selected.remove(&restriction);
                }
            }
        }
        if !available {
            ui.small(tr!("当前游戏资源的生产类型不可用"));
        }
        let outdated = !blocked
            && selected == original
            && inventory
                .is_some_and(|types| production_settings::needs_apply(doc, selected, types));
        if outdated {
            ui.colored_label(
                egui::Color32::YELLOW,
                tr!("生产规则与当前类型清单不一致，请重新应用。"),
            );
        }
    });
}

pub(crate) fn footprints(scene: &MapScene, doc: &MapDocument) -> Footprints {
    doc.records()
        .values()
        .filter(|r| r.section == "Structures")
        .map(|r| {
            (
                r.type_id(),
                ra2_map_scene::placement::offsets(scene, &r.section, &r.type_id()),
            )
        })
        .collect()
}
fn local_margins([map_width, map_height]: [u16; 2], local: [i32; 4]) -> [i64; 4] {
    let [left, top, width, height] = local.map(i64::from);
    [
        left,
        top,
        i64::from(map_width) - left - width,
        i64::from(map_height) - top - height,
    ]
}

fn local_from_margins(
    [map_width, map_height]: [u16; 2],
    [left, top, right, bottom]: [i64; 4],
) -> [i32; 4] {
    [
        left,
        top,
        i64::from(map_width) - left - right,
        i64::from(map_height) - top - bottom,
    ]
    .map(|value| value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_option_tabs_do_not_expand_map_settings_window() {
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let form = MapSettingsUi {
            open: true,
            tab: 5,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, (form, editor)| form.show(ui.ctx(), editor, &scene, false),
                (form, editor),
            );

        for tab in [5, 6] {
            harness.state_mut().0.tab = tab;
            for _ in 0..3 {
                harness.run();
            }
            let window = harness
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("map-properties")))
                .unwrap();
            assert!(
                window.height() <= 695.0,
                "room settings tab {tab} expanded the settings window: {window:?}"
            );
        }
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_interface_is_edited_in_the_main_workspace_not_the_settings_window() {
        use egui_kittest::kittest::Queryable as _;
        let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        let form = MapSettingsUi {
            open: true,
            tab: 7,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_accessibility_check(false)
            .with_size([1200., 850.])
            .build_ui_state(
                |ui, (form, editor)| {
                    let ctx = ui.ctx().clone();
                    form.show_layout_toolbar(ui, editor);
                    ui.columns(3, |columns| {
                        form.show_layout_components(&mut columns[0]);
                        form.show_layout_properties(
                            &mut columns[2],
                            Some(&scene.mission_resources),
                        );
                        form.show_layout_workspace(&mut columns[1], &ctx, editor, &scene);
                    });
                },
                (form, editor),
            );
        harness.run();
        for label in ["地图界面编辑", "组件层级", "添加组件", "画布尺寸"] {
            assert!(harness.query_by_label(label).is_some(), "missing {label}");
        }
        assert!(harness.query_by_label("应用更改").is_none());
        assert!(harness.query_by_label("应用修改").is_none());
        assert!(
            harness
                .ctx
                .memory(|memory| memory.area_rect(egui::Id::unique("map-properties")))
                .is_none()
        );
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.get_by_label("添加组件").click();
        harness.run();
        harness.get_by_label("文本").click();
        harness.run();
        assert!(!harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("VeraUI", "Parts"),
            "Part1"
        );
        harness.get_by_label("撤销").click();
        harness.run();
        assert!(
            harness
                .state()
                .0
                .ui_layout
                .as_ref()
                .unwrap()
                .parts
                .is_empty()
        );
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.get_by_label("重做").click();
        harness.run();
        assert_eq!(harness.state().0.ui_layout.as_ref().unwrap().parts.len(), 1);
        harness.get_by_label("选择组件 Part1").click();
        harness.run();
        harness.get_by_label("复制组件").click();
        harness.run();
        assert_eq!(harness.state().0.ui_layout.as_ref().unwrap().parts.len(), 2);
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
        harness.run();
        assert_eq!(harness.state().0.ui_layout.as_ref().unwrap().parts.len(), 1);
        harness.get_by_label("右下锚点").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("VeraUI.Part1", "Hold"),
            "BottomRight"
        );
        harness.get_by_label("组件屏幕居中").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("VeraUI.Part1", "Hold"),
            "Middle"
        );
        harness.get_by_label("返回地图").click();
        harness.run();
        assert!(!harness.state().0.layout_workspace_active());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("VeraUI.Part1", "Hold"),
            "Middle"
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn production_settings_apply_and_undo_through_map_settings() {
        use egui_kittest::kittest::Queryable as _;
        let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
        let (mut editor, _, root) = crate::editing::tests::editor();
        let mut scene = crate::editing::tests::terrain_scene();
        std::sync::Arc::make_mut(&mut scene.catalog).production_inventory =
            Some(std::sync::Arc::new(
                [
                    ("ORCA".into(), [Restriction::Air].into_iter().collect()),
                    ("DEST".into(), [Restriction::Naval].into_iter().collect()),
                ]
                .into_iter()
                .collect(),
            ));
        editor.attach(&scene);
        let form = MapSettingsUi {
            open: true,
            tab: 4,
            ..Default::default()
        };
        let scene = std::cell::RefCell::new(scene);
        let loading = std::cell::Cell::new(false);
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, (form, editor)| form.show(ui.ctx(), editor, &scene.borrow(), loading.get()),
                (form, editor),
            );
        harness.get_by_label("禁止生产空军").click();
        harness.run();
        harness.get_by_label("禁止生产海军").click();
        harness.run();
        assert!(harness.state().0.dirty());
        let doc = harness.state().1.doc.as_ref().unwrap();
        assert!(production_settings::read(doc).is_empty());
        harness.get_by_label("应用生产限制").click();
        harness.run();
        assert!(!harness.state().0.dirty());
        let doc = harness.state().1.doc.as_ref().unwrap();
        assert_eq!(doc.ini_text("ORCA", "TechLevel"), "-1");
        assert_eq!(doc.ini_text("DEST", "BuildLimit"), "0");
        let applied_state = doc.state_id;
        harness.get_by_label("禁止生产空军").click();
        harness.run();
        assert!(harness.state().0.dirty());
        assert!(harness.query_by_label("取消本次输入").is_none());
        harness.get_by_label("Close window").click();
        harness.run();
        let (form, editor) = harness.state();
        assert!(!form.open);
        assert!(!form.dirty());
        let doc = editor.doc.as_ref().unwrap();
        assert_eq!(doc.state_id, applied_state);
        assert_eq!(doc.ini_text("ORCA", "TechLevel"), "-1");
        assert!(form.production.contains(&Restriction::Air));
        harness.state_mut().0.open = true;
        harness.run();

        let mut updated = scene.borrow_mut();
        let catalog = std::sync::Arc::make_mut(&mut updated.catalog);
        let types = std::sync::Arc::make_mut(catalog.production_inventory.as_mut().unwrap());
        types.remove("ORCA");
        types.insert("MODEJET".into(), [Restriction::Air].into_iter().collect());
        drop(updated);
        loading.set(true);
        harness.run();
        assert!(
            harness
                .query_by_label("生产规则与当前类型清单不一致，请重新应用。")
                .is_none()
        );
        loading.set(false);
        harness.run();
        assert!(
            harness
                .query_by_label("生产规则与当前类型清单不一致，请重新应用。")
                .is_some()
        );
        assert!(!harness.state().0.dirty());
        harness.get_by_label("应用生产限制").click();
        harness.run();
        let doc = harness.state().1.doc.as_ref().unwrap();
        assert!(doc.ini_value("ORCA", "TechLevel").is_none());
        assert_eq!(doc.ini_text("MODEJET", "BuildLimit"), "0");
        harness.get_by_label("撤销").click();
        harness.run();
        let doc = harness.state().1.doc.as_ref().unwrap();
        assert_eq!(doc.ini_text("ORCA", "TechLevel"), "-1");
        assert!(doc.ini_value("MODEJET", "BuildLimit").is_none());
        harness.get_by_label("撤销").click();
        harness.run();
        let doc = harness.state().1.doc.as_ref().unwrap();
        assert!(production_settings::read(doc).is_empty());
        assert!(doc.ini_value("ORCA", "TechLevel").is_none());
        assert!(doc.ini_value("DEST", "BuildLimit").is_none());
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn playable_area_margins_round_trip_to_native_local_size() {
        let local = [2, 4, 76, 70];
        assert_eq!(local_margins([80, 80], local), [2, 4, 2, 6]);
        assert_eq!(local_from_margins([80, 80], [2, 4, 2, 6]), local);
        assert_eq!(local_margins([91, 83], local), [2, 4, 13, 9]);
        assert_eq!(local_margins([76, 73], local), [2, 4, -2, -1]);
        let malformed = [i32::MAX, i32::MIN, i32::MAX, i32::MIN];
        assert_eq!(
            local_from_margins([80, 80], local_margins([80, 80], malformed)),
            malformed
        );
    }

    #[test]
    fn movement_hint_fits_beside_offset_inputs() {
        use crate::i18n::{Language, enter, text};
        use egui_kittest::kittest::Queryable as _;
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        for language in [Language::Chinese, Language::English] {
            let _language = enter(language);
            let form = MapSettingsUi {
                open: true,
                ..Default::default()
            };
            let mut harness = egui_kittest::Harness::builder()
                .with_context_setup(|ctx| {
                    crate::ui_theme::install(ctx);
                    ctx.add_font_provider(std::sync::Arc::new(
                        egui_system_font_provider::SystemFontProvider::new(),
                    ));
                })
                .with_size([1000., 850.])
                .build_ui_state(
                    |ui, form| form.show(ui.ctx(), &mut editor, &scene, false),
                    form,
                );
            for size in [[1000., 850.], [750., 600.], [600., 480.], [1000., 850.]] {
                harness.set_size(size.into());
                harness.run();
                let window = harness
                    .ctx
                    .memory(|m| m.area_rect(egui::Id::unique("map-properties")))
                    .unwrap();
                let right = harness.get_by_label(text("原图向右移动")).rect();
                let down = harness.get_by_label(text("原图向下移动")).rect();
                let hint = harness
                    .get_by_label(text(
                        "单位为格，负数向左或向上。如 (5, -3) 表示右移 5 格、上移 3 格。",
                    ))
                    .rect();
                assert!(
                    [right, down, hint]
                        .into_iter()
                        .all(|widget| window.contains_rect(widget)),
                    "offset row outside the dialog at {size:?} in {language:?}: window={window:?}, right={right:?}, down={down:?}, hint={hint:?}"
                );
                assert!(right.right() <= down.left() && down.right() <= hint.left());
                assert!((right.center().y - down.center().y).abs() <= 1.);
                assert!(hint.y_range().contains(down.center().y));
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_size_applies_in_one_click_and_reports_blocked_migrations() {
        use egui_kittest::kittest::Queryable as _;
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let original_bytes = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        let form = MapSettingsUi {
            open: true,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, (form, editor)| form.show(ui.ctx(), editor, &scene, false),
                (form, editor),
            );
        let role = egui::accesskit::Role::SpinButton;
        for (name, displayed) in [
            ("可玩区域左侧", "2"),
            ("可玩区域顶部", "4"),
            ("可玩区域右侧", "2"),
            ("可玩区域底部", "6"),
        ] {
            let field = harness.get_by_role_and_label(role, name);
            assert_eq!(field.value().as_deref(), Some(displayed));
        }
        harness.get_by_role_and_label(role, "可玩区域底部").focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness
            .get_by_role_and_label(role, "可玩区域底部")
            .type_text("8");
        harness.run();
        assert!(!harness.state().0.dirty());
        let apply = |harness: &mut egui_kittest::Harness<'_, (MapSettingsUi, Editor)>| {
            harness.get_by_label("应用地图设置").click();
            harness.step();
            let deadline = Instant::now() + Duration::from_secs(5);
            while harness.state().0.worker.is_some() {
                harness.step();
                assert!(Instant::now() < deadline, "map settings worker timeout");
                std::thread::yield_now();
            }
            harness.run();
        };

        apply(&mut harness);
        let (form, editor) = harness.state();
        assert!(!form.dirty(), "{}", form.message);
        let header = &editor.doc.as_ref().unwrap().base.header;
        assert_eq!(header.local_left, 2);
        assert_eq!(header.local_top, 4);
        assert_eq!(header.local_width, 16);
        assert_eq!(header.local_height, 8);

        for (name, size, expected_local) in [
            ("新宽度", "27", [2, 4, 23, 8]),
            ("新高度", "25", [2, 4, 23, 13]),
            ("新宽度", "24", [2, 4, 20, 13]),
        ] {
            harness.get_by_role_and_label(role, name).focus();
            harness.run();
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.get_by_role_and_label(role, name).type_text(size);
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
            for (margin, expected) in [
                ("可玩区域左侧", "2"),
                ("可玩区域顶部", "4"),
                ("可玩区域右侧", "2"),
                ("可玩区域底部", "8"),
            ] {
                let field = harness.get_by_role_and_label(role, margin);
                assert_eq!(field.value().as_deref(), Some(expected), "{name}={size}");
            }
            assert_eq!(
                harness.state().0.options.as_ref().unwrap().local,
                expected_local
            );
        }
        apply(&mut harness);
        let (form, editor) = harness.state();
        assert!(!form.dirty(), "{}", form.message);
        let header = &editor.doc.as_ref().unwrap().base.header;
        assert_eq!((header.width, header.height), (24, 25));
        assert_eq!((header.local_width, header.local_height), (20, 13));

        for _ in 0..2 {
            harness.get_by_label("撤销").click();
            harness.run();
        }
        let bytes = |harness: &egui_kittest::Harness<'_, (MapSettingsUi, Editor)>| {
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap()
        };
        assert_eq!(bytes(&harness), original_bytes);

        harness.get_by_label("单位为格，负数向左或向上。如 (5, -3) 表示右移 5 格、上移 3 格。");
        for name in ["原图向右移动", "原图向下移动"] {
            harness.get_by_role_and_label(role, name).focus();
            harness.run();
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.get_by_role_and_label(role, name).type_text("20");
            harness.run();
            harness.key_press(egui::Key::Enter);
            harness.run();
        }
        let options = harness.state_mut().0.options.as_mut().unwrap();
        assert_eq!(options.offset, [20, 20]);
        options.delete_outside = true;
        harness.run();
        apply(&mut harness);
        let form = &harness.state().0;
        assert!(form.dirty());
        assert!(form.blocked.iter().any(|item| item.blocking));
        assert_eq!(bytes(&harness), original_bytes);

        assert!(harness.query_by_label("放弃尺寸修改").is_none());
        harness.get_by_label("Close window").click();
        harness.run();
        let form = &harness.state().0;
        assert!(!form.open);
        assert!(!form.dirty());
        assert!(form.blocked.is_empty());
        assert_eq!(bytes(&harness), original_bytes);

        harness.state_mut().0.open = true;
        harness.run();
        let (form, editor) = harness.state();
        let expected = Options::from_document(editor.doc.as_ref().unwrap());
        assert_eq!(form.options.as_ref(), Some(&expected));
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_information_mode_input_applies_on_enter_through_the_form() {
        use egui_kittest::kittest::Queryable as _;
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let form = MapSettingsUi {
            open: true,
            tab: 3,
            ..Default::default()
        };
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 1000.])
            .build_ui_state(
                |ui, (form, editor)| form.show(ui.ctx(), editor, &scene, false),
                (form, editor),
            );
        harness.get_by_label("自定义模式…").scroll_to_me();
        harness.run();
        harness.get_by_label("自定义模式…").click();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "适用游戏模式")
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "适用游戏模式")
            .type_text("standard,teamgame");
        harness.run();
        assert!(harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(!harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("Basic", "GameMode"),
            "standard,teamgame"
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_information_save_is_atomic_and_reloads_normalized_values_after_history() {
        let (mut editor, ctx, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let mut form = MapSettingsUi {
            open: true,
            tab: 3,
            ..Default::default()
        };
        form.load(editor.doc.as_ref().unwrap());
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        form.name = Some("新的地图".into());
        let info = form.info.as_mut().unwrap();
        info.values
            .insert(("Basic", "CarryOverMoney"), "NaN".into());
        info.values.insert(("Basic", "FreeRadar"), "yes".into());
        info.values
            .insert(("MultiplayerDialogSettings", "Bases"), "no".into());
        form.info_editing = true;
        form.finish_for_save(&ctx, &mut editor, &scene);
        assert!(form.dirty());
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        form.info
            .as_mut()
            .unwrap()
            .values
            .insert(("Basic", "CarryOverMoney"), " 50% ".into());
        form.finish_for_save(&ctx, &mut editor, &scene);
        assert!(!form.dirty());
        assert_eq!(
            form.info.as_ref().unwrap().values[&("Basic", "CarryOverMoney")],
            "50%"
        );
        assert_eq!(
            editor
                .doc
                .as_ref()
                .unwrap()
                .ini_text("MultiplayerDialogSettings", "Bases"),
            "no"
        );
        assert_eq!(
            editor.doc.as_ref().unwrap().ini_text("Basic", "FreeRadar"),
            "yes"
        );
        let after = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        editor.history(false, &scene);
        crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.show(ui.ctx(), &mut editor, &scene, false)
        });
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert_eq!(
            form.info.as_ref().unwrap().values[&("Basic", "FreeRadar")],
            ""
        );
        editor.history(true, &scene);
        crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.show(ui.ctx(), &mut editor, &scene, false)
        });
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            after
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn start_count_input_commits_before_save_and_navigation_and_supports_history() {
        use egui_kittest::kittest::Queryable as _;
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        let form = MapSettingsUi {
            open: true,
            tab: 3,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, (form, editor): &mut (MapSettingsUi, Editor)| {
                    form.show(ui.ctx(), editor, &scene, false);
                    if crate::form_edit::take_save_shortcut(ui.ctx()).is_some() {
                        form.finish_for_save(ui.ctx(), editor, &scene);
                    }
                },
                (form, editor),
            );
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
            .focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
            .type_text("4");
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert_eq!(
            ra2_map_document::player_starts::from_document(harness.state().1.doc.as_ref().unwrap()),
            vec![0, 1, 2, 3]
        );
        assert!(!harness.state().0.dirty());
        harness.get_by_label("撤销").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.get_by_label("取消撤销").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("Basic", "MaxPlayers"),
            "4"
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
            .focus();
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness
            .get_by_role_and_label(egui::accesskit::Role::SpinButton, "出生点数量")
            .type_text("2");
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        assert_eq!(
            ra2_map_document::player_starts::from_document(harness.state().1.doc.as_ref().unwrap()),
            vec![0, 1]
        );
        assert!(!harness.state().0.dirty());

        for (via_accesskit, text, expected) in [(false, "5", 5), (true, "6", 6)] {
            let (role, label) = (egui::accesskit::Role::SpinButton, "出生点数量");
            harness.get_by_role_and_label(role, label).focus();
            harness.run();
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.get_by_role_and_label(role, label).type_text(text);
            harness.run();
            let tab = harness.get_by_label("箱子设置");
            if via_accesskit {
                tab.click_accesskit();
            } else {
                tab.click();
            }
            harness.run();
            let (form, editor) = harness.state();
            assert_eq!(form.tab, 2);
            assert!(!form.dirty());
            assert_eq!(
                ra2_map_document::player_starts::from_document(editor.doc.as_ref().unwrap()),
                (0..expected).collect::<Vec<_>>(),
                "switching tabs via AccessKit: {via_accesskit}"
            );
            harness.get_by_label("地图信息").click();
            harness.run();
        }

        for via_accesskit in [false, true] {
            harness.state_mut().0.open = true;
            harness.run();
            let input = || (egui::accesskit::Role::SpinButton, "出生点数量");
            harness.get_by_role_and_label(input().0, input().1).focus();
            harness.run();
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            let (text, expected) = if via_accesskit { ("3", 3) } else { ("4", 4) };
            harness
                .get_by_role_and_label(input().0, input().1)
                .type_text(text);
            harness.run();
            let close = harness.get_by_label("Close window");
            if via_accesskit {
                close.click_accesskit();
            } else {
                close.click();
            }
            harness.run();
            let (form, editor) = harness.state();
            assert!(!form.open);
            assert!(!form.dirty());
            assert_eq!(
                ra2_map_document::player_starts::from_document(editor.doc.as_ref().unwrap()),
                (0..expected).collect::<Vec<_>>()
            );
        }
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_name_input_commits_on_enter_and_save_and_discards_invalid_input_on_close() {
        use egui_kittest::kittest::Queryable as _;
        let (mut editor, _, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        let form = MapSettingsUi {
            open: true,
            tab: 3,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, (form, editor)| {
                    form.show(ui.ctx(), editor, &scene, false);
                    if crate::form_edit::take_save_shortcut(ui.ctx()).is_some() {
                        form.finish_for_save(ui.ctx(), editor, &scene);
                    }
                },
                (form, editor),
            );
        let input = || (egui::accesskit::Role::TextInput, "地图名称");
        harness.get_by_role_and_label(input().0, input().1).focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness
            .get_by_role_and_label(input().0, input().1)
            .type_text("中文地图");
        harness.run();
        assert!(harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(!harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("Basic", "Name"),
            "中文地图"
        );
        harness.get_by_label("撤销").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        harness.get_by_label("取消撤销").click();
        harness.run();
        assert_eq!(harness.state().0.name.as_deref(), Some("中文地图"));
        harness.get_by_role_and_label(input().0, input().1).focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness
            .get_by_role_and_label(input().0, input().1)
            .type_text("  保存前修改  ");
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        assert!(!harness.state().0.dirty());
        let doc = harness.state().1.doc.as_ref().unwrap();
        assert_eq!(doc.ini_text("Basic", "Name"), "保存前修改");
        let (source, _) = ra2_map_document::source::SourceMap::parse(
            "map.map".into(),
            "test".into(),
            doc.snapshot().bytes().unwrap(),
        )
        .unwrap();
        assert_eq!(source.title, "保存前修改");
        harness.get_by_role_and_label(input().0, input().1).focus();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        harness.key_press(egui::Key::Backspace);
        harness.run();
        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::S);
        harness.run();
        assert!(harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("Basic", "Name"),
            "保存前修改"
        );
        assert!(harness.query_by_label("取消本次输入").is_none());
        harness.get_by_label("Close window").click();
        harness.run();
        assert!(!harness.state().0.open);
        assert!(!harness.state().0.dirty());
        assert_eq!(harness.state().0.name.as_deref(), Some("保存前修改"));
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn crate_settings_finish_for_save_and_protect_invalid_or_stale_drafts() {
        let (mut editor, ctx, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let mut form = MapSettingsUi {
            open: true,
            tab: 2,
            ..Default::default()
        };
        form.load(editor.doc.as_ref().unwrap());
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        form.crates
            .as_mut()
            .unwrap()
            .values
            .insert("CrateRegen".into(), "0.5".into());
        form.crates_editing = true;
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            ui.text_edit_singleline(
                form.crates
                    .as_mut()
                    .unwrap()
                    .values
                    .get_mut("CrateRegen")
                    .unwrap(),
            )
            .request_focus();
            form.completion.observe(ui.ctx());
            form.finish_edits(ui.ctx(), &mut editor, &scene);
            assert!(form.dirty(), "typing stays a draft");
            form.finish_for_save(ui.ctx(), &mut editor, &scene);
        });
        assert!(!form.dirty());
        assert_eq!(
            editor
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateRegen"),
            "0.5"
        );
        let after = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        editor.history(false, &scene);
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        editor.history(true, &scene);
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            after
        );

        form.load(editor.doc.as_ref().unwrap());
        form.crates
            .as_mut()
            .unwrap()
            .values
            .insert("CrateRegen".into(), "NaN".into());
        form.crates_editing = true;
        form.finish_for_save(&ctx, &mut editor, &scene);
        assert!(!form.allow_leave());
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            after
        );
        assert_eq!(form.crates.as_ref().unwrap().values["CrateRegen"], "NaN");
        form.crates
            .as_mut()
            .unwrap()
            .values
            .insert("CrateRegen".into(), "1".into());
        editor
            .doc
            .as_mut()
            .unwrap()
            .set_ini("CrateRules", "CrateRegen", Some(b"2".to_vec()))
            .unwrap();
        editor.commit(&scene, "external edit");
        form.finish_for_save(&ctx, &mut editor, &scene);
        assert!(form.message.contains("文档已变化"));
        assert_eq!(
            editor
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateRegen"),
            "2"
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn crate_panel_typing_close_reset_and_undo_use_real_widgets() {
        use egui_kittest::kittest::Queryable as _;
        let (mut editor, _ctx, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let form = MapSettingsUi {
            open: true,
            tab: 2,
            ..Default::default()
        };
        let mut harness = egui_kittest::Harness::<(MapSettingsUi, Editor)>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([1000., 850.])
            .build_ui_state(
                |ui, (form, editor)| form.show(ui.ctx(), editor, &scene, false),
                (form, editor),
            );
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "刷新间隔（游戏分钟）")
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "刷新间隔（游戏分钟）")
            .type_text("0.5");
        harness.run();
        assert!(harness.state().0.dirty());
        assert!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateRegen")
                .is_empty()
        );
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(!harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateRegen"),
            "0.5"
        );
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
            .type_text("-1");
        harness.run();
        harness.key_press(egui::Key::Enter);
        harness.run();
        assert!(harness.state().0.dirty());
        assert!(harness.query_by_label("取消本次输入").is_none());
        harness.get_by_label("Close window").click();
        harness.run();
        assert!(!harness.state().0.open);
        assert!(!harness.state().0.dirty());
        assert!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateMinimum")
                .is_empty()
        );
        harness.state_mut().0.open = true;
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
            .focus();
        harness.run();
        harness
            .get_by_role_and_label(egui::accesskit::Role::TextInput, "最少箱子数")
            .type_text("4");
        harness.run();
        assert!(harness.state().0.dirty());
        harness.get_by_label("Close window").click();
        harness.run();
        assert!(!harness.state().0.open);
        assert!(!harness.state().0.dirty());
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateMinimum"),
            "4"
        );
        harness.state_mut().0.open = true;
        harness.run();
        harness.get_by_label("全部继承游戏 / Mod 规则").click();
        harness.run();
        assert!(!harness.state().0.dirty());
        assert!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateRegen")
                .is_empty()
        );
        harness.get_by_label("撤销").click();
        harness.run();
        assert_eq!(
            harness
                .state()
                .1
                .doc
                .as_ref()
                .unwrap()
                .ini_text("CrateRules", "CrateRegen"),
            "0.5"
        );
        drop(harness);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn save_finishes_focused_lighting_but_preserves_invalid_input_and_resize_plans() {
        let (mut editor, ctx, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let mut form = MapSettingsUi {
            open: true,
            tab: 1,
            ..Default::default()
        };
        form.load(editor.doc.as_ref().unwrap());
        form.light_editing = true;
        form.light
            .as_mut()
            .unwrap()
            .values
            .insert("Ambient".into(), "0.65".into());
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            ui.text_edit_singleline(
                form.light
                    .as_mut()
                    .unwrap()
                    .values
                    .get_mut("Ambient")
                    .unwrap(),
            )
            .request_focus();
            form.completion.observe(ui.ctx());
            form.finish_edits(ui.ctx(), &mut editor, &scene);
            assert!(form.dirty());
            form.finish_for_save(ui.ctx(), &mut editor, &scene);
        });
        assert!(!form.dirty());
        assert_eq!(
            editor.doc.as_ref().unwrap().ini_text("Lighting", "Ambient"),
            "0.65"
        );
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        form.light_editing = true;
        form.light
            .as_mut()
            .unwrap()
            .values
            .insert("Ambient".into(), "NaN".into());
        form.finish_for_save(&ctx, &mut editor, &scene);
        assert!(!form.allow_leave());
        assert_eq!(form.light.as_ref().unwrap().values["Ambient"], "NaN");
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        form.light
            .as_mut()
            .unwrap()
            .values
            .insert("Ambient".into(), "0.7".into());
        form.options.as_mut().unwrap().width += 1;
        form.finish_for_save(&ctx, &mut editor, &scene);
        assert!(!form.allow_leave());
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn completed_lighting_is_undoable_and_invalid_or_stale_input_cannot_write() {
        let (mut editor, ctx, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let mut form = MapSettingsUi {
            open: true,
            tab: 1,
            ..Default::default()
        };
        form.load(editor.doc.as_ref().unwrap());
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        form.light
            .as_mut()
            .unwrap()
            .values
            .insert("Ambient".into(), "0.65".into());
        form.light_editing = true;
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.finish_edits(ui.ctx(), &mut editor, &scene);
        });
        assert!(!form.dirty());
        assert_eq!(
            editor.doc.as_ref().unwrap().ini_text("Lighting", "Ambient"),
            "0.65"
        );
        let after = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        editor.history(false, &scene);
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        editor.history(true, &scene);
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            after
        );

        form.load(editor.doc.as_ref().unwrap());
        form.light
            .as_mut()
            .unwrap()
            .values
            .insert("Ambient".into(), "NaN".into());
        form.light_editing = true;
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.finish_edits(ui.ctx(), &mut editor, &scene);
        });
        assert!(form.dirty());
        assert!(form.message.starts_with("尚未生效"));
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            after
        );

        form.light
            .as_mut()
            .unwrap()
            .values
            .insert("Ambient".into(), "0.7".into());
        editor
            .doc
            .as_mut()
            .unwrap()
            .set_ini("Lighting", "Ambient", Some(b"0.8".to_vec()))
            .unwrap();
        editor.commit(&scene, "external edit");
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.finish_edits(ui.ctx(), &mut editor, &scene);
        });
        assert!(form.message.contains("文档已变化"));
        assert_eq!(
            editor.doc.as_ref().unwrap().ini_text("Lighting", "Ambient"),
            "0.8"
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lighting_preview_and_pending_resize_do_not_auto_write() {
        let (mut editor, ctx, root) = crate::editing::tests::editor();
        let scene = crate::editing::tests::terrain_scene();
        editor.attach(&scene);
        let mut form = MapSettingsUi::default();
        form.smoke_preview(editor.doc.as_ref().unwrap(), Profile::Ion);
        let before = editor.doc.as_ref().unwrap().snapshot().bytes().unwrap();
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.finish_edits(ui.ctx(), &mut editor, &scene);
        });
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        form.light_editing = true;
        form.options.as_mut().unwrap().width += 1;
        let _ = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            form.finish_edits(ui.ctx(), &mut editor, &scene);
        });
        assert!(form.dirty());
        assert_eq!(
            editor.doc.as_ref().unwrap().snapshot().bytes().unwrap(),
            before
        );
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
