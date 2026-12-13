//! Completed mission edits use the document's shared history automatically.
use crate::i18n::tr;
use crate::{editing::Editor, map::MapScene};
use eframe::egui;
use ra2_map_document::{
    document::{Cell, Value},
    mission::{self, Kind},
};
use std::collections::BTreeMap;
use std::sync::Arc;

mod ai_forms;
#[cfg(feature = "smoke-test")]
mod authoring_smoke;
pub(crate) mod choices;
mod forms;
mod trigger_workspace;

// Mission controls share a comfortably clickable height, including secondary
// actions and icon-only buttons. Keep this local rather than enlarging map UI.
const CONTROL_HEIGHT: f32 = 32.;
fn control_spacing(ui: &mut egui::Ui) {
    ui.spacing_mut().interact_size = egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT);
    ui.spacing_mut().button_padding = egui::vec2(10., 7.);
}

// Popups get a separate egui style: reapply comfortable hit targets and constrain
// long definition names to the viewport instead of letting menus grow off screen.
fn picker_spacing(ui: &mut egui::Ui) {
    control_spacing(ui);
    ui.set_max_width((ui.ctx().content_rect().width() - 32.).max(160.));
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
}

fn mission_status(ui: &mut egui::Ui, message: &str) {
    // Keep the toolbar geometry stable when an edit publishes a status message:
    // inserting a new row could otherwise move a button between press and release.
    ui.add_sized(
        [
            ui.available_rect_before_wrap().width().max(1.),
            CONTROL_HEIGHT,
        ],
        egui::Label::new(message).truncate(),
    )
    .on_hover_text(message);
}

#[derive(Default)]
struct AuditCache {
    key: Option<(u64, u64)>,
    definitions: Option<Arc<mission::ExternalDefinitions>>,
    report: Arc<AuditReport>,
}
#[derive(Default)]
struct AuditReport {
    references: Vec<mission::Reference>,
    diagnostics: Vec<mission::Diagnostic>,
}
impl AuditCache {
    fn get(
        &mut self,
        doc: &ra2_map_document::document::MapDocument,
        definitions: &Arc<mission::ExternalDefinitions>,
    ) -> Arc<AuditReport> {
        if self.key != Some((doc.id, doc.state_id))
            || self
                .definitions
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, definitions))
        {
            self.report = Arc::new(AuditReport {
                references: mission::references(doc),
                diagnostics: mission::diagnostics(doc, Some(definitions)),
            });
            self.key = Some((doc.id, doc.state_id));
            self.definitions = Some(definitions.clone());
        }
        self.report.clone()
    }
}

#[derive(Default)]
pub(crate) struct MissionUi {
    pub(crate) campaign: crate::campaign_ui::CampaignUi,
    pub(crate) base: crate::base_nodes_ui::BaseNodesUi,
    pub open: bool,
    kind: Kind,
    selected: String,
    document: u64,
    state: u64,
    original: BTreeMap<String, Vec<u8>>,
    draft: BTreeMap<String, String>,
    new_id: String,
    new_key: String,
    filter: String,
    message: String,
    audit: AuditCache,
    field_target: Option<String>,
    pick: Option<forms::Pick>,
    rename_id: String,
    clone_dependencies: bool,
    completion: crate::form_edit::EditCompletion,
    edit_error: String,
    trigger: trigger_workspace::TriggerWorkspace,
}
impl MissionUi {
    fn mission_tools(&mut self, ui: &mut egui::Ui, editor: &mut Editor, scene: &MapScene) {
        if ui.add_enabled(!editor.gesture_active()&&!self.dirty(),egui::Button::new(tr!("添加最小任务示例"))).on_hover_text(tr!("将当前地图设置为单人任务，添加两个所属方、增援小队、局部变量和触发器：2 秒后增援并置位 → 宣告胜利。保留原有内容，可整笔撤销。")).clicked(){
                        let result=editor.edit_document(scene, "创建最小任务示例", mission::seed);
                        match result {Ok(id)=>{self.kind=Kind::Trigger;self.selected=id;self.message="已添加：经过时间 → 小队增援 / 设置局部变量 → 宣告胜利。可修改事件时间、动作和脚本后试玩。".into();self.load(editor);},Err(e)=>self.message=format!("{e:#}")}
                    }
        if ui
            .add_enabled(
                !self.dirty() && !editor.gesture_active(),
                egui::Button::new(tr!("撤销")),
            )
            .clicked()
        {
            editor.history(false, scene);
            self.load(editor);
        }
        if ui
            .add_enabled(
                !self.dirty() && !editor.gesture_active(),
                egui::Button::new(tr!("重做")),
            )
            .clicked()
        {
            editor.history(true, scene);
            self.load(editor);
        }
        if ui.button(tr!("任务试玩…")).clicked() {
            editor.play_options.mission = true;
            self.message =
                tr!("已切换为单人任务试玩；关闭此窗后点击顶栏“试玩”配置难度并启动。").into();
        }
        if ui
            .add_enabled(!self.dirty(), egui::Button::new(tr!("战役与发布…")))
            .clicked()
        {
            self.campaign.open = true;
        }
    }
    pub(crate) fn has_draft(&self) -> bool {
        self.dirty()
    }
    pub(crate) fn allow_leave(&mut self) -> bool {
        if !self.campaign.allow_leave() {
            return false;
        }
        if !self.dirty() {
            return true;
        }
        self.open = true;
        self.message =
            tr!("任务输入尚未完成或有无效值。请完成输入，或取消本次输入，再打开、新建或关闭地图。")
                .into();
        false
    }
    pub(crate) fn navigate(&mut self, editor: &Editor, kind: Kind, id: String) {
        if self.dirty() {
            self.message = tr!("请先完成或取消当前任务输入。").into();
            self.open = true;
            return;
        }
        if self.kind != kind || !mission::same_id(kind, &self.selected, &id) {
            self.remember_location();
        }
        self.open = true;
        self.kind = kind;
        self.selected = id;
        self.message.clear();
        self.load(editor);
    }

