mod bots;
mod vscode;
mod watch;

use crate::{editing::Editor, i18n::tr};
use anyhow::{Context, Result};
use eframe::egui;
use ra2_map_document::document::{MapDocument, PreparedReplacement};
use ra2_map_io::{
    mission_project::{self, BuiltModule, ProjectKind, ProjectLanguage},
    wasm_mission::{self, ModuleKind},
};
use ra2_map_scene::map::MapScene;
use std::{
    path::{Component, Path, PathBuf},
    sync::{Arc, mpsc},
};

use watch::{Source, SourceWatch};

struct PreparedModule {
    replacement: PreparedReplacement,
    sources: Vec<(ModuleKind, Option<Source>)>,
}

enum ModuleUpdate {
    Import(PathBuf),
    Reload(Source),
    Remove,
}

struct EmbeddedModules {
    revision: (u64, u64),
    modules: [Result<Option<Vec<u8>>>; 2],
}

#[derive(Default)]
pub(super) struct WasmMissionUi {
    pub(super) open: bool,
    message: String,
    bot_check: bots::BotCheck,
    creating_project: bool,
    project_name: String,
    project_language: ProjectLanguage,
    create_worker: Option<mpsc::Receiver<Result<(PathBuf, ProjectLanguage)>>>,
    project_parent: Option<PathBuf>,
    project_message: String,
    selected_project: Option<PathBuf>,
    selected_project_kind: Option<ProjectKind>,
    build_worker: Option<mpsc::Receiver<Result<Vec<BuiltModule>>>>,
    embed_after_build: Option<u64>,
    embedded: Option<EmbeddedModules>,
    worker: Option<mpsc::Receiver<Result<PreparedModule>>>,
    sources: SourceWatch,
    reimporting: bool,
    reload_error: String,
}

