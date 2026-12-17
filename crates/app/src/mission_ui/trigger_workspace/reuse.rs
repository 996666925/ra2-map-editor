//! The same reviewed import path powers files and the personal template library.
use super::library::{self, Entry, Store};
use super::*;
use mission::portable::{ExternalKind, ExternalRef, Options, Package};
#[derive(Default)]
pub(super) struct State {
    pub store: Store,
    entries: Vec<Entry>,
    scanned: bool,
    invalid: usize,
    query: String,
    pub name: String,
    pub package: Option<Package>,
    options: Options,
    mapping_drafts: std::collections::BTreeMap<ExternalRef, String>,
    document: Option<u64>,
    pub message: String,
    deleting: Option<String>,
}
pub(super) enum Action {
    Export,
    SaveTemplate(String),
    Import(Package, Box<Options>),
}
impl State {
    fn scan(&mut self) {
        match self.store.list() {
            Ok((entries, invalid)) => {
                self.entries = entries;
                self.invalid = invalid;
            }
            Err(error) => self.message = format!("{error:#}"),
        }
        self.scanned = true;
    }
    pub fn load(&mut self, bytes: &[u8]) -> anyhow::Result<()> {
        let package = Package::from_bytes(bytes)?;
        self.package = Some(package);
        self.options = Options::default();
        self.mapping_drafts.clear();
        self.message.clear();
        Ok(())
    }
    pub fn save(&mut self, name: &str, package: &Package) -> anyhow::Result<()> {
        self.store.save(name, &package.to_bytes()?)?;
        self.scan();
        self.message = tr!("已保存到个人模板库。").into();
        Ok(())
    }
}
pub(super) fn show(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    scene: &MapScene,
    state: &mut State,
    has_current: bool,
) -> Option<Action> {
    if state.document != Some(doc.id) {
        state.options = Options::default();
        state.mapping_drafts.clear();
        state.document = Some(doc.id);
    }
    state.options.external_definitions = scene.mission_definitions.as_ref().clone();
    if !state.scanned {
        state.scan();
    }
    let mut action = None;
    ui.strong(tr!("跨地图复用与个人模板"));
    ui.small(tr!(
        "逻辑包包含本地图逻辑依赖，不包含地图对象或格子绑定。导入前必须确认外部引用。"
    ));
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(has_current, egui::Button::new(tr!("导出当前逻辑包…")))
            .clicked()
        {
            action = Some(Action::Export);
        }
        if ui.button(tr!("打开逻辑包…")).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(tr!("触发器逻辑包"), &["r2logic", "json"])
                .pick_file()
            && let Err(error) = library::read_limited(&path).and_then(|bytes| state.load(&bytes))
        {
            state.message = format!("{error:#}");
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!("模板名称"));
        ui.text_edit_singleline(&mut state.name)
            .accessible_name(tr!("模板名称"));
        if ui
            .add_enabled(
                has_current && !state.name.trim().is_empty(),
                egui::Button::new(tr!("保存当前逻辑为模板")),
            )
            .clicked()
        {
            action = Some(Action::SaveTemplate(state.name.clone()));
        }
    });
    ui.small(tr!("模板保存在本机用户数据目录，不写入地图。"));
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.text_edit_singleline(&mut state.query)
            .accessible_name(tr!("搜索个人模板"));
        if ui.button(tr!("刷新模板库")).clicked() {
            state.scan();
        }
    });
    if state.invalid > 0 {
        ui.colored_label(
            egui::Color32::YELLOW,
            tr!(
                "已跳过 {count} 个损坏或不支持的模板文件。",
                count = state.invalid
            ),
        );
    }
    let query = state.query.to_lowercase();
    let mut load = None;
    let mut remove = None;
    egui::ScrollArea::vertical()
        .id_salt("personal-trigger-templates")
        .max_height(140.)
        .min_scrolled_height(0.)
        .show(ui, |ui| {
            for entry in state
                .entries
                .iter()
                .filter(|entry| entry.name.to_lowercase().contains(&query))
            {
                ui.push_id(&entry.id, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(&entry.name);
                        if ui.button(tr!("预览模板")).clicked() {
                            load = Some(entry.id.clone());
                        }
                        if ui.button(tr!("删除模板")).clicked() {
                            state.deleting = Some(entry.id.clone());
                        }
                        if state.deleting.as_ref() == Some(&entry.id) {
                            if ui.button(tr!("确认删除模板")).clicked() {
                                remove = Some(entry.id.clone());
                            }
                            if ui.button(tr!("取消")).clicked() {
                                state.deleting = None;
                            }
                        }
                    });
                });
            }
        });
    if let Some(id) = load
        && let Err(error) = state.store.read(&id).and_then(|bytes| state.load(&bytes))
    {
        state.message = format!("{error:#}");
    }
    if let Some(id) = remove {
        let result = state
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or_else(|| anyhow::anyhow!("Template list changed; refresh the library"))
            .and_then(|entry| state.store.remove_checked(&id, &entry.file_sha256));
        match result {
            Ok(()) => {
                state.deleting = None;
                state.scan();
            }
            Err(error) => state.message = format!("{error:#}"),
        }
    }
    if let Some(package) = state.package.as_ref() {
        ui.separator();
        ui.strong(format!("{} · {}", tr!("导入预览"), package.name()));
        ui.small(tr!("只创建新定义，不覆盖目标地图的同名或同 ID 记录。"));
        ui.small(tr!(
            "规则类型、声音和文本等资源不随包复制，请确认目标安装资源兼容。"
        ));
        match package.preview(doc, &state.options) {
            Ok(preview) => {
                ui.label(tr!(
                    "将创建 {count} 个定义。",
                    count = preview.allocations.len()
                ));
                egui::CollapsingHeader::new(tr!("查看 ID 分配")).show(ui, |ui| {
                    for item in &preview.allocations {
                        ui.label(format!(
                            "{}: {} → {}",
                            crate::i18n::text(Kind::from(item.kind).label()),
                            item.source,
                            item.target
                        ));
                    }
                });
                for requirement in &preview.requirements {
                    mapping(
                        ui,
                        doc,
                        scene,
                        requirement,
                        &mut state.options,
                        &mut state.mapping_drafts,
                    );
                }
                // Re-evaluate after an edited mapping before enabling import.
                let checked = package.preview(doc, &state.options);
                let ready = checked
                    .as_ref()
                    .is_ok_and(|p| p.unresolved.is_empty() && p.issues.is_empty());
                if let Ok(checked) = &checked {
                    for issue in &checked.issues {
                        ui.colored_label(egui::Color32::YELLOW, &issue.message);
                    }
                }
                if !ready {
                    ui.small(tr!("请逐项选择外部引用；有未解决项时不能导入。"));
                }
                if ui
                    .add_enabled(ready, egui::Button::new(tr!("导入为新触发器")))
                    .clicked()
                {
                    action = Some(Action::Import(
                        package.clone(),
                        Box::new(state.options.clone()),
                    ));
                }
            }
            Err(error) => {
                ui.colored_label(egui::Color32::LIGHT_RED, format!("{error:#}"));
            }
        }
    }
    if !state.message.is_empty() {
        ui.label(&state.message);
    }
    action
}
fn mapping(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    scene: &MapScene,
    reference: &ExternalRef,
    options: &mut Options,
    drafts: &mut std::collections::BTreeMap<ExternalRef, String>,
) {
    ui.push_id(format!("{:?}/{}", reference.kind, reference.id), |ui| {
        let (label, candidates) = match &reference.kind {
            ExternalKind::Mission(kind) => {
                let kind = Kind::from(*kind);
                let mut values =
                    choices::references(ui.ctx(), kind, doc, &scene.mission_definitions)
                        .as_ref()
                        .clone();
                if kind == Kind::House {
                    for house in ["Neutral", "Special"] {
                        if !values.iter().any(|(id, _)| id == house) {
                            values.push((house.into(), house.into()));
                        }
                    }
                }
                (crate::i18n::text(kind.label()).to_owned(), values)
            }
            ExternalKind::Waypoint { letters } => (
                tr!("航点").into(),
                choices::get(
                    ui.ctx(),
                    mission::schema::ParameterKind::Waypoint { letters: *letters },
                    doc,
                    scene,
                )
                .as_ref()
                .clone(),
            ),
            ExternalKind::Country => (
                tr!("国家").into(),
                choices::get(
                    ui.ctx(),
                    mission::schema::ParameterKind::Country,
                    doc,
                    scene,
                )
                .as_ref()
                .clone(),
            ),
            ExternalKind::Type { registry } => {
                let values = scene
                    .catalog
                    .object_types
                    .iter()
                    .filter(|(key, _)| {
                        registry.is_empty()
                            || *key == registry
                            || registry == "Foot"
                                && matches!(key.as_str(), "Infantry" | "Units" | "Aircraft")
                    })
                    .flat_map(|(_, ids)| ids.iter().map(|id| (id.clone(), id.clone())))
                    .collect();
                (tr!("成员类型").into(), values)
            }
            ExternalKind::Resource { name } => (name.clone(), Vec::new()),
        };
        ui.label(format!("{label}: {}", reference.id));
        let mut value = drafts
            .get(reference)
            .or_else(|| options.remaps.get(reference))
            .cloned()
            .unwrap_or_default();
        let previous = value.clone();
        let mut confirmed = options.remaps.contains_key(reference);
        ui.horizontal_wrapped(|ui| {
            crate::completion::reference(
                ui,
                ui.make_persistent_id("mapping"),
                &mut value,
                &candidates,
                tr!("目标引用"),
                180.,
            );
            if value != previous {
                confirmed = false;
            }
            if !candidates.is_empty() {
                egui::ComboBox::from_id_salt("mapping-choices")
                    .selected_text(tr!("选择…"))
                    .show_ui(ui, |ui| {
                        crate::mission_ui::picker_spacing(ui);
                        for (id, label) in &candidates {
                            if ui
                                .selectable_value(&mut value, id.clone(), label)
                                .on_hover_text(label)
                                .changed()
                            {
                                confirmed = true;
                            }
                        }
                    });
            }
            if ui.button(tr!("沿用原值")).clicked() {
                value = reference.id.clone();
                confirmed = true;
            }
            if ui.button(tr!("确认映射")).clicked() {
                confirmed = true;
            }
        });
        drafts.insert(reference.clone(), value.clone());
        if !confirmed || value.trim().is_empty() {
            options.remaps.remove(reference);
        } else if confirmed {
            options.remaps.insert(reference.clone(), value);
        }
    });
}
