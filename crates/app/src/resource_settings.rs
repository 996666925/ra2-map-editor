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
        ui.horizontal(|ui| {
            let label = ui.label(tr!("Ares 模式"));
            egui::ComboBox::from_id_salt("resource-ares")
                .selected_text(mode(config.ares))
                .show_ui(ui, |ui| {
                    for value in [AresMode::Auto, AresMode::On, AresMode::Off] {
                        ui.selectable_value(&mut config.ares, value, mode(value));
                    }
                })
                .response
                .labelled_by(label.id);
        });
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
mod tests {
    use super::*;

    #[test]
    fn selecting_an_ini_adds_its_directory_and_moves_it_to_highest_priority() {
        let root =
            std::env::temp_dir().join(format!("map-resource-settings-{}", std::process::id()));
        let selected = root.join("ini");
        let other = root.join("other");
        std::fs::create_dir_all(&selected).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let ini = selected.join("art-custom.ini");
        std::fs::write(&ini, b"[GI]").unwrap();
        let mut config = MapResources {
            directories: vec![ResourcePath::map(&other), ResourcePath::map(&selected)],
            ..Default::default()
        };

        select_ini_file(&mut config, "art", &ini);
        assert_eq!(config.ini["art"], "art-custom.ini");
        assert!(same_path(&config.directories[0].path, &selected));
        assert_eq!(config.directories.len(), 2, "do not add duplicate folders");
        select_ini_file(&mut config, "temperate", &ini);
        assert_eq!(
            config.directories.len(),
            2,
            "INI files can share one folder"
        );
        assert_eq!(config.ini["temperate"], "art-custom.ini");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn incremental_ini_toggles_are_independent_case_insensitive_and_keep_filenames() {
        let mut config = MapResources {
            ini: [
                ("rules".into(), "rules-patch.ini".into()),
                ("art".into(), "art-patch.ini".into()),
            ]
            .into(),
            incremental_ini: ["ART".into()].into(),
            ..Default::default()
        };

        assert!(config.is_incremental_ini("art"));
        assert!(config.is_incremental_ini("ArT"));
        assert!(!config.is_incremental_ini("rules"));

        set_incremental_ini(&mut config, "RULES", true);
        assert!(config.is_incremental_ini("rules"));
        assert!(config.is_incremental_ini("art"));
        set_incremental_ini(&mut config, "art", false);
        assert!(!config.is_incremental_ini("ART"));
        assert!(config.is_incremental_ini("RULES"));
        assert_eq!(config.ini["rules"], "rules-patch.ini");
        assert_eq!(config.ini["art"], "art-patch.ini");
        assert_eq!(config.incremental_ini, ["rules".to_owned()].into());
    }

    #[test]
    fn ini_rows_and_controls_fit_the_490px_layout() {
        use egui_kittest::kittest::Queryable as _;

        let config = MapResources {
            ini: [
                ("rules".into(), "rules-patch.ini".into()),
                ("art".into(), "art-patch.ini".into()),
            ]
            .into(),
            ..Default::default()
        };
        let mut error = String::new();
        let mut harness = egui_kittest::Harness::<MapResources>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([490., 900.])
            .build_ui_state(
                |ui, config| {
                    show(ui, config, &mut error).unwrap();
                },
                config,
            );
        harness.run();
        harness.get_by_label(tr!("INI 文件")).click();
        harness.run();

        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(490., 900.));
        for (key, _) in INI_ENTRIES {
            let labels = harness
                .get_all_by_label(entry_label(key))
                .collect::<Vec<_>>();
            assert!(!labels.is_empty(), "missing INI row for {key}");
            for row_item in labels {
                assert!(
                    bounds.contains_rect(row_item.rect()),
                    "INI row {key} clipped: {:?}",
                    row_item.rect()
                );
            }
        }
        let file_buttons = harness
            .get_all_by_label(tr!("选择文件…"))
            .collect::<Vec<_>>();
        let incremental_checks = harness
            .get_all_by_label(tr!("增量 INI"))
            .collect::<Vec<_>>();
        assert_eq!(file_buttons.len(), INI_ENTRIES.len());
        assert_eq!(incremental_checks.len(), INI_ENTRIES.len());
        for control in file_buttons.iter().chain(&incremental_checks) {
            assert!(
                bounds.contains_rect(control.rect()),
                "INI control clipped: {:?}",
                control.rect()
            );
        }
        for (file_button, incremental_check) in file_buttons.iter().zip(&incremental_checks) {
            assert!(
                incremental_check.rect().left() >= file_button.rect().right(),
                "incremental checkbox must stay to the right of its file button: {:?} / {:?}",
                file_button.rect(),
                incremental_check.rect()
            );
        }

        incremental_checks[0].click();
        harness.run();
        assert!(harness.state().is_incremental_ini(INI_ENTRIES[0].0));
        assert!(!harness.state().is_incremental_ini(INI_ENTRIES[1].0));
        harness
            .get_all_by_label(tr!("增量 INI"))
            .nth(1)
            .unwrap()
            .click();
        harness.run();
        assert!(harness.state().is_incremental_ini(INI_ENTRIES[0].0));
        assert!(harness.state().is_incremental_ini(INI_ENTRIES[1].0));
        assert_eq!(harness.state().ini["rules"], "rules-patch.ini");
        assert_eq!(harness.state().ini["art"], "art-patch.ini");
    }

