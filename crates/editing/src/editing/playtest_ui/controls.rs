//! Mode-specific settings and the shared launch controls.
use super::*;

/// Keep all fields aligned, including translated labels and narrow windows.
fn field(
    ui: &mut egui::Ui,
    label: &str,
    widget: impl FnOnce(&mut egui::Ui) -> egui::Response,
) -> egui::Response {
    ui.horizontal(|ui| {
        let width = ui
            .painter()
            .layout_no_wrap(
                tr!(playtest.game_resolution).to_owned(),
                egui::TextStyle::Body.resolve(ui.style()),
                theme::MUTED,
            )
            .size()
            .x
            + 6.;
        let label = ui.colored_label(theme::MUTED, label);
        ui.add_space((width - label.rect.width()).max(0.));
        widget(ui).labelled_by(label.id)
    })
    .inner
}

fn combo(
    ui: &mut egui::Ui,
    id: &str,
    label: &str,
    selected: &str,
    choices: impl FnOnce(&mut egui::Ui),
) -> egui::Response {
    field(ui, label, |ui| {
        egui::ComboBox::from_id_salt(id)
            .width(ui.available_width())
            .truncate()
            .selected_text(selected)
            .show_ui(ui, choices)
            .response
    })
}

fn country(ui: &mut egui::Ui, id: &str, label: &str, value: &mut u8) {
    let selected = crate::i18n::text(COUNTRIES[usize::from(*value).min(9)]);
    combo(ui, id, label, selected, |ui| {
        for (i, name) in COUNTRIES.iter().enumerate() {
            ui.selectable_value(value, i as u8, crate::i18n::text(name));
        }
    });
}

pub(super) fn mode(ui: &mut egui::Ui, mission: &mut bool) {
    ui.columns_const(|[skirmish, single]| {
        for (column, value, label) in [
            (skirmish, false, tr!(playtest.skirmish)),
            (single, true, tr!(playtest.single_player_mission)),
        ] {
            if column
                .add_sized(
                    [column.available_width(), 28.],
                    theme::tab(label, *mission == value),
                )
                .clicked()
            {
                *mission = value;
            }
        }
    });
}

pub(super) fn mission(ui: &mut egui::Ui, options: &mut PlayOptions) {
    theme::section_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.strong(tr!(playtest.mission_difficulty));
        ui.horizontal_wrapped(|ui| {
            for (i, label) in [tr!(common.easy), tr!(common.normal), tr!(common.hard)]
                .into_iter()
                .enumerate()
            {
                ui.selectable_value(&mut options.mission_difficulty, i as u8, label);
            }
        });
        ui.weak(tr!(playtest.mission_defines_ai_sides_units_credits));
    });
}

fn player(ui: &mut egui::Ui, o: &mut PlayOptions, starts: &[u8]) {
    ui.add_enabled_ui(!o.observer, |ui| {
        country(
            ui,
            "playtest-player-country",
            tr!(playtest.player_country),
            &mut o.side,
        );
        combo(
            ui,
            "playtest-start",
            tr!(common.player_starts),
            &tr!(common.waypoint_number, start = o.start),
            |ui| {
                for start in starts {
                    ui.selectable_value(
                        &mut o.start,
                        *start,
                        tr!(common.waypoint_number, start = start),
                    );
                }
            },
        );
        field(ui, tr!(playtest.player_color), |ui| {
            ui.spacing_mut().slider_width = ui.available_width() - 48.;
            ui.add(egui::Slider::new(&mut o.color, 0..=PLAYER_COLOR_COUNT - 1))
        });
    });
}

fn opponents(ui: &mut egui::Ui, o: &mut PlayOptions, capacity: u8) {
    let count = if o.ai == 0 {
        tr!(playtest.no_ai_opponents).to_owned()
    } else {
        tr!(playtest.ai_opponents, count = o.ai)
    };
    combo(
        ui,
        "playtest-ai-count",
        tr!(playtest.ai_count),
        &count,
        |ui| {
            if !o.observer {
                ui.selectable_value(&mut o.ai, 0, tr!(playtest.no_ai_opponents));
            }
            for count in (if o.observer { 2 } else { 1 })..=capacity {
                ui.selectable_value(&mut o.ai, count, tr!(playtest.ai_opponents, count = count));
            }
        },
    );
    ui.add_enabled_ui(o.ai > 0, |ui| {
        country(
            ui,
            "playtest-ai-country",
            tr!(playtest.ai_country),
            &mut o.ai_side,
        );
        // Engine HouseHandicaps use the opposite difficulty order from missions.
        let choices = [
            (2, tr!(common.easy)),
            (1, tr!(common.normal)),
            (0, tr!(common.hard)),
            (3, "VERA AI"),
        ];
        let selected = choices
            .iter()
            .find(|(value, _)| *value == o.difficulty)
            .map_or("—", |(_, label)| *label);
        combo(
            ui,
            "playtest-ai-difficulty",
            tr!(playtest.ai_difficulty),
            selected,
            |ui| {
                for (value, label) in choices {
                    ui.selectable_value(&mut o.difficulty, value, label);
                }
            },
        )
        .on_hover_text(tr!(playtest.all_ai_opponents_use_country_difficulty));
    });
}