impl WasmMissionUi {
    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: Option<&MapScene>,
    ) {
        self.bot_check.poll(ctx, &editor.play_options.ai_bot);
        self.poll_create();
        self.poll(editor, scene);
        self.poll_build(ctx, editor, scene);
        self.sources
            .sync_document(editor.doc.as_ref().filter(|_| scene.is_some()));
        self.sources.poll(ctx);
        if !self.open {
            self.reimport_prompt(ctx, editor, scene);
            return;
        }
        let mut open = self.open;
        let mut window =
            crate::ui_theme::window(ctx, tr!("扩展系统"), "wasm-mission", egui::vec2(480., 320.));
        if self.creating_project {
            let available_height = (ctx.content_rect().shrink(12.).height() - 54.).max(160.);
            window = window.min_height(420_f32.min(available_height));
        }
        window.open(&mut open).vscroll(true).show(ctx, |ui| {
            self.project_controls(ui, ctx, editor, scene);
            ui.separator();
            if let Some(doc) = editor.doc.as_ref().filter(|_| scene.is_some()) {
                let revision = (doc.id, doc.edit_revision());
                if self
                    .embedded
                    .as_ref()
                    .is_none_or(|entry| entry.revision != revision)
                {
                    let bytes = doc.snapshot().bytes();
                    let modules = [ModuleKind::Rules, ModuleKind::Ui].map(|kind| match &bytes {
                        Ok(bytes) => wasm_mission::extract_kind(kind, bytes),
                        Err(error) => Err(anyhow::anyhow!("{error:#}")),
                    });
                    self.embedded = Some(EmbeddedModules { revision, modules });
                }
                let mut update = None;
                let can_update = self.worker.is_none() && self.embed_after_build.is_none();
                for (kind, embedded) in [ModuleKind::Rules, ModuleKind::Ui]
                    .into_iter()
                    .zip(&self.embedded.as_ref().unwrap().modules)
                {
                    ui.push_id(kind.as_str(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.monospace(kind.file_name());
                            match embedded {
                                Ok(Some(module)) => {
                                    ui.label(tr!("{arg0} 字节", arg0 = module.len()));
                                }
                                Ok(None) => {
                                    ui.weak(tr!("未嵌入扩展"));
                                }
                                Err(_) => {}
                            }
                            ui.add_enabled_ui(can_update, |ui| {
                                if ui.button(tr!("导入…")).clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("WebAssembly", &["wasm"])
                                        .pick_file()
                                {
                                    update = Some((kind, Some(path)));
                                }
                                if let Ok(Some(module)) = embedded
                                    && ui.button(tr!("导出…")).clicked()
                                    && let Some(path) = rfd::FileDialog::new()
                                        .add_filter("WebAssembly", &["wasm"])
                                        .set_file_name(kind.file_name())
                                        .save_file()
                                {
                                    self.message = match std::fs::write(path, module) {
                                        Ok(()) => tr!("已导出 {arg0}", arg0 = kind.file_name()),
                                        Err(error) => error.to_string(),
                                    };
                                }
                                if !matches!(embedded, Ok(None)) && ui.button(tr!("移除")).clicked()
                                {
                                    update = Some((kind, None));
                                }
                            });
                        });
                        if let Err(error) = embedded {
                            ui.label(format!("{error:#}"));
                        }
                    });
                }
                if let Some((kind, path)) = update {
                    self.begin(ctx, doc, kind, path);
                }
            } else {
                ui.weak(tr!("未打开地图"));
                // Keep all module types in one list even without a map. Only the
                // map-backed rows need a document; the external AI stays usable.
                ui.add_enabled_ui(false, |ui| {
                    for kind in [ModuleKind::Rules, ModuleKind::Ui] {
                        ui.horizontal_wrapped(|ui| {
                            ui.monospace(kind.file_name());
                            let _ = ui.button(tr!("导入…"));
                        });
                    }
                });
            }
            self.bot_check.controls(ui, &mut editor.play_options.ai_bot);
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
        });
        self.open = open;
        self.reimport_prompt(ctx, editor, scene);
    }

    fn reimport_prompt(&mut self, ctx: &egui::Context, editor: &Editor, scene: Option<&MapScene>) {
        if self.worker.is_some() || self.embed_after_build.is_some() {
            return;
        }
        let Some(doc) = editor.doc.as_ref().filter(|_| scene.is_some()) else {
            return;
        };
        let Some(source) = self.sources.pending() else {
            return;
        };
        let mut reload = false;
        let mut dismiss = false;
        let modal = crate::ui_theme::modal(ctx, "wasm-source-changed", |ui| {
            ui.set_max_width((ctx.content_rect().width() - 48.).clamp(120., 440.));
            ui.heading(tr!("扩展文件已修改"));
            ui.label(tr!(
                "{arg0} 已修改，是否重新导入？",
                arg0 = source.kind.file_name()
            ));
            ui.add(egui::Label::new(source.path.display().to_string()).wrap());
            if !self.reload_error.is_empty() {
                ui.label(&self.reload_error);
            }
            ui.horizontal(|ui| {
                reload = ui.button(tr!("重新导入")).clicked();
                dismiss = ui.button(tr!("暂不导入")).clicked();
            });
        });
        if reload {
            // Import precisely the stable version the user confirmed. Later writes are detected again.
            self.begin_update(ctx, doc, source.kind, ModuleUpdate::Reload(source));
        } else if dismiss || modal.should_close() {
            self.sources.dismiss(source.kind);
            self.reload_error.clear();
        }
    }

    fn project_controls(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        editor: &Editor,
        scene: Option<&MapScene>,
    ) {
        ui.strong(tr!("项目"));
        let embed_target = editor
            .doc
            .as_ref()
            .filter(|_| scene.is_some())
            .map(|doc| doc.id);
        ui.add_enabled_ui(
            self.build_worker.is_none() && self.create_worker.is_none(),
            |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add(egui::Button::new(tr!("新建项目…")).selected(self.creating_project))
                        .clicked()
                    {
                        self.creating_project = !self.creating_project;
                    }
                    if ui.button(tr!("打开项目…")).clicked()
                        && let Some(path) = rfd::FileDialog::new().pick_folder()
                    {
                        match mission_project::project_type(&path) {
                            Ok(kind) => {
                                self.selected_project = Some(path);
                                self.selected_project_kind = Some(kind);
                                self.creating_project = false;
                                self.project_message.clear();
                            }
                            Err(error) => {
                                self.project_message =
                                    tr!("无法打开项目：{arg0}", arg0 = format!("{error:#}"));
                            }
                        }
                    }
                    let selected = self.selected_project.clone();
                    if ui
                        .add_enabled(selected.is_some(), egui::Button::new(tr!("打开 VS Code")))
                        .on_hover_text(tr!("在 VS Code 中打开当前扩展项目（需要已安装 VS Code）"))
                        .clicked()
                        && let Some(path) = selected.as_ref()
                    {
                        match vscode::open_project(path) {
                            Ok(()) => self.project_message.clear(),
                            Err(error) => {
                                self.project_message =
                                    tr!("无法打开 VS Code：{arg0}", arg0 = format!("{error:#}"));
                            }
                        }
                    }
                    if ui
                        .add_enabled(selected.is_some(), egui::Button::new(tr!("构建")))
                        .clicked()
                        && let Some(path) = selected.as_ref()
                    {
                        self.begin_build(ctx, path.clone(), None);
                    }
                    if ui
                        .add_enabled(
                            selected.is_some() && embed_target.is_some() && self.worker.is_none(),
                            egui::Button::new(tr!("构建并嵌入")),
                        )
                        .clicked()
                        && let Some(path) = selected
                    {
                        self.begin_build(ctx, path, embed_target);
                    }
                });
                if self.creating_project {
                    egui::Frame::new()
                        .fill(crate::ui_theme::BACKGROUND)
                        .stroke(egui::Stroke::new(1., crate::ui_theme::BORDER))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| self.create_project_controls(ui, ctx));
                }
            },
        );
        if let Some(path) = &self.selected_project {
            ui.add(
                egui::Label::new(
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy(),
                )
                .truncate(),
            )
            .on_hover_text(path.display().to_string());
            if let Some(kind) = self.selected_project_kind {
                for module in kind.modules() {
                    ui.monospace(module.file_name());
                }
            }
        } else if !self.creating_project {
            ui.weak(tr!("未选择项目"));
        }
        if !self.project_message.is_empty() {
            ui.label(&self.project_message);
        }
    }

    fn create_project_controls(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let labels = [tr!("项目语言"), tr!("项目名称"), tr!("项目位置")];
        let font = egui::TextStyle::Body.resolve(ui.style());
        let label_width = labels
            .iter()
            .map(|label| {
                ui.painter()
                    .layout_no_wrap(label.to_string(), font.clone(), crate::ui_theme::MUTED)
                    .size()
                    .x
            })
            .fold(0., f32::max);
        let field_width = (ui.available_width() - label_width - 12.).max(80.);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(12., 8.);
            let label = |ui: &mut egui::Ui, text| {
                ui.add_sized(
                    [label_width, 30.],
                    egui::Label::new(egui::RichText::new(text).color(crate::ui_theme::MUTED))
                        .halign(egui::Align::Min),
                )
            };
            ui.horizontal(|ui| {
                let language_label = label(ui, labels[0]);
                egui::ComboBox::from_id_salt("extension-project-language")
                    .width(field_width)
                    .selected_text(match self.project_language {
                        ProjectLanguage::CSharp => "C#",
                        ProjectLanguage::TypeScript => "TS",
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.project_language,
                            ProjectLanguage::CSharp,
                            "C#",
                        );
                        ui.selectable_value(
                            &mut self.project_language,
                            ProjectLanguage::TypeScript,
                            "TS",
                        );
                    })
                    .response
                    .labelled_by(language_label.id);
            });
            ui.horizontal(|ui| {
                let name_label = label(ui, labels[1]);
                ui.add_sized(
                    [field_width, 30.],
                    egui::TextEdit::singleline(&mut self.project_name),
                )
                .labelled_by(name_label.id);
            });
            ui.horizontal(|ui| {
                label(ui, labels[2]);
                ui.allocate_ui_with_layout(
                    egui::vec2(field_width, 30.),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        let browse = tr!("浏览…");
                        let browse_width = ui
                            .painter()
                            .layout_no_wrap(browse.to_owned(), font.clone(), crate::ui_theme::TEXT)
                            .size()
                            .x
                            + ui.spacing().button_padding.x * 2.
                            + 2.;
                        let path_width =
                            (field_width - browse_width - ui.spacing().item_spacing.x).max(0.);
                        let path = self
                            .project_parent
                            .as_ref()
                            .map(|parent| parent.display().to_string());
                        let frame = egui::Frame::new()
                            .fill(crate::ui_theme::SURFACE)
                            .stroke(egui::Stroke::new(1., crate::ui_theme::BORDER))
                            .corner_radius(5)
                            .inner_margin(egui::Margin::symmetric(8, 0));
                        let inner_width = (path_width - frame.total_margin().sum().x).max(0.);
                        frame.show(ui, |ui| {
                            ui.add_sized(
                                [inner_width, 28.],
                                egui::Label::new(
                                    egui::RichText::new(path.as_deref().unwrap_or("—"))
                                        .color(crate::ui_theme::MUTED),
                                )
                                .truncate(),
                            )
                            .on_hover_text(path.as_deref().unwrap_or(""));
                        });
                        if ui
                            .add_sized([browse_width, 30.], egui::Button::new(browse))
                            .accessible_name(tr!("选择位置…"))
                            .clicked()
                        {
                            let mut dialog = rfd::FileDialog::new();
                            if let Some(parent) = &self.project_parent {
                                dialog = dialog.set_directory(parent);
                            }
                            if let Some(parent) = dialog.pick_folder() {
                                self.project_parent = Some(parent);
                                self.project_message.clear();
                            }
                        }
                    },
                );
            });
        });
        let name = self.project_name.trim();
        let valid_name = valid_project_name(name);
        let target = self
            .project_parent
            .as_ref()
            .filter(|_| valid_name)
            .map(|parent| parent.join(name));
        if !name.is_empty() && !valid_name {
            ui.label(tr!("请输入有效的项目目录名称。"));
        }
        ui.add_space(6.);
        ui.separator();
        ui.add_space(4.);
        crate::ui_theme::right_to_left(ui, |ui| {
            if ui
                .add_enabled(target.is_some(), crate::ui_theme::primary(tr!("创建项目")))
                .clicked()
                && let Some(target) = target
            {
                self.begin_create(ctx, target);
            }
            if ui.button(tr!("取消")).clicked() {
                self.creating_project = false;
            }
        });
    }

    fn begin_create(&mut self, ctx: &egui::Context, target: PathBuf) {
        let language = self.project_language;
        self.project_message = tr!("正在创建项目…").to_owned();
        self.create_worker = match ra2_map_ui::background::spawn(ctx, "mission-create", move || {
            mission_project::create_project_with_language(&target, language)?;
            Ok((target, language))
        }) {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                self.project_message =
                    tr!("无法启动后台任务：{error}", error = format!("{error:#}"));
                None
            }
        };
    }

    fn poll_create(&mut self) {
        let Some(worker) = &self.create_worker else {
            return;
        };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(error) => Err(error.into()),
        };
        self.create_worker = None;
        self.project_message = match result {
            Ok((target, language)) => {
                self.selected_project = Some(target);
                self.selected_project_kind = Some(ProjectKind::Extension);
                self.creating_project = false;
                match language {
                    ProjectLanguage::CSharp => tr!("项目已创建。").to_owned(),
                    ProjectLanguage::TypeScript => {
                        tr!("项目已创建，请在项目目录执行 npm install。").to_owned()
                    }
                }
            }
            Err(error) => tr!("无法创建项目：{arg0}", arg0 = format!("{error:#}")),
        };
    }

    fn begin_build(&mut self, ctx: &egui::Context, path: PathBuf, embed_after_build: Option<u64>) {
        self.embed_after_build = embed_after_build;
        self.project_message = tr!("正在构建…").to_owned();
        self.build_worker = match ra2_map_ui::background::spawn(ctx, "mission-build", move || {
            mission_project::build_modules(&path)
        }) {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                self.embed_after_build = None;
                self.project_message =
                    tr!("无法启动后台任务：{error}", error = format!("{error:#}"));
                None
            }
        };
    }

    fn poll_build(&mut self, ctx: &egui::Context, editor: &Editor, scene: Option<&MapScene>) {
        if self.embed_after_build.is_some() && self.worker.is_some() {
            return;
        }
        let Some(worker) = &self.build_worker else {
            return;
        };
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(error) => Err(error.into()),
        };
        self.build_worker = None;
        let embed_after_build = std::mem::take(&mut self.embed_after_build);
        match result {
            Ok(modules) if !modules.is_empty() => {
                self.selected_project_kind = Some(if modules.len() == 2 {
                    ProjectKind::Extension
                } else {
                    modules[0].kind.into()
                });
                self.project_message = tr!("构建完成").to_owned();
                if let Some(document_id) = embed_after_build {
                    if let Some(doc) = editor.doc.as_ref().filter(|doc| doc.id == document_id)
                        && scene.is_some()
                    {
                        self.begin_updates(
                            ctx,
                            doc,
                            modules
                                .into_iter()
                                .map(|module| (module.kind, ModuleUpdate::Import(module.path)))
                                .collect(),
                        );
                    } else {
                        self.project_message = tr!("构建完成，但目标地图已切换或关闭。").to_owned();
                    }
                }
            }
            Ok(_) => {
                self.project_message =
                    tr!("构建失败：{arg0}", arg0 = "No extension modules produced");
            }
            Err(error) => {
                self.project_message = tr!("构建失败：{arg0}", arg0 = format!("{error:#}"));
            }
        }
    }

    fn begin(
        &mut self,
        ctx: &egui::Context,
        doc: &MapDocument,
        kind: ModuleKind,
        path: Option<PathBuf>,
    ) {
        self.begin_update(
            ctx,
            doc,
            kind,
            path.map_or(ModuleUpdate::Remove, ModuleUpdate::Import),
        );
    }

    fn begin_update(
        &mut self,
        ctx: &egui::Context,
        doc: &MapDocument,
        kind: ModuleKind,
        update: ModuleUpdate,
    ) {
        self.begin_updates(ctx, doc, vec![(kind, update)]);
    }

    fn begin_updates(
        &mut self,
        ctx: &egui::Context,
        doc: &MapDocument,
        updates: Vec<(ModuleKind, ModuleUpdate)>,
    ) {
        if self.worker.is_some() || self.embed_after_build.is_some() {
            return;
        }
        let snapshot = doc.snapshot();
        let revision = doc.edit_revision();
        self.reimporting = updates
            .iter()
            .any(|(_, update)| matches!(update, ModuleUpdate::Reload(_)));
        self.reload_error.clear();
        self.message = tr!("正在更新扩展…").to_owned();
        self.worker = match ra2_map_ui::background::spawn(ctx, "mission-update", move || {
            let mut sources = Vec::new();
            for (kind, update) in updates {
                let source = match update {
                    ModuleUpdate::Import(path) => {
                        let bytes: Arc<[u8]> = wasm_mission::read_module(&path)?.into();
                        Some(Source { kind, path, bytes })
                    }
                    ModuleUpdate::Reload(source) => Some(source),
                    ModuleUpdate::Remove => None,
                };
                sources.push((kind, source));
            }
            let modules: Vec<_> = sources
                .iter()
                .map(|(kind, source)| (*kind, source.as_ref().map(|source| source.bytes.as_ref())))
                .collect();
            let replacement = wasm_mission::prepare_modules(snapshot, revision, &modules)?;
            Ok(PreparedModule {
                replacement,
                sources,
            })
        }) {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                self.message = tr!("无法启动后台任务：{error}", error = format!("{error:#}"));
                if std::mem::take(&mut self.reimporting) {
                    self.reload_error.clone_from(&self.message);
                }
                None
            }
        };
    }

    fn poll(&mut self, editor: &mut Editor, scene: Option<&MapScene>) {
        let Some(worker) = &self.worker else { return };
        // Keep the prepared result queued until property input is resolved. A
        // structural replacement clears the selection and its UI-only draft.
        if scene.is_some() && editor.doc.is_some() && !editor.check_property_draft() {
            self.message.clone_from(&editor.status);
            return;
        }
        let result = match worker.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(error) => Err(error.into()),
        };
        self.worker = None;
        let result = result.and_then(|prepared| {
            let scene = scene.context(tr!("缺少地图"))?;
            let doc = editor.doc.as_mut().context(tr!("缺少地图"))?;
            let changed = doc.replace_prepared(prepared.replacement, "Map extension")?;
            for (kind, source) in prepared.sources {
                self.sources.imported(doc, kind, source);
            }
            if changed {
                editor.structural_changed(scene);
            }
            Ok(changed)
        });
        if std::mem::take(&mut self.reimporting)
            && let Err(error) = &result
        {
            self.reload_error = format!("{error:#}");
        }
        self.message = match result {
            Ok(true) => tr!("扩展已更新").to_owned(),
            Ok(false) => tr!("扩展未变化").to_owned(),
            Err(error) => {
                let message = format!("{error:#}");
                // A committed property correction can make the queued snapshot
                // stale. Report that safe rejection even with the panel closed.
                editor.status.clone_from(&message);
                message
            }
        };
    }
}

fn valid_project_name(name: &str) -> bool {
    // Validate a single portable directory component before joining it to the selected parent.
    if name.ends_with('.')
        || name
            .chars()
            .any(|ch| ch.is_control() || "<>:\"/\\|?*".contains(ch))
    {
        return false;
    }
    let mut parts = Path::new(name).components();
    if !matches!(
        (parts.next(), parts.next()),
        (Some(Component::Normal(_)), None)
    ) {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        })
}

#[cfg(test)]
mod tests;
