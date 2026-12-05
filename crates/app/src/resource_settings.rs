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
    source_list(ui, tr!("素材文件夹"), &mut config.directories, false);
    source_list(ui, tr!("MIX 资源包"), &mut config.archives, true);

    ui.collapsing(tr!("INI 文件"), |ui| {
        for (key, default) in INI_ENTRIES {
            ini_entry(ui, config, key, default);
        }
    });

    ui.collapsing(tr!("高级设置"), |ui| {
        ui.collapsing(tr!("覆盖顺序与回退目录"), |ui| {
            list(ui, tr!("高优先级目录"), &mut config.high_priority, false);
            list(ui, tr!("低优先级目录"), &mut config.low_priority, false);
        });
        for (id, label, selected) in [
            ("resource-ares", tr!("Ares 模式"), &mut config.ares),
            ("resource-npatch", tr!("NPatch 模式"), &mut config.npatch),
            ("resource-kratos", tr!("Kratos 模式"), &mut config.kratos),
            ("resource-phobos", tr!("Phobos 模式"), &mut config.phobos),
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
            if ui.button(tr!("导入资源配置…")).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter(tr!("资源配置"), &["json"])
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
            if ui.button(tr!("清空资源配置")).clicked() {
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
    ui.push_id(title, |ui| {
        ui.strong(title);
        if ui
            .button(if mix {
                tr!("添加 MIX 资源包…")
            } else {
                tr!("添加素材文件夹…")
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
                            .add_enabled(index > 0, egui::Button::new(tr!("上移")))
                            .clicked()
                        {
                            action = Some((index, -1));
                        }
                        if ui
                            .add_enabled(index + 1 < count, egui::Button::new(tr!("下移")))
                            .clicked()
                        {
                            action = Some((index, 1));
                        }
                        if ui.button(tr!("移除")).clicked() {
                            action = Some((index, 0));
                        }
                    });
                    let path = item.path.display().to_string();
                    ui.add(egui::Label::new(&path).wrap()).on_hover_text(&path);
                    ui.collapsing(tr!("路径高级选项"), |ui| {
                        let mut edited_path = item.path.display().to_string();
                        if ui
                            .add_sized(
                                [ui.available_width(), ui.spacing().interact_size.y],
                                egui::TextEdit::singleline(&mut edited_path)
                                    .hint_text(tr!("素材路径")),
                            )
                            .changed()
                        {
                            item.path = PathBuf::from(edited_path);
                        }
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(tr!("浏览…")).clicked() {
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
        if ui.button(tr!("选择文件…")).clicked()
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
                egui::Checkbox::new(&mut incremental, tr!("增量 INI")),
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
        "rules" => tr!("规则 INI"),
        "art" => tr!("美术 INI"),
        "ai" => tr!("AI INI"),
        "sound" => tr!("音效 INI"),
        "eva" => tr!("语音 INI"),
        "theme" => tr!("音乐 INI"),
        "modes" => tr!("游戏模式 INI"),
        "temperate" => tr!("温带 INI"),
        "snow" => tr!("雪地 INI"),
        "urban" => tr!("城市 INI"),
        "newurban" => tr!("新城市 INI"),
        "desert" => tr!("沙漠 INI"),
        "lunar" => tr!("月球 INI"),
        _ => unreachable!("unknown resource entry"),
    }
}

fn mode(value: AresMode) -> &'static str {
    match value {
        AresMode::Auto => tr!("自动"),
        AresMode::On => tr!("启用"),
        AresMode::Off => tr!("关闭"),
    }
}

fn list(ui: &mut egui::Ui, title: &str, items: &mut Vec<ResourcePath>, mix: bool) {
    ui.push_id(title, |ui| {
        ui.strong(title);
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if mix {
                    tr!("添加 MIX…")
                } else {
                    tr!("添加目录…")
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
            if ui.button(tr!("手动输入路径")).clicked() {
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
                                .hint_text(tr!("素材路径")),
                        )
                        .changed()
                    {
                        item.path = PathBuf::from(path);
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(tr!("浏览…")).clicked() {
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
                            .add_enabled(index > 0, egui::Button::new(tr!("上移")))
                            .clicked()
                        {
                            action = Some((index, -1));
                        }
                        if ui
                            .add_enabled(index + 1 < count, egui::Button::new(tr!("下移")))
                            .clicked()
                        {
                            action = Some((index, 1));
                        }
                        if ui.button(tr!("移除")).clicked() {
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