pub(super) fn skirmish(ui: &mut egui::Ui, o: &mut PlayOptions, starts: &[u8], bases: bool) {
    theme::section_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(tr!(playtest.players_ai));
            theme::right_to_left(ui, |ui| {
                crate::ui_theme::check(ui, &mut o.observer, tr!(playtest.observe_ai_battle))
                    .on_hover_text(tr!(playtest.observer_takes_no_map_start_least));
            });
        });
        let capacity = o.ai_capacity(starts.len());
        if ui.available_width() >= 500. {
            ui.scope(|ui| {
                let spacing = ui.spacing().item_spacing.x;
                ui.spacing_mut().item_spacing.x = 20.;
                ui.columns_const(|[left, right]| {
                    left.spacing_mut().item_spacing.x = spacing;
                    right.spacing_mut().item_spacing.x = spacing;
                    player(left, o, starts);
                    opponents(right, o, capacity);
                });
            });
        } else {
            player(ui, o, starts);
            ui.separator();
            opponents(ui, o, capacity);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 18.;
            ui.label(
                egui::RichText::new(tr!(
                    playtest.player_starts_available_up_capacity_ai,
                    arg0 = starts.len(),
                    capacity = capacity
                ))
                .small()
                .color(theme::MUTED),
            );
            let source = if o.ai_bot.is_empty() {
                tr!(playtest.ai_control_native_ai)
            } else {
                tr!(playtest.ai_control_wasm_module_extension_system)
            };
            theme::badge(ui, source, theme::BLUE);
        });
        if !o.ai_bot.is_empty() {
            ui.weak(tr!(playtest.select_validate_remove_module_ai_extension));
        }
        if o.ai >= PLAYER_COLOR_COUNT {
            ui.small(tr!(playtest.above_8_players_existing_8_colors));
        }
        ui.separator();
        egui::CollapsingHeader::new(tr!(playtest.credits_units_game_rules))
            .id_salt("playtest-game-rules")
            .show(ui, |ui| rules(ui, o, bases));
    });
}

fn rules(ui: &mut egui::Ui, o: &mut PlayOptions, bases: bool) {
    field(ui, tr!(settings.starting_credits), |ui| {
        ui.add(egui::DragValue::new(&mut o.credits).range(0..=1_000_000))
    });
    field(ui, tr!(playtest.starting_units), |ui| {
        ui.add(egui::Slider::new(&mut o.units, 0..=50))
    });
    field(ui, tr!(playtest.tech_level), |ui| {
        ui.add(egui::Slider::new(&mut o.tech, 0..=10))
    });
    field(ui, tr!(map.random_seed), |ui| {
        ui.add(egui::DragValue::new(&mut o.seed))
    });
    let choices = [
        (PlaytestFog::Map, tr!(common.use_default)),
        (PlaytestFog::On, tr!(settings.enabled)),
        (PlaytestFog::Off, tr!(common.off)),
    ];
    let selected = choices
        .iter()
        .find(|(mode, _)| *mode == o.fog_of_war)
        .unwrap()
        .1;
    combo(ui, "playtest-fog", tr!(settings.fog_war), selected, |ui| {
        for (mode, label) in choices {
            ui.selectable_value(&mut o.fog_of_war, mode, label);
        }
    });
    ui.horizontal_wrapped(|ui| {
        crate::ui_theme::check(ui, &mut o.superweapons, tr!(playtest.superweapons));
        crate::ui_theme::check(ui, &mut o.crates, tr!(common.random_crates));
        crate::ui_theme::check(ui, &mut o.dropship_loadout, tr!(playtest.dropship_loadout))
            .on_hover_text(tr!(playtest.dropship_loadout_hint));
        crate::ui_theme::check(
            ui,
            &mut o.automation_allowed,
            tr!(playtest.automation_allowed),
        )
        .on_hover_text(tr!(playtest.automation_allowed_hint));
        // A no-bases map temporarily overrides the saved preference.
        let mut short_game = bases && o.short_game;
        if ui
            .add_enabled(
                bases,
                egui::Checkbox::new(&mut short_game, tr!(playtest.short_game)),
            )
            .changed()
        {
            o.short_game = short_game;
        }
    });
}

