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
        self.message = tr!(triggers.saved_template_library).into();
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
    ui.strong(tr!(triggers.cross_map_reuse_personal_templates));
    ui.small(tr!(triggers.packages_contain_local_logic_dependencies));
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                has_current,
                egui::Button::new(tr!(triggers.export_current_logic_package)),
            )
            .clicked()
        {
            action = Some(Action::Export);
        }
        if ui.button(tr!(triggers.open_logic_package)).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter(tr!(triggers.trigger_logic_package), &["r2logic", "json"])
                .pick_file()
            && let Err(error) = library::read_limited(&path).and_then(|bytes| state.load(&bytes))
        {
            state.message = format!("{error:#}");
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(triggers.template_name));
        ui.text_edit_singleline(&mut state.name)
            .accessible_name(tr!(triggers.template_name));
        if ui
            .add_enabled(
                has_current && !state.name.trim().is_empty(),
                egui::Button::new(tr!(triggers.save_current_logic_template)),
            )
            .clicked()
        {
            action = Some(Action::SaveTemplate(state.name.clone()));
        }
    });
    ui.small(tr!(triggers.templates_stored_local_user_data_not));
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.text_edit_singleline(&mut state.query)
            .accessible_name(tr!(triggers.search_personal_templates));
        if ui.button(tr!(triggers.refresh_templates)).clicked() {
            state.scan();
        }
    });
    if state.invalid > 0 {
        ui.colored_label(
            crate::ui_theme::WARNING,
            tr!(
                triggers.skipped_count_damaged_unsupported_template,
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
                        if ui.button(tr!(triggers.preview_template)).clicked() {
                            load = Some(entry.id.clone());
                        }
                        if ui.button(tr!(triggers.delete_template)).clicked() {
                            state.deleting = Some(entry.id.clone());
                        }
                        if state.deleting.as_ref() == Some(&entry.id) {
                            if ui.button(tr!(triggers.confirm_template_deletion)).clicked() {
                                remove = Some(entry.id.clone());
                            }
                            if ui.button(tr!(common.cancel)).clicked() {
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
            .ok_or_else(|| anyhow::anyhow!(tr!(triggers.template_list_changed_refresh_library)))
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
        ui.strong(format!(
            "{} · {}",
            tr!(triggers.import_preview),
            package.name()
        ));
        ui.small(tr!(triggers.creates_new_definitions_without_replacing));
        ui.small(tr!(triggers.rule_types_sounds_text_resources_not));
        match package.preview(doc, &state.options) {
            Ok(preview) => {
                ui.label(tr!(
                    triggers.creates_count_definitions,
                    count = preview.allocations.len()
                ));
                egui::CollapsingHeader::new(tr!(triggers.view_id_allocation))
                    .id_salt("trigger-id-allocation")
                    .show(ui, |ui| {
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
                        ui.colored_label(crate::ui_theme::WARNING, &issue.message);
                    }
                }
                if !ready {
                    ui.small(tr!(triggers.map_each_external_reference_before_importing));
                }
                if ui
                    .add_enabled(ready, egui::Button::new(tr!(triggers.import_new_trigger)))
                    .clicked()
                {
                    action = Some(Action::Import(
                        package.clone(),
                        Box::new(state.options.clone()),
                    ));
                }
            }
            Err(error) => {
                ui.colored_label(crate::ui_theme::ERROR, format!("{error:#}"));
            }
        }
    }
    if !state.message.is_empty() {
        ui.label(&state.message);
    }
    action
}

fn resource_label(name: &str) -> &str {
    match name {
        "csf" => tr!(campaign.csf_text),
        "sound" => tr!(campaign.sound_effect),
        "eva" => tr!(campaign.eva_voice),
        "theme" => tr!(campaign.music),
        "team_group" => tr!(mission.team_group),
        "object_group" => tr!(mission.object_group),
        _ => name,
    }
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
                tr!(common.waypoints).into(),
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
                tr!(triggers.country).into(),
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
                (tr!(common.member_type).into(), values)
            }
            ExternalKind::Resource { name } => (resource_label(name).to_owned(), Vec::new()),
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
                tr!(triggers.destination_reference),
                180.,
            );
            if value != previous {
                confirmed = false;
            }
            if !candidates.is_empty() {
                egui::ComboBox::from_id_salt("mapping-choices")
                    .selected_text(tr!(common.choose))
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
            if ui.button(tr!(triggers.use_original_value)).clicked() {
                value = reference.id.clone();
                confirmed = true;
            }
            if ui.button(tr!(triggers.confirm_mapping)).clicked() {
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

#[test]
fn portable_resource_labels_preserve_unknown_identifiers() {
    assert_eq!(resource_label("team_group"), "小队分组");
    let _language = crate::i18n::enter(crate::i18n::Language::English);
    assert_eq!(resource_label("team_group"), "Team group");
    assert_eq!(resource_label("sound"), "Sound effect");
    assert_eq!(resource_label("设置"), "设置");
}
