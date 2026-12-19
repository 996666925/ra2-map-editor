//! Map resource settings: earlier rows have higher priority.
use crate::i18n::tr;
use eframe::egui;
use ra2_map_assets::map_resources::{AresMode, INI_ENTRIES, MapResources, PathBase, ResourcePath};
use std::path::{Path, PathBuf};

pub(crate) fn show(
    ui: &mut egui::Ui,
    config: &mut MapResources,
    error: &mut String,
) -> anyhow::Result<()> {
    source_list(
        ui,
        tr!(settings.asset_folders),
        &mut config.directories,
        false,
    );
    source_list(ui, tr!(settings.mix_archives), &mut config.archives, true);

    egui::CollapsingHeader::new(tr!(settings.ini_files))
        .id_salt("resource-ini-files")
        .show(ui, |ui| {
            for (key, default) in INI_ENTRIES {
                ini_entry(ui, config, key, default);
            }
        });

    egui::CollapsingHeader::new(tr!(settings.advanced_settings))
        .id_salt("resource-advanced-settings")
        .show(ui, |ui| {
            egui::CollapsingHeader::new(tr!(settings.override_order_fallback_folders))
                .id_salt("resource-override-order")
                .show(ui, |ui| {
                    list(
                        ui,
                        tr!(settings.high_priority_directories),
                        &mut config.high_priority,
                        false,
                    );
                    list(
                        ui,
                        tr!(settings.low_priority_directories),
                        &mut config.low_priority,
                        false,
                    );
                });
            for (id, label, selected) in [
                ("resource-ares", tr!(settings.ares_mode), &mut config.ares),
                (
                    "resource-npatch",
                    tr!(settings.npatch_mode),
                    &mut config.npatch,
                ),
                (
                    "resource-kratos",
                    tr!(settings.kratos_mode),
                    &mut config.kratos,
                ),
                (
                    "resource-phobos",
                    tr!(settings.phobos_mode),
                    &mut config.phobos,
                ),
            ] {
                ui.horizontal(|ui| {
                    let label = ui.label(label);
                    egui::ComboBox::from_id_salt(id)
                        .selected_text(mode(*selected))
                        .show_ui(ui, |ui| {
                            for value in [AresMode::Auto, AresMode::On, AresMode::Off] {
                                ui.selectable_value(selected, value, mode(value));
                            }
                        })
                        .response
                        .labelled_by(label.id);
                });
            }
            ui.horizontal_wrapped(|ui| {
                if ui
                    .button(tr!(settings.import_resource_configuration))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter(tr!(settings.resource_configuration), &["json"])
                        .pick_file()
                {
                    match MapResources::import(&path) {
                        Ok(imported) => {
                            *config = imported;
                            error.clear();
                        }
                        Err(cause) => *error = format!("{cause:#}"),
                    }
                }
                if ui
                    .button(tr!(settings.clear_resource_configuration))
                    .clicked()
                {
                    *config = MapResources::default();
                    error.clear();
                }
            });
        });
    Ok(())
}

