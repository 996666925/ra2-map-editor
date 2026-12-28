//! Campaign project files and package work run on a dedicated worker.
use crate::i18n::tr;
use crate::{editing::Editor, map::MapScene};
use eframe::egui;
use ra2_map_document::campaign::{Asset, Mission, Project};
use ra2_map_io::campaign::{self, Report};
use std::{
    path::{Path, PathBuf},
    sync::mpsc,
};
mod project_helpers;

// Report fields are also written to dependencies.json. Only localize their
// presentation, preserving identifiers, file names and installation paths.
fn dependency_label(dependency: &campaign::Dependency) -> String {
    let kind = match dependency.kind.as_str() {
        "Sound" => tr!(campaign.sound_effect),
        "Theme" => tr!(campaign.music),
        "Movie" => tr!(campaign.movie),
        "File" => tr!(common.file),
        "Eva" => tr!(campaign.eva_voice),
        "Csf" => tr!(campaign.csf_text),
        other => other,
    };
    let package = dependency
        .source
        .strip_prefix("package:")
        .map(|file| tr!(campaign.package_file, file = file));
    let source = match dependency.source.as_str() {
        "effective catalog" => tr!(campaign.active_asset_catalog),
        "base installation (catalog presence)" => tr!(campaign.game_installation_catalog_entry),
        "base installation" => tr!(campaign.game_installation),
        "package audio.idx/audio.bag" => tr!(campaign.packaged_audio_idx_audio_bag),
        "base audio.idx/audio.bag" => tr!(campaign.base_game_audio_idx_audio_bag),
        "missing" => tr!(common.resource_missing),
        other => package.as_deref().unwrap_or(other),
    };
    format!(
        "{} · {kind} {} · {source}",
        dependency.owner, dependency.name
    )
}

enum Done {
    Loaded(Project, PathBuf),
    Saved(Project, PathBuf),
    Report(Report),
    Exported(Report, PathBuf),
}
#[derive(Default)]
pub(crate) struct CampaignUi {
    pub open: bool,
    project: Project,
    saved: String,
    path: Option<PathBuf>,
    selected: usize,
    current_file: String,
    label: String,
    text: String,
    message: String,
    report: Option<Report>,
    worker: Option<mpsc::Receiver<anyhow::Result<Done>>>,
}
fn campaign_map_name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut name: String = stem
        .chars()
        .take(116)
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    name = name.trim_matches('_').to_owned();
    if name.is_empty() {
        name = "MISSION".into();
    }
    let uppercase = name.to_ascii_uppercase();
    if matches!(uppercase.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            uppercase.strip_prefix(prefix).is_some_and(|digit| {
                matches!(digit, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
            })
        })
    {
        name.insert(0, '_');
    }
    format!("{name}.map")
}