    #[cfg(feature = "smoke-test")]
    pub(crate) fn select_trigger(&mut self, editor: &Editor, id: String) {
        self.navigate(editor, Kind::Trigger, id);
    }

    fn load(&mut self, editor: &Editor) {
        let Some(doc) = editor.document() else { return };
        self.reset_logic_selection(doc.id);
        self.document = doc.id;
        self.state = doc.state_id;
        self.original = self.read_fields(doc);
        self.draft = self
            .original
            .iter()
            .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
            .collect();
        self.new_id = mission::next_id(doc, self.kind);
        self.field_target = None;
        self.pick = None;
        self.rename_id = mission::next_id(doc, self.kind);
        self.completion = Default::default();
        self.edit_error.clear();
        self.trigger.binding = None;
        self.trigger.deleting = false;
        self.trigger.invalid_name = None;
    }
    pub(crate) fn finish_edit(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edit_inner(ctx, editor, scene, false);
    }
    pub(crate) fn finish_for_save(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
    ) {
        self.finish_edit_inner(ctx, editor, scene, true);
    }
    fn finish_edit_inner(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        save: bool,
    ) {
        if self.dirty()
            && !editor.gesture_active()
            && self.pick.is_none()
            && self.trigger.binding.is_none()
            && (save
                || !self.open
                || ctx.input(|i| i.viewport().close_requested())
                || self.completion.ready(ctx))
        {
            match self.apply_edit(editor, scene) {
                Ok(()) => self.edit_error.clear(),
                Err(error) => {
                    self.edit_error = tr!("尚未生效：{error}", error = format!("{:#}", error));
                    self.open = true;
                }
            }
        }
        self.completion.observe(ctx);
    }