/// Keep the common workflow to adding, prioritizing, and removing sources.
/// Less common path editing stays collapsed per source.
fn source_list(ui: &mut egui::Ui, title: &str, items: &mut Vec<ResourcePath>, mix: bool) {
    ui.push_id(("resource-sources", mix), |ui| {
        ui.strong(title);
        if ui
            .button(if mix {
                tr!(settings.add_mix_archive)
            } else {
                tr!(settings.add_asset_folder)
            })
            .clicked()
        {
            let dialog = rfd::FileDialog::new();
            let selected = if mix {
                dialog.add_filter("MIX", &["mix"]).pick_file()
            } else {
                dialog.pick_folder()
            };
            if let Some(path) = selected {
                items.push(ResourcePath::map(path));
            }
        }

        let mut action = None;
        let count = items.len();
        for (index, item) in items.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.group(|ui| {
                    let name = item
                        .path
                        .file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or_else(|| item.path.to_str().unwrap_or(""));
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(name);
                        if ui
                            .add_enabled(index > 0, egui::Button::new(tr!(common.move_up)))
                            .clicked()
                        {
                            action = Some((index, -1));
                        }
                        if ui
                            .add_enabled(
                                index + 1 < count,
                                egui::Button::new(tr!(common.move_down)),
                            )
                            .clicked()
                        {
                            action = Some((index, 1));
                        }
                        if ui.button(tr!(common.remove)).clicked() {
                            action = Some((index, 0));
                        }
                    });
                    let path = item.path.display().to_string();
                    ui.add(egui::Label::new(&path).wrap()).on_hover_text(&path);
                    egui::CollapsingHeader::new(tr!(settings.advanced_path_options))
                        .id_salt("resource-path-options")
                        .show(ui, |ui| {
                            let mut edited_path = item.path.display().to_string();
                            if ui
                                .add_sized(
                                    [ui.available_width(), ui.spacing().interact_size.y],
                                    egui::TextEdit::singleline(&mut edited_path)
                                        .hint_text(tr!(settings.asset_path)),
                                )
                                .changed()
                            {
                                item.path = PathBuf::from(edited_path);
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(tr!(common.browse)).clicked() {
                                    let dialog = rfd::FileDialog::new();
                                    let selected = if mix {
                                        dialog.add_filter("MIX", &["mix"]).pick_file()
                                    } else {
                                        dialog.pick_folder()
                                    };
                                    if let Some(path) = selected {
                                        item.path = path;
                                        item.base = PathBase::Map;
                                    }
                                }
                            });
                        });
                });
            });
        }
        if let Some((index, delta)) = action {
            if delta == 0 {
                items.remove(index);
            } else {
                items.swap(index, (index as isize + delta) as usize);
            }
        }
    });
}

fn ini_entry(ui: &mut egui::Ui, config: &mut MapResources, key: &str, default: &str) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label(entry_label(key));
        let mut name = config
            .ini
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let trailing_controls = 240. + ui.spacing().item_spacing.x * 2.;
        let text_width = (ui.available_width() - trailing_controls).max(100.);
        let changed = ui
            .add_sized(
                [text_width, ui.spacing().interact_size.y],
                egui::TextEdit::singleline(&mut name).hint_text(default),
            )
            .labelled_by(label.id)
            .changed();
        if changed {
            config.ini.retain(|k, _| !k.eq_ignore_ascii_case(key));
            if !name.trim().is_empty() {
                config.ini.insert(key.to_owned(), name.trim().to_owned());
            } else {
                set_incremental_ini(config, key, false);
            }
        }
        if ui.button(tr!(settings.choose_file)).clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("INI", &["ini"])
                .pick_file()
        {
            select_ini_file(config, key, &path);
        }
        let mut incremental = config.is_incremental_ini(key);
        if ui
            .add_enabled(
                !name.trim().is_empty(),
                egui::Checkbox::new(&mut incremental, tr!(settings.incremental_ini)),
            )
            .changed()
        {
            set_incremental_ini(config, key, incremental);
        }
    });
}

fn set_incremental_ini(config: &mut MapResources, key: &str, enabled: bool) {
    let canonical_key = INI_ENTRIES
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case(key))
        .map(|(name, _)| *name)
        .unwrap_or(key);
    config
        .incremental_ini
        .retain(|existing| !existing.eq_ignore_ascii_case(key));
    if enabled {
        config.incremental_ini.insert(canonical_key.to_owned());
    }
}

fn select_ini_file(config: &mut MapResources, key: &str, path: &Path) {
    if let Some(file) = path.file_name().and_then(|name| name.to_str()) {
        config
            .ini
            .retain(|existing, _| !existing.eq_ignore_ascii_case(key));
        config.ini.insert(key.to_owned(), file.to_owned());
    }
    let Some(parent) = path.parent() else {
        return;
    };
    let parent = parent.canonicalize().unwrap_or_else(|_| parent.to_owned());
    if let Some(index) = config
        .high_priority
        .iter()
        .position(|source| same_path(&source.path, &parent))
    {
        let source = config.high_priority.remove(index);
        config.high_priority.insert(0, source);
    } else if let Some(index) = config
        .directories
        .iter()
        .position(|source| same_path(&source.path, &parent))
    {
        let source = config.directories.remove(index);
        config.directories.insert(0, source);
    } else {
        config.directories.insert(0, ResourcePath::map(parent));
    }
}

