use super::*;

#[test]
fn selecting_an_ini_adds_its_directory_and_moves_it_to_highest_priority() {
    let root = std::env::temp_dir().join(format!("map-resource-settings-{}", std::process::id()));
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
    harness.get_by_label(tr!(settings.ini_files)).click();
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
        .get_all_by_label(tr!(settings.choose_file))
        .collect::<Vec<_>>();
    let incremental_checks = harness
        .get_all_by_label(tr!(settings.incremental_ini))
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
        .get_all_by_label(tr!(settings.incremental_ini))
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
    harness.get_by_label(tr!(settings.ini_files)).click();
    harness.run();

    let checks = harness
        .get_all_by_label(tr!(settings.incremental_ini))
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
        .get_all_by_label(tr!(settings.advanced_path_options))
        .next()
        .unwrap()
        .click();
    harness.run();
    assert!(harness.query_by_label("路径基准").is_none());
    // Switching languages must keep only the first source expanded.
    {
        let _english = crate::i18n::enter(crate::i18n::Language::English);
        harness.run();
        assert_eq!(harness.get_all_by_label(tr!(common.browse)).count(), 1);
    }
    harness.run();
    let add = harness.get_by_label(tr!(settings.add_asset_folder)).rect();
    assert!(
        harness
            .get_all_by_label(tr!(settings.add_mix_archive))
            .next()
            .is_some()
    );
    let first = harness.get_all_by_label("first").next().unwrap().rect();
    assert!(
        add.bottom() < first.top(),
        "add button below source rows: {add:?} / {first:?}"
    );
    let bounds = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(490., 900.));
    for label in [
        tr!(common.move_up),
        tr!(common.move_down),
        tr!(common.remove),
    ] {
        for button in harness.get_all_by_label(label) {
            assert!(
                bounds.contains_rect(button.rect()),
                "{label} clipped: {:?}",
                button.rect()
            );
        }
    }
    harness
        .get_all_by_label(tr!(common.move_down))
        .next()
        .unwrap()
        .click();
    harness.run();
    assert_eq!(harness.state().directories[0].path, Path::new("second"));
    harness
        .get_all_by_label(tr!(common.remove))
        .next()
        .unwrap()
        .click();
    harness.run();
    assert_eq!(harness.state().directories.len(), 1);
    assert_eq!(harness.state().directories[0].path, Path::new("first"));
    harness
        .get_by_label(tr!(settings.advanced_settings))
        .click();
    harness.run();
    assert!(
        harness
            .get_all_by_label(tr!(settings.ares_mode))
            .next()
            .is_some()
    );
    harness
        .get_by_label(tr!(settings.clear_resource_configuration))
        .click();
    harness.run();
    assert!(harness.state().is_empty());
}

#[test]
fn extension_switches_have_independent_accessible_controls() {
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
    harness
        .get_by_label(tr!(settings.advanced_settings))
        .click();
    harness.run();
    for label in [
        tr!(settings.ares_mode),
        tr!(settings.npatch_mode),
        tr!(settings.kratos_mode),
        tr!(settings.phobos_mode),
    ] {
        harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, label);
    }
    harness
        .get_by_role_and_label(egui::accesskit::Role::ComboBox, tr!(settings.phobos_mode))
        .click();
    harness.run();
    harness.get_by_label(tr!(common.enable)).click();
    harness.run();
    assert_eq!(harness.state().phobos, AresMode::On);
    assert_eq!(harness.state().npatch, AresMode::Auto);
    assert_eq!(harness.state().kratos, AresMode::Auto);
    assert_eq!(harness.state().ares, AresMode::Auto);
}