pub(super) fn display(ui: &mut egui::Ui, o: &mut PlayOptions, displays: &[PlayDisplay]) {
    theme::section_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong(tr!(playtest.display_speed));
            theme::right_to_left(ui, |ui| {
                crate::ui_theme::check(ui, &mut o.full_screen, tr!(playtest.fullscreen));
            });
        });
        if displays.len() > 1 {
            let selected = displays
                .iter()
                .find(|display| o.display.as_ref() == Some(&display.id))
                .map_or(tr!(playtest.automatic_system_default), |display| {
                    display.label.as_str()
                });
            combo(
                ui,
                "playtest-display",
                tr!(playtest.monitor),
                selected,
                |ui| {
                    ui.selectable_value(
                        &mut o.display,
                        None,
                        tr!(playtest.automatic_system_default),
                    );
                    for display in displays {
                        ui.selectable_value(
                            &mut o.display,
                            Some(display.id.clone()),
                            &display.label,
                        );
                    }
                },
            )
            .on_hover_text(selected);
        }
        resolution(ui, o, resolution_surface(o, displays));
        speed(ui, o);
    });
}

fn resolution(ui: &mut egui::Ui, options: &mut PlayOptions, surface: [u32; 2]) {
    let [width, height] = surface;
    // Match the existing game's Zoom choices and its minimum 640x480 view.
    let largest = ((width * 100 / 640).min(height * 100 / 480) / 50 * 50).max(100);
    if options.zoom != 0 {
        options.zoom = options.zoom.clamp(100, largest);
    }
    let label_for = |zoom: u32| {
        let percent = if zoom == 0 {
            (width / 800).min(height / 600).max(1) * 100
        } else {
            zoom.clamp(100, largest)
        };
        let (width, height) = (width * 100 / percent, height * 100 / percent);
        if zoom == 0 {
            tr!(
                playtest.automatic_width_height,
                width = width,
                height = height
            )
        } else {
            format!("{width} × {height}")
        }
    };
    combo(
        ui,
        "playtest-resolution",
        tr!(playtest.game_resolution),
        &label_for(options.zoom),
        |ui| {
            for zoom in std::iter::once(0).chain((100..=largest).step_by(50)) {
                ui.selectable_value(&mut options.zoom, zoom, label_for(zoom));
            }
        },
    )
    .on_hover_ui(|ui| {
        ui.label(tr!(
            playtest.resolutions_monitor_size_width_height,
            width = width,
            height = height
        ));
        ui.label(tr!(playtest.higher_resolutions_show_smaller_objects_more));
        ui.label(tr!(playtest.resolutions_follow_selected_monitor_s));
    });
}

fn speed(ui: &mut egui::Ui, options: &mut PlayOptions) {
    let mut position = SPEEDS
        .iter()
        .position(|&(_, speed)| speed == options.speed)
        .unwrap_or(2);
    let response = field(ui, tr!(playtest.game_speed), |ui| {
        ui.spacing_mut().slider_width = (ui.available_width() - 82.).max(64.);
        let slider =
            ui.add(egui::Slider::new(&mut position, 0..=SPEEDS.len() - 1).show_value(false));
        ui.label(crate::i18n::text(SPEEDS[position].0));
        slider
    })
    .on_hover_text(tr!(playtest.move_right_faster_gameplay_fastest_setting));
    if response.changed() {
        options.speed = SPEEDS[position].1;
    }
}

pub(super) fn executable(ui: &mut egui::Ui, path: &mut String) {
    theme::section_frame().show(ui, |ui| {
        ui.strong(tr!(playtest.game_executable));
        if theme::path_entry(
            ui,
            path,
            tr!(playtest.full_path_vera20k_exe),
            tr!(common.choose),
        ) && let Some(file) = rfd::FileDialog::new()
            .add_filter("VERA20k", &["exe"])
            .pick_file()
        {
            *path = file.display().to_string();
        }
    });
}