fn same_path(left: &Path, right: &Path) -> bool {
    let left = left.canonicalize().unwrap_or_else(|_| left.to_owned());
    let right = right.canonicalize().unwrap_or_else(|_| right.to_owned());
    if cfg!(windows) {
        left.to_string_lossy()
            .eq_ignore_ascii_case(&right.to_string_lossy())
    } else {
        left == right
    }
}

fn entry_label(key: &str) -> &'static str {
    match key {
        "rules" => tr!(settings.rules_ini),
        "art" => tr!(settings.art_ini),
        "ai" => tr!(settings.ai_ini),
        "sound" => tr!(settings.sound_ini),
        "eva" => tr!(settings.eva_ini),
        "theme" => tr!(settings.music_ini),
        "modes" => tr!(settings.game_modes_ini),
        "temperate" => tr!(settings.temperate_ini),
        "snow" => tr!(settings.snow_ini),
        "urban" => tr!(settings.urban_ini),
        "newurban" => tr!(settings.new_urban_ini),
        "desert" => tr!(settings.desert_ini),
        "lunar" => tr!(settings.lunar_ini),
        _ => unreachable!("unknown resource entry"),
    }
}

fn mode(value: AresMode) -> &'static str {
    match value {
        AresMode::Auto => tr!(common.auto),
        AresMode::On => tr!(common.enable),
        AresMode::Off => tr!(common.off),
    }
}

fn list(ui: &mut egui::Ui, title: &str, items: &mut Vec<ResourcePath>, mix: bool) {
    ui.push_id(title, |ui| {
        ui.strong(title);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if mix {
                    tr!(settings.add_mix)
                } else {
                    tr!(settings.add_directory)
                })
                .clicked()
            {
                let dialog = rfd::FileDialog::new();
                let path = if mix {
                    dialog.add_filter("MIX", &["mix"]).pick_file()
                } else {
                    dialog.pick_folder()
                };
                if let Some(path) = path {
                    items.push(ResourcePath::map(path));
                }
            }
            if ui.button(tr!(settings.enter_path_manually)).clicked() {
                items.push(ResourcePath::default());
            }
        });
        let mut action = None;
        let count = items.len();
        for (index, item) in items.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.group(|ui| {
                    let mut path = item.path.display().to_string();
                    if ui
                        .add_sized(
                            [ui.available_width(), ui.spacing().interact_size.y],
                            egui::TextEdit::singleline(&mut path)
                                .id_salt("path")
                                .hint_text(tr!(settings.asset_path)),
                        )
                        .changed()
                    {
                        item.path = PathBuf::from(path);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(tr!(common.browse)).clicked() {
                            let dialog = rfd::FileDialog::new();
                            let selected = if mix {
                                dialog.add_filter("MIX", &["mix"]).pick_file()
                            } else {
                                dialog.pick_folder()
                            };
                            if let Some(path) = selected {
                                item.path = path;
                                item.base = PathBase::Map;
                            }
                        }
                        if ui
                            .add_enabled(index > 0, egui::Button::new(tr!(common.move_up)))
                            .clicked()
                        {
                            action = Some((index, -1));
                        }
                        if ui
                            .add_enabled(
                                index + 1 < count,
                                egui::Button::new(tr!(common.move_down)),
                            )
                            .clicked()
                        {
                            action = Some((index, 1));
                        }
                        if ui.button(tr!(common.remove)).clicked() {
                            action = Some((index, 0));
                        }
                    });
                });
            });
        }
        if let Some((index, delta)) = action {
            if delta == 0 {
                items.remove(index);
            } else {
                items.swap(index, (index as isize + delta) as usize);
            }
        }
    });
}

#[cfg(test)]
mod tests;