    fn apply_edit(&mut self, editor: &mut Editor, scene: &MapScene) -> anyhow::Result<()> {
        let doc = editor
            .document()
            .ok_or_else(|| anyhow::anyhow!(tr!("没有地图")))?;
        anyhow::ensure!(
            self.document == doc.id && self.state == doc.state_id,
            tr!("文档已变化，请取消本次输入后重新编辑。")
        );
        anyhow::ensure!(
            self.trigger.invalid_name.is_none(),
            tr!("触发器名称不能为空，且不能含逗号、分号或换行。")
        );
        let mut changes = draft_changes(&self.original, &self.draft);
        self.preserve_trigger_snippet_bytes(&mut changes);
        // A newly added empty field is only a UI placeholder. Keep it visible
        // until the user fills it, even if another field commits first.
        let placeholders: Vec<_> = self
            .draft
            .iter()
            .filter(|(key, value)| value.is_empty() && !self.original.contains_key(*key))
            .map(|(key, _)| (key.clone(), String::new()))
            .collect();
        editor.edit_document(scene, "修改任务字段", |doc| {
            let ordinary: Vec<_> = changes
                .iter()
                .filter(|(key, _)| self.kind != Kind::Trigger || !key.starts_with("Tags/"))
                .cloned()
                .collect();
            mission::write_fields(doc, self.kind, &self.selected, &ordinary)?;
            for (key, value) in &changes {
                if self.kind == Kind::Trigger
                    && let Some(tag) = key.strip_prefix("Tags/")
                {
                    doc.set_ini("Tags", tag, Some(value.clone()))?;
                }
            }
            Ok(())
        })?;
        // Keep UI-only IDs, filters and list state while refreshing the baseline.
        let doc = editor.document().unwrap();
        self.state = doc.state_id;
        self.original = self.read_fields(doc);
        self.draft = self
            .original
            .iter()
            .map(|(k, v)| (k.clone(), String::from_utf8_lossy(v).into_owned()))
            .chain(placeholders)
            .collect();
        self.message = tr!("修改已自动生效，可撤销、保存或试玩。").into();
        Ok(())
    }
    fn dirty(&self) -> bool {
        self.trigger.invalid_name.is_some()
            || self.original.keys().any(|k| !self.draft.contains_key(k))
            || self.draft.iter().any(|(k, v)| {
                self.original
                    .get(k)
                    .map_or(!v.is_empty(), |b| String::from_utf8_lossy(b) != v.as_str())
            })
    }
    pub(crate) fn picking(&self) -> bool {
        self.open && (self.pick.is_some() || self.trigger.binding.is_some() || self.base.active)
    }
    pub(crate) fn pick_canvas(&mut self, editor: &Editor, at: Cell, marker: Option<u64>) {
        let Some(pick) = self.pick.clone() else {
            return;
        };
        let Some(doc) = editor.document() else { return };
        if (doc.id, doc.state_id) != (self.document, self.state) {
            self.message = tr!("文档已变化，请重新载入后拾取。").into();
            self.pick = None;
            return;
        }
        let result = (|| -> anyhow::Result<String> {
            match pick.kind {
                mission::schema::ParameterKind::Waypoint { letters } => {
                    let records = doc.records();
                    let candidates: Vec<_> = records
                        .values()
                        .filter(|r| r.section == "Waypoints" && r.cell() == Some(at))
                        .collect();
                    let r = marker
                        .and_then(|id| records.get(&id))
                        .filter(|r| r.section == "Waypoints")
                        .or_else(|| {
                            if candidates.len() == 1 {
                                Some(candidates[0])
                            } else {
                                None
                            }
                        })
                        .ok_or_else(|| anyhow::anyhow!(tr!("请点击唯一航点或航点标记")))?;
                    Ok(if letters {
                        mission::schema::waypoint_token(r.key.parse()?)?
                    } else {
                        r.key.clone()
                    })
                }
                mission::schema::ParameterKind::Type(section) => {
                    let records = doc.records();
                    let objects: Vec<_> = records
                        .values()
                        .filter(|r| r.section != "Waypoints" && r.cell() == Some(at))
                        .collect();
                    let r = marker
                        .and_then(|id| records.get(&id))
                        .filter(|r| r.section != "Waypoints")
                        .or_else(|| {
                            if objects.len() == 1 {
                                Some(objects[0])
                            } else {
                                None
                            }
                        })
                        .ok_or_else(|| anyhow::anyhow!(tr!("请点击唯一对象或对象标记")))?;
                    anyhow::ensure!(
                        section != "Foot"
                            || matches!(r.section.as_str(), "Infantry" | "Units" | "Aircraft"),
                        tr!("特遣部队成员须为步兵、车辆或飞机")
                    );
                    Ok(r.type_id())
                }
                mission::schema::ParameterKind::Cell128 => {
                    anyhow::ensure!(at[0] < 128, tr!("旧格子参数横坐标须小于 128"));
                    Ok((u32::from(at[1]) * 128 + u32::from(at[0])).to_string())
                }
                _ => anyhow::bail!(tr!("此参数不支持画布拾取")),
            }
        })();
        match result {
            Ok(token) => {
                if let Some(value) = self.draft.get_mut(&pick.key) {
                    if let Some(i) = pick.row {
                        if let Ok(mut rows) = mission::decode_list(value, pick.key == "Events")
                            && let Some(field) = rows.get_mut(i).and_then(|r| r.get_mut(pick.index))
                        {
                            *field = token;
                            *value = mission::encode_list(&rows);
                        }
                    } else if pick.key == "Waypoint" {
                        *value = token;
                    } else {
                        let mut fields = mission::csv(value);
                        if let Some(f) = fields.get_mut(pick.index) {
                            *f = token;
                            *value = fields.join(",");
                        }
                    }
                }
                self.pick = None;
                self.message = tr!("已选取参数，返回表单后自动生效。").into();
            }
            Err(e) => self.message = format!("{e:#}"),
        }
    }
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
        directory: &std::path::Path,
    ) -> Option<Cell> {
        if editor.document().is_some_and(|doc| self.document == doc.id) {
            self.finish_edit(ctx, editor, scene);
        }
        self.campaign.show(ctx, editor, directory);
        if !self.open {
            return None;
        }
        let Some(doc) = editor.document() else {
            self.open = false;
            return None;
        };
        if self.document != doc.id {
            self.base.stop();
            self.trigger = Default::default();
            self.kind = Kind::Trigger;
            self.selected = mission::ids(doc, Kind::Trigger)
                .first()
                .cloned()
                .unwrap_or_default();
            self.load(editor);
        }
        if self.state != doc.state_id && !self.dirty() {
            self.load(editor);
        }
        self.show_inline_creation(ctx, editor, scene);
        if self.base.active {
            self.base.panel(ctx, editor, scene);
            return None;
        }
        if self.trigger.binding.is_some() {
            self.show_binding_pick(ctx);
            return None;
        }
        if self.pick.is_some() {
            crate::ui_theme::window(
                ctx,
                tr!("任务参数拾取"),
                "mission-pick",
                egui::vec2(460., 180.),
            )
            .show(ctx, |ui| {
                control_spacing(ui);
                ui.label(tr!(
                    "在地图点击航点标记、对象或目标格；选取后自动生效，Esc 取消拾取。"
                ));
                if ui.button(tr!("取消拾取")).clicked()
                    || ctx.input(|i| i.key_pressed(egui::Key::Escape))
                {
                    self.pick = None;
                }
            });
            return None;
        }
        let mut open = true;
        let mut jump = None;
        crate::ui_theme::window(ctx, tr!("任务制作"), "mission-authoring", egui::vec2(1180., 800.))
            .open(&mut open).resizable(true)
            .show(ctx,|ui| {
                control_spacing(ui);
                if self.inline_creation_open() {ui.disable();}
                let compact_navigation = ui.available_width() < 700.;
                let mut requested_kind = None;
                if compact_navigation {
                    ui.horizontal_wrapped(|ui| {
                        ui.menu_button(crate::i18n::text(self.kind.label()), |ui| {
                            control_spacing(ui);
                            for kind in Kind::ALL {
                                if ui.add_enabled(!self.dirty(), egui::Button::new(crate::i18n::text(kind.label())).selected(self.kind == kind)).clicked() {
                                    requested_kind = Some(kind);
                                    ui.close();
                                }
                            }
                        }).response.accessible_name(tr!("任务类别"));
                        if ui.add_enabled(self.can_go_back(), egui::Button::new(tr!("返回上一步"))).clicked() { self.back(editor, scene); }
                        ui.menu_button(tr!("任务工具"), |ui| { self.mission_tools(ui, editor, scene); });
                        mission_status(ui, &self.message);
                    });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        for kind in Kind::ALL {
                            if ui.add_enabled(!self.dirty(), egui::Button::new(crate::i18n::text(kind.label())).selected(self.kind == kind)).clicked() { requested_kind = Some(kind); }
                        }
                    });
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(self.can_go_back(),egui::Button::new(tr!("返回上一步"))).clicked() {self.back(editor,scene);}
                        if ui.available_width()<600. {ui.menu_button(tr!("任务工具"),|ui| {self.mission_tools(ui,editor,scene);});}
                        else {self.mission_tools(ui,editor,scene);}
                        mission_status(ui, &self.message);
                    });
                }
                if let Some(kind) = requested_kind {
                    self.kind = kind;
                    self.selected = mission::ids(editor.document().unwrap(), kind).first().cloned().unwrap_or_default();
                    self.message.clear();
                    self.load(editor);
                }
                ui.separator();
                if self.kind == Kind::Trigger {
                    jump = self.trigger_workspace(ui, editor, scene, cell);
                    return;
                }
                egui::ScrollArea::vertical().id_salt("mission-body").auto_shrink([false, false]).max_height((ui.available_height()-45.).max(120.)).show(ui,|ui| {
                    if ui.available_width() < 900. {
                        egui::CollapsingHeader::new(tr!("记录列表 · {arg0}", arg0 = self.selected))
                            .id_salt("mission-record-list").default_open(self.selected.is_empty())
                            .show(ui, |ui| self.record_list(ui, editor, scene, cell));
                        ui.separator();
                        self.record_form(ui, editor, scene, cell);
                    } else {
                        let width = (ui.available_width() * 0.25).clamp(190., 250.);
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(egui::vec2(width, 0.), egui::Layout::top_down(egui::Align::Min), |ui| self.record_list(ui, editor, scene, cell));
                            ui.separator();
                            ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 0.), egui::Layout::top_down(egui::Align::Min), |ui| self.record_form(ui, editor, scene, cell));
                        });
                    }
                    ui.separator();ui.label(tr!("引用导航（点击跳转；对象/格子引用可定位地图）"));
                    let report=self.audit.get(editor.document().unwrap(), &scene.mission_definitions);
                    let current=(self.kind,self.selected.clone());
                    for r in report.references.iter().filter(|r|r.from==current||r.to==current) {
                        let target=if r.from==(self.kind,self.selected.clone()){&r.to}else{&r.from};
                        let fixed = scene.mission_definitions.contains(target.0,&target.1) && !mission::ids(editor.document().unwrap(),target.0).iter().any(|id| mission::same_id(target.0,id,&target.1));
                        let source=if fixed {scene.mission_definitions.source.as_str()}else{tr!("地图")};
                        if ui.add_enabled(!self.dirty(),egui::Link::new(format!("{} {} / {} → {} {} · {source}",crate::i18n::text(r.from.0.label()),r.from.1,r.field,crate::i18n::text(r.to.0.label()),r.to.1))).clicked(){if r.cell.is_some(){jump=r.cell;}else if fixed {self.message=tr!("{arg0} {arg1} 来自 {source}，固定定义只读，可在地图新建同 ID 覆盖。", arg0 = crate::i18n::text(target.0.label()), arg1 = target.1, source = source);}else{self.kind=target.0;self.selected=mission::ids(editor.document().unwrap(),target.0).into_iter().find(|id|mission::same_id(target.0,id,&target.1)).unwrap_or_else(||target.1.clone());self.load(editor);}}
                    }
                    ui.separator();egui::CollapsingHeader::new(tr!("引用与能力诊断")).default_open(true).show(ui,|ui| {
                        let count=|severity|report.diagnostics.iter().filter(|d|d.severity==severity).count();
                        ui.label(tr!("{arg0} 项错误 · {arg1} 项警告 · {arg2} 项能力提示", arg0 = count(mission::Severity::Error), arg1 = count(mission::Severity::Warning), arg2 = count(mission::Severity::Capability)));
                        for diagnostic in &report.diagnostics {
                            let issue=&diagnostic.issue;
                            let color=match diagnostic.severity {mission::Severity::Error=>egui::Color32::LIGHT_RED,mission::Severity::Warning=>egui::Color32::YELLOW,mission::Severity::Capability=>egui::Color32::LIGHT_BLUE};
                            if ui.add_enabled(!self.dirty(),egui::Link::new(egui::RichText::new(tr!("[{severity}] {kind} {id} / {field}：{message}", severity = crate::i18n::text(diagnostic.severity.label()), kind = crate::i18n::text(issue.kind.label()), id = issue.id, field = diagnostic.field, message = issue.message)).color(color))).clicked(){
                                if issue.id.starts_with('@') {jump=issue.cell;} else {self.kind=issue.kind;self.selected=issue.id.clone();self.load(editor);self.field_target=Some(diagnostic.field.clone());if issue.cell.is_some(){jump=issue.cell;}}
                            }
                        }
                    });
                });
                if !scene.mission_resources.errors.is_empty(){ui.collapsing(tr!("未读取的任务资源目录"),|ui|{for error in &scene.mission_resources.errors{ui.small(error);}});}
                ui.small(tr!("能力提示依据固定的 VERA20k 源码；未知参数可保留/编辑原文，未列入清单不代表引擎拒绝。"));
            });
        self.finish_edit(ctx, editor, scene);
        if !self.edit_error.is_empty() && !open {
            self.message = self.edit_error.clone();
            self.open = true;
        } else {
            self.open = open;
        }
        jump
    }
    fn record_list(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) {
        let doc = editor.document().unwrap();
        let ids = if self.kind == Kind::AiTrigger {
            scene
                .mission_definitions
                .candidates(doc, self.kind)
                .into_iter()
                .map(|(id, _)| id)
                .collect()
        } else {
            mission::ids(doc, self.kind)
        };
        crate::ui_theme::section(ui, tr!("记录列表"), "");
        ui.add(
            egui::TextEdit::singleline(&mut self.filter)
                .desired_width(f32::INFINITY)
                .hint_text(tr!("查找 ID…")),
        );
        for id in &ids {
            if !id.to_lowercase().contains(&self.filter.to_lowercase()) {
                continue;
            }
            if ui
                .add_enabled_ui(!self.dirty(), |ui| {
                    ui.add_sized(
                        [ui.available_width(), 28.],
                        egui::Button::new(id)
                            .truncate()
                            .selected(self.selected == *id),
                    )
                })
                .inner
                .on_hover_text(id)
                .clicked()
            {
                self.selected = id.clone();
                self.message.clear();
                self.load(editor);
            }
        }
        if !matches!(self.kind, Kind::Basic | Kind::Global) {
            ui.separator();
            ui.label(if self.kind == Kind::CellTag {
                tr!("新标签使用当前选中格坐标")
            } else {
                tr!("新建 ID")
            });
            ui.add(egui::TextEdit::singleline(&mut self.new_id).desired_width(f32::INFINITY));
            if ui
                .add_enabled(
                    !editor.gesture_active() && !self.dirty(),
                    egui::Button::new(tr!("新建")),
                )
                .clicked()
            {
                let kind = self.kind;
                let new_id = self.new_id.clone();
                let result = editor.edit_document(scene, "新建任务记录", |doc| {
                    let owner = mission::ids(doc, Kind::House)
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "Americans".into());
                    mission::create(doc, kind, &new_id, &owner, cell)
                });
                match result {
                    Ok(()) => {
                        self.selected = if self.kind == Kind::CellTag {
                            mission::cell_key(editor.document().unwrap(), cell.unwrap()).unwrap()
                        } else {
                            self.new_id.clone()
                        };
                        self.message.clear();
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        }
    }
    fn record_form(
        &mut self,
        ui: &mut egui::Ui,
        editor: &mut Editor,
        scene: &MapScene,
        cell: Option<Cell>,
    ) {
        ui.style_mut().spacing.text_edit_width = ui.available_width().min(220.);

        ui.heading(format!(
            "{}  {}",
            crate::i18n::text(self.kind.label()),
            self.selected
        ));
        if self.selected.is_empty() {
            ui.label(tr!("选择或新建一条记录。"));
            return;
        }
        if self.kind == Kind::AiTrigger
            && editor
                .document()
                .unwrap()
                .ini_value("AITriggerTypes", &self.selected)
                .is_none()
            && let Some((_, raw)) = scene
                .mission_definitions
                .ai_trigger_rows
                .iter()
                .find(|(id, _)| mission::same_id(Kind::AiTrigger, id, &self.selected))
        {
            ui.label(tr!(
                "固定定义 · {arg0}",
                arg0 = scene.mission_definitions.source
            ));
            ui.collapsing(tr!("查看固定电脑触发器"), |ui| {
                ui.label(raw);
            });
            if ui
                .add_enabled(
                    !self.dirty() && !editor.gesture_active(),
                    egui::Button::new(tr!("复制固定定义为地图覆盖")),
                )
                .clicked()
            {
                let selected = self.selected.clone();
                let raw = raw.as_bytes().to_vec();
                let result = editor.edit_document(scene, "覆盖固定 AI 触发器", |doc| {
                    doc.set_ini("AITriggerTypes", &selected, Some(raw))
                });
                match result {
                    Ok(()) => {
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        }
        if self.kind == Kind::House {
            ui.small(tr!(
                "初始资金使用原生地图资金单位（每单位 100）；盟友列表为单向关系。ID 不自动改名。"
            ));
            if ui
                .add_enabled(
                    !self.dirty() && !editor.gesture_active(),
                    egui::Button::new(tr!("图形编辑基地节点…")),
                )
                .clicked()
            {
                self.base.start(self.selected.clone());
                editor.base_nodes_visible = true;
            }
        }
        if self.kind == Kind::Global {
            ui.label(tr!("固定编号 0～49；此处只保存编辑注释，不写运行时初值。新战役全部清零；续关继承，重试/重开恢复进入本关时的状态。全局 0 还控制下一关与分支关卡的选择。"));
        }
        if self.kind == Kind::TaskForce {
            ui.small(tr!("0～5：数量,类型 ID；分组保留原生数值。"));
        }
        if self.kind == Kind::Script {
            ui.small(tr!(
                "0～49：动作 ID,整数参数。例如 3,0 表示移动到航点 0；未知动作按原值保留。"
            ));
        }
        if self.kind == Kind::Tag {
            ui.small(tr!(
                "重复方式：0 一次、1 等待全部关联对象、2 重复；标签绑定触发器，格子和对象绑定标签。"
            ));
        }
        let stale = editor.document().unwrap().state_id != self.state;
        if stale {
            ui.colored_label(
                egui::Color32::YELLOW,
                tr!("文档已变化，请取消本次输入后重新编辑。"),
            );
        }
        ui.small(tr!(
            "修改自动生效；文本按回车或移开焦点，数值拖动松手后生效。使用撤销恢复上次修改。"
        ));
        if !self.edit_error.is_empty() {
            ui.colored_label(egui::Color32::YELLOW, &self.edit_error);
        }
        ui.horizontal_wrapped(|ui| {
            let cancel = ui.button(if self.dirty() {
                tr!("取消本次输入")
            } else {
                tr!("重新载入")
            });
            self.completion.cancel_button(&cancel);
            if cancel.clicked() {
                self.load(editor);
            }
            if !matches!(self.kind, Kind::Basic | Kind::Global)
                && ui
                    .add_enabled(
                        !editor.gesture_active() && !self.dirty(),
                        egui::Button::new(tr!("删除记录")),
                    )
                    .clicked()
            {
                let kind = self.kind;
                let selected = self.selected.clone();
                match editor.edit_document(scene, "删除任务记录", |doc| {
                    mission::delete(doc, kind, &selected)
                }) {
                    Ok(()) => {
                        self.selected = mission::ids(editor.document().unwrap(), self.kind)
                            .first()
                            .cloned()
                            .unwrap_or_default();
                        self.load(editor);
                        self.message.clear();
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        });
        if matches!(
            self.kind,
            Kind::Trigger
                | Kind::Tag
                | Kind::Team
                | Kind::Script
                | Kind::TaskForce
                | Kind::AiTrigger
        ) {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!("目标 ID"));
                ui.text_edit_singleline(&mut self.rename_id);
                ui.checkbox(&mut self.clone_dependencies, tr!("复制本地图依赖"));
                if ui
                    .add_enabled(
                        !self.dirty() && !editor.gesture_active(),
                        egui::Button::new(tr!("复制记录")),
                    )
                    .clicked()
                {
                    let kind = self.kind;
                    let selected = self.selected.clone();
                    let target = self.rename_id.clone();
                    let clone_dependencies = self.clone_dependencies;
                    match editor.edit_document(scene, "复制任务图", |doc| {
                        mission::graph::copy(doc, kind, &selected, &target, clone_dependencies)
                    }) {
                        Ok(records) => {
                            self.selected = self.rename_id.clone();
                            self.message = tr!(
                                "已复制 {arg0} 条定义；地图对象与格子仍绑定原任务图。",
                                arg0 = records.len()
                            );
                            self.load(editor);
                        }
                        Err(e) => self.message = format!("{e:#}"),
                    }
                }
                if ui
                    .add_enabled(
                        !self.dirty() && !editor.gesture_active(),
                        egui::Button::new(tr!("重命名并迁移引用")),
                    )
                    .clicked()
                {
                    let kind = self.kind;
                    let selected = self.selected.clone();
                    let target = self.rename_id.clone();
                    match editor.edit_document(
                        scene,
                        "重命名任务记录并迁移引用",
                        |doc| mission::graph::rename(doc, kind, &selected, &target),
                    ) {
                        Ok(()) => {
                            self.selected = self.rename_id.clone();
                            self.message = tr!("已迁移跨表、格子与对象引用，可整笔撤销。").into();
                            self.load(editor);
                        }
                        Err(e) => self.message = format!("{e:#}"),
                    }
                }
            });
            ui.small(tr!("复制和重命名使用上方目标 ID。依赖包含地图内触发器、标签、小队、脚本和特遣部队；所属方、变量和固定任务定义共享。"));
        }
        if matches!(self.kind, Kind::Script | Kind::TaskForce) {
            forms::slots(
                ui,
                self.kind,
                &mut self.draft,
                editor.document().unwrap(),
                scene,
                &mut self.pick,
                &mut self.message,
            );
        }
        let mut keys: Vec<_> = self.draft.keys().cloned().collect();
        if self.kind == Kind::Trigger {
            keys.sort_by_key(|key| match key.as_str() {
                "Triggers" => 0,
                "Events" => 1,
                _ => 2,
            });
        }
        let mut new_related = None;
        let mut open_related = None;
        for key in keys {
            if matches!(self.kind, Kind::Script | Kind::TaskForce) && key.parse::<usize>().is_ok() {
                continue;
            }
            let locate = self.field_target.as_ref() == Some(&key);
            let field = ui.push_id(&key, |ui| {
                if locate {
                    ui.colored_label(egui::Color32::YELLOW, tr!("诊断字段：{key}", key = key));
                }
                let value = self.draft.get_mut(&key).unwrap();
                if self.kind == Kind::Global {
                    ui.label(tr!("编辑注释"));
                    ui.text_edit_singleline(value);
                } else if self.kind == Kind::Basic
                    && super::campaign_ui::basic_field(ui, &key, value, scene)
                {
                } else if self.kind == Kind::AiTrigger && key == "AITriggerTypesEnable" {
                    ai_forms::enable(ui, value);
                } else if self.kind == Kind::AiTrigger && key == "AITriggerTypes" {
                    ai_forms::form(ui, value, editor.document().unwrap(), scene);
                } else if self.kind == Kind::Trigger && matches!(key.as_str(), "Events" | "Actions")
                {
                    list_editor(
                        ui,
                        &key,
                        value,
                        editor.document().unwrap(),
                        scene,
                        &mut self.pick,
                    );
                } else if self.kind == Kind::Trigger && key == "Triggers" {
                    csv_form(
                        ui,
                        value,
                        &[
                            "House",
                            "链接 Trigger",
                            tr!("名称"),
                            tr!("禁用 (0/1)"),
                            tr!("简单"),
                            tr!("普通"),
                            tr!("困难"),
                            tr!("占领转移"),
                        ],
                        editor.document().unwrap(),
                        &scene.mission_definitions,
                    );
                } else if self.kind == Kind::Tag {
                    csv_form(
                        ui,
                        value,
                        &[tr!("重复方式"), tr!("名称"), "Trigger"],
                        editor.document().unwrap(),
                        &scene.mission_definitions,
                    );
                } else {
                    if self.kind == Kind::Team && key == "Waypoint" {
                        let p = mission::schema::Parameter {
                            index: 0,
                            label: tr!("起始航点"),
                            kind: mission::schema::ParameterKind::Waypoint { letters: true },
                        };
                        if forms::parameter(ui, p, value, editor.document().unwrap(), scene) {
                            self.pick = Some(forms::Pick {
                                key: key.clone(),
                                row: None,
                                index: 0,
                                kind: p.kind,
                            });
                        }
                    } else {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(crate::labels::field(&key)).on_hover_text(&key);
                            reference_input(
                                ui,
                                &key,
                                value,
                                editor.document().unwrap(),
                                &scene.mission_definitions,
                            );
                        });
                    }
                }
            });
            if self.kind == Kind::Team {
                let target = match key.as_str() {
                    "Script" => Some(Kind::Script),
                    "TaskForce" => Some(Kind::TaskForce),
                    "Tag" => Some(Kind::Tag),
                    _ => None,
                };
                if let Some(kind) = target {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(format!(
                                "{}{}",
                                tr!("新建"),
                                crate::i18n::text(kind.label())
                            ))
                            .clicked()
                        {
                            new_related = Some((
                                mission::inline::Slot {
                                    source_kind: self.kind,
                                    source_id: self.selected.clone(),
                                    field: key.clone(),
                                    row: None,
                                    index: 0,
                                },
                                kind,
                            ));
                        }
                        if let Some(value) = self
                            .draft
                            .get(&key)
                            .filter(|value| !value.is_empty() && value.as_str() != "<none>")
                            && ui.button(tr!("打开关联定义")).clicked()
                        {
                            open_related = Some((kind, value.clone()));
                        }
                    });
                }
            }
            if locate {
                field.response.scroll_to_me(Some(egui::Align::Center));
                self.field_target = None;
            }
        }
        if let Some((slot, kind)) = new_related {
            self.begin_inline_creation(editor, scene, slot, kind);
        }
        if let Some((kind, id)) = open_related {
            self.open_parameter_definition(editor, scene, kind, id);
            return;
        }
        if self.kind.section_definition() {
            ui.horizontal_wrapped(|ui| {
                ui.text_edit_singleline(&mut self.new_key)
                    .accessible_name(tr!("新字段名称"));
                if ui.button(tr!("添加字段")).clicked() && !self.new_key.is_empty() {
                    self.draft.entry(self.new_key.clone()).or_default();
                    self.new_key.clear();
                }
            });
            ui.small(tr!(
                "清空字段并结束输入会删除该字段；未改动字段和未知字节保持原样。"
            ));
        }
        if self.dirty() {
            ui.small(tr!("正在编辑；完成或取消本次输入后可切换记录。"));
        }
        if self.kind == Kind::Tag {
            if let Some(at) = cell
                && ui
                    .add_enabled(
                        !self.dirty() && !editor.gesture_active(),
                        egui::Button::new(tr!(
                            "绑定当前格 {arg0},{arg1}",
                            arg0 = at[0],
                            arg1 = at[1]
                        )),
                    )
                    .on_disabled_hover_text(tr!("请先完成或取消当前任务输入，并完成当前一笔。"))
                    .clicked()
            {
                let selected = self.selected.clone();
                match editor.edit_document(scene, "绑定格子标签", |doc| {
                    mission::bind_cell(doc, at, &selected)
                }) {
                    Ok(()) => {
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
            if let Some(id) = editor.selected
                && ui
                    .add_enabled(
                        !self.dirty()
                            && !editor.gesture_active()
                            && !editor.object_properties_dirty(),
                        egui::Button::new(tr!("绑定当前选中对象")),
                    )
                    .on_disabled_hover_text(tr!(
                        "请先完成或取消当前任务和属性输入，并完成当前一笔。"
                    ))
                    .clicked()
            {
                let selected = self.selected.clone();
                let result = editor.edit_document(scene, "绑定对象标签", |doc| {
                    let r = doc
                        .records()
                        .get(&id)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!(tr!("对象不存在")))?;
                    let col = match r.section.as_str() {
                        "Structures" => 6,
                        "Infantry" => 8,
                        "Units" | "Aircraft" => 7,
                        _ => anyhow::bail!(tr!("该对象不支持 Tag")),
                    };
                    doc.set(
                        crate::document::Target::Record(id),
                        Some(Value::Record(r.patched(&[(col, selected)])?)),
                    )
                });
                match result {
                    Ok(()) => {
                        self.load(editor);
                    }
                    Err(e) => self.message = format!("{e:#}"),
                }
            }
        }
    }
}
fn reference_input(
    ui: &mut egui::Ui,
    key: &str,
    value: &mut String,
    doc: &ra2_map_document::document::MapDocument,
    definitions: &Arc<mission::ExternalDefinitions>,
) {
    let kind = match key {
        "House" | "Player" => Some(Kind::House),
        "Script" => Some(Kind::Script),
        "TaskForce" => Some(Kind::TaskForce),
        "Trigger" | "链接 Trigger" => Some(Kind::Trigger),
        "Tag" => Some(Kind::Tag),
        _ => None,
    };
    let width = (ui.available_width() - if kind.is_some() { 84. } else { 0. }).clamp(70., 220.);
    let choices = kind
        .map(|kind| choices::references(ui.ctx(), kind, doc, definitions))
        .unwrap_or_default();
    crate::completion::reference(
        ui,
        ui.make_persistent_id((key, "text")),
        value,
        &choices,
        crate::labels::field(key),
        width,
    );
    if kind.is_some() {
        egui::ComboBox::from_id_salt(key)
            .selected_text(tr!("选择"))
            .width(70.)
            .show_ui(ui, |ui| {
                for (id, label) in choices.iter() {
                    ui.selectable_value(value, id.clone(), label);
                }
            });
    }
}
fn csv_form(
    ui: &mut egui::Ui,
    value: &mut String,
    labels: &[&str],
    doc: &ra2_map_document::document::MapDocument,
    definitions: &Arc<mission::ExternalDefinitions>,
) {
    let mut fields = mission::csv(value);
    let mut changed = false;
    for (i, label) in labels.iter().enumerate().take(fields.len()) {
        let before = fields[i].clone();
        ui.push_id(i, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add_sized(
                    [96., 28.],
                    egui::Label::new(crate::labels::field(label)).halign(egui::Align::Min),
                )
                .on_hover_text(*label);
                reference_input(ui, label, &mut fields[i], doc, definitions);
            });
        });
        changed |= before != fields[i];
    }
    if changed {
        *value = fields.join(",");
    }
    egui::CollapsingHeader::new(tr!("原始 CSV")).show(ui, |ui| {
        ui.text_edit_singleline(value)
            .accessible_name(tr!("原始 CSV"));
    });
}
fn list_editor(
    ui: &mut egui::Ui,
    key: &str,
    value: &mut String,
    doc: &ra2_map_document::document::MapDocument,
    scene: &MapScene,
    pick: &mut Option<forms::Pick>,
) {
    let event = key == "Events";
    if let Ok(mut rows) = mission::decode_list(value, event) {
        let before = rows.clone();
        let count = rows.len();
        let mut remove = None;
        let mut movement = None;
        let mut copy = None;
        if rows.is_empty() {
            ui.weak(if event {
                tr!("尚无触发条件，请添加事件。")
            } else {
                tr!("尚无执行动作，请添加动作。")
            });
        }
        for (i, row) in rows.iter_mut().enumerate() {
            ui.push_id(i, |ui| {
                egui::Frame::new()
                    .fill(crate::ui_theme::SURFACE)
                    .inner_margin(10)
                    .corner_radius(5)
                    .show(ui, |ui| {
                        ui.set_width((ui.available_width() - 2.).max(180.));
                        ui.horizontal_wrapped(|ui| {
                            ui.weak(format!("{}.", i + 1));
                            let current = row[0].parse().unwrap_or(-1);
                            let title = mission::schema::opcode(event, current).map_or_else(
                                || format!("{} {}", tr!("原始 ID"), row[0]),
                                |s| format!("{} · {}", s.id, crate::i18n::text(s.name)),
                            );
                            if let Some(opcode) =
                                trigger_workspace::opcode_picker(ui, event, &title, Some(current))
                                && opcode != current
                            {
                                *row = mission::schema::row(event, opcode).unwrap();
                            }
                            if ui
                                .add_enabled(
                                    i > 0,
                                    egui::Button::new("↑")
                                        .min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                                )
                                .on_hover_text(tr!("上移"))
                                .clicked()
                            {
                                movement = Some((i, i - 1));
                            }
                            if ui
                                .add_enabled(
                                    i + 1 < count,
                                    egui::Button::new("↓")
                                        .min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                                )
                                .on_hover_text(tr!("下移"))
                                .clicked()
                            {
                                movement = Some((i, i + 1));
                            }
                            if ui
                                .add_enabled(count < 40, egui::Button::new(tr!("复制")))
                                .clicked()
                            {
                                copy = Some(i);
                            }
                            if ui
                                .add(
                                    egui::Button::new("×")
                                        .min_size(egui::vec2(CONTROL_HEIGHT, CONTROL_HEIGHT)),
                                )
                                .on_hover_text(tr!("删除此项"))
                                .clicked()
                            {
                                remove = Some(i);
                            }
                        });
                        if let Some(spec) =
                            mission::schema::opcode(event, row[0].parse().unwrap_or(-1))
                        {
                            if row[1].parse::<i32>().ok() == Some(spec.parameter_type) {
                                ui.small(crate::i18n::text(spec.hint));
                                for parameter in spec.parameters {
                                    if let Some(v) = row.get_mut(parameter.index)
                                        && forms::parameter(ui, *parameter, v, doc, scene)
                                    {
                                        *pick = Some(forms::Pick {
                                            key: key.into(),
                                            row: Some(i),
                                            index: parameter.index,
                                            kind: parameter.kind,
                                        });
                                    }
                                }
                            } else {
                                ui.colored_label(
                                    egui::Color32::YELLOW,
                                    tr!("参数类型与已核对 schema 不同，保留原文。"),
                                );
                                if ui.button(tr!("重建标准参数")).clicked() {
                                    *row = mission::schema::row(event, spec.id).unwrap();
                                }
                            }
                        } else {
                            ui.weak(tr!("未知扩展指令，保留所有原始字段。"));
                        }
                        egui::CollapsingHeader::new(tr!("全部原始字段")).show(ui, |ui| {
                            for (col, token) in row.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    ui.label(tr!("字段 {col}", col = col));
                                    ui.text_edit_singleline(token)
                                        .accessible_name(tr!("字段 {col}", col = col));
                                });
                            }
                        });
                    });
            });
        }
        if let Some(i) = remove {
            rows.remove(i);
        }
        if let Some((a, b)) = movement
            && a < rows.len()
            && b < rows.len()
        {
            rows.swap(a, b);
        }
        if let Some(i) = copy
            && rows.len() < 40
        {
            rows.insert(i + 1, rows[i].clone());
        }
        ui.add_enabled_ui(rows.len() < 40, |ui| {
            ui.push_id("add-opcode", |ui| {
                if let Some(opcode) = trigger_workspace::opcode_picker(
                    ui,
                    event,
                    if event {
                        tr!("＋ 添加事件")
                    } else {
                        tr!("＋ 添加动作")
                    },
                    None,
                ) {
                    rows.push(mission::schema::row(event, opcode).unwrap());
                }
            });
        });
        if rows != before {
            *value = mission::encode_list(&rows);
        }
    } else {
        ui.colored_label(
            egui::Color32::YELLOW,
            tr!("存在扩展或无法识别的字段，保留原文。"),
        );
    }
    egui::CollapsingHeader::new(tr!("原文（含数量字段）")).show(ui, |ui| {
        ui.text_edit_singleline(value)
            .accessible_name(tr!("原文（含数量字段）"));
    });
}
/// Include removed slots and recover legacy tokens moved between list keys.
fn draft_changes(
    original: &BTreeMap<String, Vec<u8>>,
    draft: &BTreeMap<String, String>,
) -> Vec<(String, Vec<u8>)> {
    let mut changes = Vec::new();
    for (key, bytes) in original {
        if !draft.contains_key(key) {
            changes.push((key.clone(), Vec::new()));
        } else if String::from_utf8_lossy(bytes) == draft[key] {
            continue;
        }
    }
    for (key, value) in draft {
        if original
            .get(key)
            .is_some_and(|b| String::from_utf8_lossy(b) == value.as_str())
        {
            continue;
        }
        let bytes = if key.parse::<usize>().is_ok() {
            let tokens: Vec<_> = original
                .iter()
                .filter(|(k, _)| k.parse::<usize>().is_ok())
                .flat_map(|(_, v)| v.split(|b| *b == b','))
                .collect();
            value
                .split(',')
                .map(|v| {
                    tokens
                        .iter()
                        .find(|b| String::from_utf8_lossy(b).trim() == v.trim())
                        .map_or_else(|| v.as_bytes().to_vec(), |b| b.to_vec())
                })
                .collect::<Vec<_>>()
                .join(&b',')
        } else {
            preserve_csv(original.get(key).map(Vec::as_slice), value)
        };
        changes.push((key.clone(), bytes));
    }
    changes
}
/// Editing a known CSV column must not transcode an untouched legacy-byte tail.
fn preserve_csv(original: Option<&[u8]>, draft: &str) -> Vec<u8> {
    let Some(original) = original else {
        return draft.as_bytes().to_vec();
    };
    let raw: Vec<_> = original.split(|b| *b == b',').collect();
    let edited: Vec<_> = draft.split(',').collect();
    if raw.len() != edited.len() {
        return edited
            .iter()
            .map(|b| {
                raw.iter()
                    .find(|a| String::from_utf8_lossy(a).trim() == b.trim())
                    .map_or_else(|| b.as_bytes().to_vec(), |a| a.to_vec())
            })
            .collect::<Vec<_>>()
            .join(&b',');
    }
    raw.iter()
        .zip(edited)
        .map(|(a, b)| {
            if String::from_utf8_lossy(a).trim() == b.trim() {
                a.to_vec()
            } else {
                raw.iter()
                    .find(|candidate| String::from_utf8_lossy(candidate).trim() == b.trim())
                    .map_or_else(|| b.as_bytes().to_vec(), |candidate| candidate.to_vec())
            }
        })
        .collect::<Vec<_>>()
        .join(&b',')
}
#[cfg(test)]
mod tests;