impl CampaignUi {
    #[cfg(feature = "smoke-test")]
    pub(crate) fn smoke_open(&mut self, path: &Path) {
        let file = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_uppercase();
        self.project = Project {
            version: 1,
            id: "EDITOR_CAMPAIGN".into(),
            entry: file.clone(),
            missions: vec![Mission {
                file: file.clone(),
                source: path.to_string_lossy().into(),
                side: "GDI".into(),
                ui_name: "ED:TITLE".into(),
                briefing: "ED:BRIEF".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        self.saved = serde_json::to_string(&self.project).unwrap();
        self.current_file = file;
        self.open = true;
    }
    pub(crate) fn dirty(&self) -> bool {
        serde_json::to_string(&self.project).unwrap_or_default() != self.saved
            && self.project.version == 1
    }
    pub fn allow_leave(&mut self) -> bool {
        if self.worker.is_some() {
            self.open = true;
            self.message = tr!(campaign.campaign_task_progress_try_again_finishes).into();
            false
        } else if self.dirty() {
            self.open = true;
            self.message = tr!(campaign.save_discard_campaign_project_changes_before).into();
            false
        } else {
            true
        }
    }
    fn start(
        &mut self,
        ctx: &egui::Context,
        task: impl FnOnce() -> anyhow::Result<Done> + Send + 'static,
    ) {
        self.message = tr!(campaign.working).into();
        self.worker = match ra2_map_ui::background::spawn(ctx, "campaign", task) {
            Ok(receiver) => Some(receiver),
            Err(error) => {
                self.message = format!("{error:#}");
                None
            }
        };
    }
    pub fn show(&mut self, ctx: &egui::Context, editor: &Editor, directory: &Path) {
        if let Some(rx) = &self.worker {
            match rx.try_recv() {
                Ok(result) => {
                    self.worker = None;
                    match result {
                        Ok(Done::Loaded(p, path)) => {
                            self.project = p;
                            self.saved = serde_json::to_string(&self.project).unwrap();
                            self.path = Some(path);
                            self.selected = 0;
                            self.current_file.clear();
                            self.report = None;
                            self.message =
                                tr!(campaign.campaign_project_loaded_source_paths).into();
                        }
                        Ok(Done::Saved(project, path)) => {
                            self.project = project;
                            self.path = Some(path);
                            self.saved = serde_json::to_string(&self.project).unwrap();
                            self.message = tr!(campaign.campaign_project_saved).into();
                        }
                        Ok(Done::Report(r)) => {
                            self.message = if r.passed {
                                tr!(campaign.dependency_check_passed).into()
                            } else {
                                tr!(campaign.resolve_missing_dependencies_before).into()
                            };
                            self.report = Some(r);
                        }
                        Ok(Done::Exported(r, path)) => {
                            self.message = tr!(campaign.published, arg0 = path.display());
                            self.report = Some(r);
                        }
                        Err(e) => self.message = format!("{e:#}"),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.message = tr!(scripting.background_task_ended_unexpectedly).into();
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if !self.open {
            return;
        }
        let mut open = true;
        crate::ui_theme::window(
            ctx,
            tr!(campaign.campaign_catalog_publishing),
            "campaign-project",
            egui::vec2(880., 720.),
        )
        .open(&mut open)
        .show(ctx, |ui| {
            ui.weak(tr!(campaign.campaign_catalog_assets_saved_separate));
            ui.add_enabled_ui(self.worker.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !self.dirty(),
                            crate::ui_theme::primary(tr!(campaign.create_project_current_map)),
                        )
                        .clicked()
                    {
                        if let Some(path) = editor.target() {
                            self.new_from_map(path);
                        } else {
                            self.message = tr!(campaign.save_current_map_map_file_first).into();
                        }
                    }
                    if ui
                        .add_enabled(!self.dirty(), egui::Button::new(tr!(common.open_project)))
                        .clicked()
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter(tr!(campaign.campaign_project), &["json"])
                            .pick_file()
                    {
                        self.start(ctx, move || {
                            Ok(Done::Loaded(campaign::read_project(&path)?, path))
                        });
                    }
                    if ui.button(tr!(campaign.save_project)).clicked()
                        && self.project.version == 1
                        && let Some(path) = rfd::FileDialog::new()
                            .add_filter(tr!(campaign.campaign_project), &["json"])
                            .set_file_name("campaign.json")
                            .save_file()
                    {
                        let project = self.project_for_save(&path);
                        self.start(ctx, move || {
                            campaign::save_project(&path, &project)?;
                            Ok(Done::Saved(project, path))
                        });
                    }
                    if ui
                        .add_enabled(
                            self.dirty(),
                            egui::Button::new(tr!(campaign.discard_project_changes)),
                        )
                        .clicked()
                    {
                        self.discard_project();
                    }
                });
                if self.project.version != 1 {
                    return;
                }
                let project = self.path.as_ref().map_or_else(
                    || tr!(campaign.unsaved_project).to_owned(),
                    |p| p.display().to_string(),
                );
                ui.label(if self.dirty() {
                    tr!(campaign.project_unsaved_changes, project = project)
                } else {
                    project
                });
                egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - 105.).max(130.))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr!(campaign.campaign_id));
                            ui.text_edit_singleline(&mut self.project.id);
                            egui::ComboBox::from_id_salt("entry-map")
                                .selected_text(tr!(campaign.start, arg0 = self.project.entry))
                                .show_ui(ui, |ui| {
                                    for m in &self.project.missions {
                                        ui.selectable_value(
                                            &mut self.project.entry,
                                            m.file.clone(),
                                            &m.file,
                                        );
                                    }
                                });
                        });
                        ui.small(tr!(campaign.generates_battlemd_missionmd_mapselmd_direct));
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(tr!(campaign.add_mission)).clicked()
                                && let Some(path) = rfd::FileDialog::new()
                                    .add_filter(tr!(common.map), &["map"])
                                    .pick_file()
                            {
                                self.project.missions.push(Mission {
                                    file: path
                                        .file_name()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .to_ascii_uppercase(),
                                    source: path.to_string_lossy().into(),
                                    side: "GDI".into(),
                                    ..Default::default()
                                });
                                self.selected = self.project.missions.len() - 1;
                            }
                            egui::ComboBox::from_id_salt("mission-index")
                                .selected_text(
                                    self.project
                                        .missions
                                        .get(self.selected)
                                        .map_or(tr!(campaign.select_mission), |m| m.file.as_str()),
                                )
                                .show_ui(ui, |ui| {
                                    for (i, m) in self.project.missions.iter().enumerate() {
                                        ui.selectable_value(&mut self.selected, i, &m.file);
                                    }
                                });
                            if ui.button(tr!(campaign.delete_mission)).clicked()
                                && self.selected < self.project.missions.len()
                            {
                                self.project.missions.remove(self.selected);
                                self.selected = 0;
                            }
                        });
                        if let Some(m) = self.project.missions.get_mut(self.selected) {
                            egui::Grid::new("mission-metadata")
                                .num_columns(2)
                                .show(ui, |ui| {
                                    for (label, value) in [
                                        (tr!(campaign.output_filename), &mut m.file),
                                        (tr!(campaign.source_file), &mut m.source),
                                        (tr!(campaign.side_gdi_nod_third_side), &mut m.side),
                                        (tr!(campaign.display_name_csf), &mut m.ui_name),
                                        (tr!(campaign.mission_briefing_csf), &mut m.briefing),
                                        (tr!(campaign.loading_title_csf), &mut m.load_message),
                                        (tr!(campaign.loading_briefing_csf), &mut m.load_briefing),
                                        (
                                            tr!(campaign.value_640_loading_background),
                                            &mut m.background_640,
                                        ),
                                        (
                                            tr!(campaign.value_800_loading_background),
                                            &mut m.background_800,
                                        ),
                                        (
                                            tr!(campaign.loading_background_palette),
                                            &mut m.background_palette,
                                        ),
                                    ] {
                                        ui.label(label);
                                        ui.text_edit_singleline(value);
                                        ui.end_row();
                                    }
                                });
                        }
                        ui.separator();
                        ui.label(tr!(campaign.csf_text_merges_active_ra2md_csf));
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr!(campaign.tag));
                            ui.text_edit_singleline(&mut self.label);
                        });
                        ui.add(
                            egui::TextEdit::multiline(&mut self.text)
                                .desired_rows(2)
                                .desired_width(f32::INFINITY),
                        );
                        if ui
                            .button(tr!(campaign.add_replace_project_string))
                            .clicked()
                        {
                            self.project
                                .strings
                                .insert(self.label.clone(), self.text.clone());
                        }
                        let mut remove = None;
                        for (key, value) in &self.project.strings {
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button(tr!(common.edit)).clicked() {
                                    self.label = key.clone();
                                    self.text = value.clone();
                                }
                                if ui.small_button(tr!(common.delete)).clicked() {
                                    remove = Some(key.clone());
                                }
                                ui.label(format!("{key} · {value}"));
                            });
                        }
                        if let Some(key) = remove {
                            self.project.strings.remove(&key);
                        }
                        ui.separator();
                        ui.label(tr!(campaign.standalone_assets_match_ini_media_filenames));
                        if ui.button(tr!(campaign.add_asset_files)).clicked()
                            && let Some(path) = rfd::FileDialog::new().pick_file()
                        {
                            self.project.assets.push(Asset {
                                source: path.to_string_lossy().into(),
                                name: path
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .into(),
                            });
                        }
                        let mut remove = None;
                        for (i, a) in self.project.assets.iter_mut().enumerate() {
                            ui.push_id(i, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    if ui.small_button(tr!(common.remove)).clicked() {
                                        remove = Some(i);
                                    }
                                    ui.text_edit_singleline(&mut a.name);
                                    ui.label(&a.source);
                                });
                            });
                        }
                        if let Some(i) = remove {
                            self.project.assets.remove(i);
                        }
                        if let Err(e) = self.project.validate() {
                            ui.colored_label(crate::ui_theme::WARNING, e.to_string());
                        }
                        if let Some(report) = &self.report {
                            ui.separator();
                            ui.label(tr!(
                                campaign.last_snapshot_dependencies_missing_check,
                                arg0 = report.dependencies.len(),
                                arg1 = report.dependencies.iter().filter(|d| !d.resolved).count()
                            ));
                            for d in &report.dependencies {
                                let color = if d.resolved {
                                    crate::ui_theme::GREEN
                                } else {
                                    crate::ui_theme::ERROR
                                };
                                ui.colored_label(color, dependency_label(d));
                            }
                            for warning in &report.warnings {
                                ui.colored_label(crate::ui_theme::WARNING, warning.message());
                            }
                        }
                    });
                ui.separator();
                egui::ComboBox::from_id_salt("snapshot-map")
                    .selected_text(tr!(
                        campaign.current_snapshot_overrides,
                        arg0 = if self.current_file.is_empty() {
                            tr!(campaign.no_overrides)
                        } else {
                            &self.current_file
                        }
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut self.current_file,
                            String::new(),
                            tr!(campaign.read_all_source_files),
                        );
                        for m in &self.project.missions {
                            ui.selectable_value(&mut self.current_file, m.file.clone(), &m.file);
                        }
                    });
                ui.horizontal_wrapped(|ui| {
                    let check = ui.button(tr!(campaign.check_dependencies)).clicked();
                    let export = ui.button(tr!(campaign.export_release_package)).clicked();
                    if check || export {
                        let output = if export {
                            rfd::FileDialog::new()
                                .set_file_name("mission-package")
                                .save_file()
                        } else {
                            None
                        };
                        if !export || output.is_some() {
                            let snapshot = if self.current_file.is_empty() {
                                None
                            } else {
                                editor.document().map(|d| d.snapshot())
                            };
                            let current_file = self.current_file.clone();
                            let project = self.project.clone();
                            let directory = directory.to_owned();
                            let root = match self.source_root() {
                                Ok(root) => root,
                                Err(error) => {
                                    self.message = error.to_string();
                                    return;
                                }
                            };
                            self.start(ctx, move || {
                                let bytes = snapshot.map(|s| s.bytes()).transpose()?;
                                let prepared = campaign::prepare(
                                    &project,
                                    &root,
                                    &directory,
                                    bytes
                                        .as_ref()
                                        .map(|b| (current_file.as_str(), b.as_slice())),
                                )?;
                                if let Some(output) = output {
                                    if !prepared.report.passed {
                                        return Ok(Done::Report(prepared.report));
                                    }
                                    let r = campaign::export(prepared, &output)?;
                                    Ok(Done::Exported(r, output))
                                } else {
                                    Ok(Done::Report(prepared.report))
                                }
                            });
                        }
                    }
                });
            });
            ui.label(&self.message);
        });
        if !open && !self.dirty() {
            self.open = false;
        } else if !open {
            self.message = tr!(campaign.save_discard_project_changes_before_closing).into();
        }
    }
}
/// Only known runtime fields get controls; remaining fields use the raw form.
pub(crate) fn basic_field(
    ui: &mut egui::Ui,
    key: &str,
    value: &mut String,
    scene: &MapScene,
) -> bool {
    if matches!(
        key,
        "Intro" | "Brief" | "Action" | "Win" | "Lose" | "PostScore" | "PreMapSelect" | "Theme"
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.label(if key == "Brief" {
                tr!(campaign.briefing_movie_briefing_text_set_campaign)
            } else {
                crate::labels::field(key)
            })
            .on_hover_text(key);
            ui.text_edit_singleline(value);
            let catalog = if key == "Theme" { "Theme" } else { "Movie" };
            if let Some(items) = scene.mission_resources.choices.get(catalog) {
                egui::ComboBox::from_id_salt(key)
                    .selected_text(tr!(common.choose))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(value, "<none>".into(), tr!(common.none));
                        for (id, label) in items {
                            ui.selectable_value(value, id.clone(), label);
                        }
                    });
            }
        });
        return true;
    }
    if matches!(
        key,
        "NextScenario"
            | "AltNextScenario"
            | "CarryOverMoney"
            | "CarryOverCap"
            | "TimerInherit"
            | "SkipMapSelect"
    ) {
        let hint = match key {
            "NextScenario" => tr!(campaign.target_map_global_0_false_release),
            "AltNextScenario" => tr!(campaign.target_map_global_0_true),
            "CarryOverMoney" => tr!(campaign.receiving_mission_carryover_percentage_e_g),
            "CarryOverCap" => tr!(campaign.receiving_mission_credit_cap_1_unlimited),
            "TimerInherit" => tr!(campaign.whether_receiving_mission_inherits_timer_yes),
            _ => tr!(campaign.direct_branches_require_yes_generate),
        };
        ui.horizontal_wrapped(|ui| {
            ui.label(crate::labels::field(key)).on_hover_text(key);
            ui.text_edit_singleline(value);
        });
        ui.small(hint);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{CampaignUi, campaign_map_name, dependency_label};
    use crate::i18n::{Language, enter};
    use ra2_map_io::campaign::Dependency;
    use std::path::Path;

    #[test]
    fn campaign_prompts_follow_the_ui_language_and_preserve_file_names() {
        let mut ui = CampaignUi::default();
        ui.new_from_map(Path::new("demo.map"));
        let dependency = Dependency {
            owner: "demo.map".into(),
            kind: "Movie".into(),
            name: "胜利影片".into(),
            source: "package:{file}.bik".into(),
            resolved: true,
        };
        let _zh = enter(Language::Chinese);
        assert!(
            ui.source_root()
                .unwrap_err()
                .to_string()
                .contains("请先保存战役项目")
        );
        assert_eq!(
            dependency_label(&dependency),
            "demo.map · 影片 胜利影片 · 发布包：{file}.bik"
        );
        let _en = enter(Language::English);
        assert!(
            ui.source_root()
                .unwrap_err()
                .to_string()
                .contains("Save the campaign project")
        );
        assert_eq!(
            dependency_label(&dependency),
            "demo.map · Movie 胜利影片 · Package: {file}.bik"
        );
    }

    #[test]
    fn campaign_map_names_are_map_files_even_when_source_is_yrm() {
        assert_eq!(campaign_map_name(Path::new("Demo.yrm")), "Demo.map");
        assert_eq!(campaign_map_name(Path::new("中文 地图.yrm")), "MISSION.map");
        assert_eq!(campaign_map_name(Path::new("....map")), "MISSION.map");
        assert_eq!(campaign_map_name(Path::new("CON.yrm")), "_CON.map");
        assert_eq!(campaign_map_name(Path::new("Com1.yrm")), "_Com1.map");
    }
}