    #[test]
    fn incremental_checkbox_is_inert_without_an_ini_filename() {
        use egui_kittest::kittest::Queryable as _;

        let mut error = String::new();
        let mut harness = egui_kittest::Harness::<MapResources>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([490., 900.])
            .build_ui_state(
                |ui, config| {
                    show(ui, config, &mut error).unwrap();
                },
                MapResources::default(),
            );
        harness.run();
        harness.get_by_label(tr!("INI 文件")).click();
        harness.run();

        let checks = harness
            .get_all_by_label(tr!("增量 INI"))
            .collect::<Vec<_>>();
        assert_eq!(checks.len(), INI_ENTRIES.len());
        checks[0].click();
        harness.run();
        assert!(!harness.state().is_incremental_ini(INI_ENTRIES[0].0));
    }

    #[test]
    fn common_sources_reorder_and_clear_without_touching_files() {
        use egui_kittest::kittest::Queryable as _;
        let config = MapResources {
            directories: vec![ResourcePath::map("first"), ResourcePath::map("second")],
            ..Default::default()
        };
        let mut error = String::new();
        let mut harness = egui_kittest::Harness::<MapResources>::builder()
            .with_context_setup(|ctx| {
                crate::ui_theme::install(ctx);
                ctx.add_font_provider(std::sync::Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .with_size([490., 900.])
            .build_ui_state(
                |ui, config| {
                    show(ui, config, &mut error).unwrap();
                },
                config,
            );
        harness.run();
        assert!(harness.query_by_label("路径基准").is_none());
        harness
            .get_all_by_label(tr!("路径高级选项"))
            .next()
            .unwrap()
            .click();
        harness.run();
        assert!(harness.query_by_label("路径基准").is_none());
        let add = harness.get_by_label(tr!("添加素材文件夹…")).rect();
        assert!(
            harness
                .get_all_by_label(tr!("添加 MIX 资源包…"))
                .next()
                .is_some()
        );
        let first = harness.get_all_by_label("first").next().unwrap().rect();
        assert!(
            add.bottom() < first.top(),
            "add button below source rows: {add:?} / {first:?}"
        );
        let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(490., 900.));
        for label in [tr!("上移"), tr!("下移"), tr!("移除")] {
            for button in harness.get_all_by_label(label) {
                assert!(
                    bounds.contains_rect(button.rect()),
                    "{label} clipped: {:?}",
                    button.rect()
                );
            }
        }
        harness
            .get_all_by_label(tr!("下移"))
            .next()
            .unwrap()
            .click();
        harness.run();
        assert_eq!(harness.state().directories[0].path, Path::new("second"));
        harness
            .get_all_by_label(tr!("移除"))
            .next()
            .unwrap()
            .click();
        harness.run();
        assert_eq!(harness.state().directories.len(), 1);
        assert_eq!(harness.state().directories[0].path, Path::new("first"));
        harness.get_by_label(tr!("高级设置")).click();
        harness.run();
        assert!(harness.get_all_by_label(tr!("Ares 模式")).next().is_some());
        harness.get_by_label(tr!("清空资源配置")).click();
        harness.run();
        assert!(harness.state().is_empty());
    }
}
