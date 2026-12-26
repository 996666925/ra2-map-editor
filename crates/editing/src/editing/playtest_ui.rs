//! Play setup stays visible; optional economy/rules settings can be expanded.
use super::*;
use crate::i18n::tr;
use crate::ui_theme as theme;
use ra2_map_io::playtest::{PLAYER_COLOR_COUNT, PlayOptions, PlaytestFog};

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct PlaytestSettings {
    executable: String,
    options: PlayOptions,
}

pub(super) struct PlayDisplay {
    id: String,
    label: String,
    size: [u32; 2],
    primary: bool,
}

fn resolution_surface(options: &PlayOptions, displays: &[PlayDisplay]) -> [u32; 2] {
    let display = displays
        .iter()
        .find(|display| options.display.as_ref() == Some(&display.id))
        .or_else(|| displays.iter().find(|display| display.primary))
        .or_else(|| displays.first());
    display.map_or([800, 600], |display| display.size)
}

const COUNTRIES: [&str; 10] = [
    crate::i18n::source!(playtest.america),
    crate::i18n::source!(playtest.korea),
    crate::i18n::source!(playtest.france),
    crate::i18n::source!(playtest.germany),
    crate::i18n::source!(playtest.great_britain),
    crate::i18n::source!(playtest.libya),
    crate::i18n::source!(playtest.iraq),
    crate::i18n::source!(playtest.cuba),
    crate::i18n::source!(playtest.russia),
    crate::i18n::source!(playtest.yuri),
];
// Display order differs from the persisted engine values: 8 is 90 TPS, 0 is unlimited.
pub const SPEEDS: [(&str, u8); 8] = [
    (crate::i18n::source!(settings.slowest), 6),
    (crate::i18n::source!(playtest.slower), 5),
    (crate::i18n::source!(settings.slow), 4),
    (crate::i18n::source!(object_preview.normal), 3),
    (crate::i18n::source!(settings.fast), 2),
    (crate::i18n::source!(playtest.faster), 1),
    ("90 TPS", vera20k_core::sim::game_options::GAME_SPEED_90_TPS),
    (crate::i18n::source!(playtest.fastest), 0),
];

/// Query current document records, including pending edits, for launch starts.
fn map_starts(doc: &MapDocument) -> Vec<u8> {
    ra2_map_io::playtest::contiguous_player_starts(ra2_map_document::player_starts::from_document(
        doc,
    ))
}

fn country(ui: &mut egui::Ui, id: &str, label: &str, value: &mut u8) {
    ui.horizontal(|ui| {
        ui.label(label);
        egui::ComboBox::from_id_salt(id)
            .selected_text(crate::i18n::text(COUNTRIES[usize::from(*value).min(9)]))
            .show_ui(ui, |ui| {
                for (i, name) in COUNTRIES.iter().enumerate() {
                    ui.selectable_value(value, i as u8, crate::i18n::text(name));
                }
            });
    });
}

fn speed(ui: &mut egui::Ui, options: &mut PlayOptions) {
    let mut position = SPEEDS
        .iter()
        .position(|&(_, speed)| speed == options.speed)
        .unwrap_or(2);
    ui.horizontal(|ui| {
        ui.label(tr!(playtest.game_speed));
        if ui
            .add(
                egui::Slider::new(&mut position, 0..=7).custom_formatter(|n, _| {
                    crate::i18n::text(SPEEDS[(n as usize).min(7)].0).to_owned()
                }),
            )
            .changed()
        {
            options.speed = SPEEDS[position].1;
        }
    });
    ui.small(tr!(playtest.move_right_faster_gameplay_fastest_setting));
}

fn display(ui: &mut egui::Ui, options: &mut PlayOptions, displays: &[PlayDisplay]) {
    if displays.len() <= 1 {
        return;
    }
    ui.horizontal(|ui| {
        let label = ui.label(tr!(playtest.monitor));
        egui::ComboBox::from_id_salt("playtest-display")
            .selected_text(
                displays
                    .iter()
                    .find(|display| options.display.as_ref() == Some(&display.id))
                    .map_or(tr!(playtest.automatic_system_default), |display| {
                        display.label.as_str()
                    }),
            )
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut options.display,
                    None,
                    tr!(playtest.automatic_system_default),
                );
                for display in displays {
                    ui.selectable_value(
                        &mut options.display,
                        Some(display.id.clone()),
                        &display.label,
                    );
                }
            })
            .response
            .labelled_by(label.id);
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
    ui.horizontal(|ui| {
        let label = ui.label(tr!(playtest.game_resolution));
        egui::ComboBox::from_id_salt("playtest-resolution")
            .selected_text(label_for(options.zoom))
            .show_ui(ui, |ui| {
                for zoom in std::iter::once(0).chain((100..=largest).step_by(50)) {
                    ui.selectable_value(&mut options.zoom, zoom, label_for(zoom));
                }
            })
            .response
            .labelled_by(label.id)
            .on_hover_text(tr!(playtest.resolutions_follow_selected_monitor_s));
    });
    ui.small(tr!(playtest.higher_resolutions_show_smaller_objects_more));
    ui.small(tr!(
        playtest.resolutions_monitor_size_width_height,
        width = width,
        height = height
    ));
}

impl Editor {
    pub fn playtest_map_starts(&self) -> Vec<u8> {
        self.session
            .document
            .as_ref()
            .map(map_starts)
            .unwrap_or_default()
    }
    /// Complete settings baseline. Long paths are paginated only by the caller.
    pub fn playtest_control_state(&self) -> serde_json::Value {
        serde_json::json!({"executable":self.executable,"options":self.play_options,"displays":self.play_displays.iter().enumerate().map(|(index,display)|serde_json::json!({"index":index,"id":display.id,"label":display.label,"size":display.size,"primary":display.primary})).collect::<Vec<_>>(),"launch_state":if self.playtest_recovery_pending{"recovering"}else if self.playtest_recovery_error.is_some(){"unavailable"}else if self.launching{"preparing"}else if self.has_active_playtest(){"running"}else{"idle"}})
    }
    /// GUI and external commands publish through the same complete validation.
    /// Missing files and map-specific launch requirements remain launch checks.
    pub fn configure_playtest(
        &mut self,
        executable: String,
        options: PlayOptions,
    ) -> anyhow::Result<()> {
        use anyhow::ensure;
        ensure!(
            executable.chars().count() <= 4096 && !executable.chars().any(char::is_control),
            tr!(playtest.game_path_contain_up_4096_printable)
        );
        ensure!(
            options.ai_bot == self.play_options.ai_bot,
            tr!(playtest.select_remove_bot_extension_settings)
        );
        ensure!(
            options.zoom == 0
                || ((100..=10000).contains(&options.zoom) && options.zoom.is_multiple_of(50)),
            tr!(playtest.set_game_zoom_auto_value_100)
        );
        ensure!(
            options.display == self.play_options.display
                || options.display.is_none()
                || self
                    .play_displays
                    .iter()
                    .any(|display| Some(&display.id) == options.display.as_ref()),
            tr!(playtest.display_unavailable_check_current_display)
        );
        ensure!(
            options.mission_difficulty <= 2
                && options.side <= 9
                && options.color < PLAYER_COLOR_COUNT
                && options.start < ra2_map_io::playtest::MAX_PLAYTEST_PLAYERS
                && options.ai < ra2_map_io::playtest::MAX_PLAYTEST_PLAYERS
                && options.ai_side <= 9
                && options.difficulty <= 3
                && options.tech <= 10
                && options.credits <= i32::MAX as u32
                && vera20k_core::sim::game_options::is_selectable_game_speed(options.speed),
            tr!(playtest.playtest_setting_outside_supported_range)
        );
        self.executable = executable;
        self.play_options = options;
        Ok(())
    }
    pub fn restore_playtest_settings(&mut self, storage: &dyn eframe::Storage) {
        if let Some(settings) = eframe::get_value::<PlaytestSettings>(storage, "playtest-settings")
        {
            self.executable = settings.executable;
            self.play_options = settings.options;
        }
    }

    pub fn save_playtest_settings(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(
            storage,
            "playtest-settings",
            &PlaytestSettings {
                executable: self.executable.clone(),
                options: self.play_options.clone(),
            },
        );
    }

    pub fn refresh_play_displays(&mut self, frame: &eframe::Frame) {
        self.play_displays = frame
            .winit_window()
            .map(|window| {
                let primary = window.primary_monitor();
                window
                    .available_monitors()
                    .filter_map(|monitor| {
                        let id = monitor.name()?;
                        let size = monitor.size();
                        let suffix = if primary.as_ref() == Some(&monitor) {
                            tr!(playtest.primary)
                        } else {
                            ""
                        };
                        Some(PlayDisplay {
                            id,
                            label: format!("{} × {}{suffix}", size.width, size.height),
                            size: [size.width, size.height],
                            primary: primary.as_ref() == Some(&monitor),
                        })
                    })
                    .enumerate()
                    .map(|(index, mut display)| {
                        display.label = tr!(
                            playtest.monitor_summary,
                            arg0 = index + 1,
                            arg1 = display.label
                        );
                        display
                    })
                    .collect()
            })
            .unwrap_or_default();
        if !self
            .play_displays
            .iter()
            .any(|display| self.play_options.display.as_ref() == Some(&display.id))
        {
            self.play_options.display = None;
        }
    }

    pub fn playtest_controls(&mut self, ui: &mut egui::Ui) {
        let previous_executable = self.executable.clone();
        let previous_options = self.play_options.clone();
        let starts = self
            .session
            .document
            .as_ref()
            .map(map_starts)
            .unwrap_or_default();
        let mut invalid = None;
        egui::ScrollArea::vertical()
            .id_salt("playtest-options")
            .auto_shrink([false, false])
            // Reserve the footer for validation, launch and status even when
            // several previous launches need attention.
            .min_scrolled_height(48.)
            .max_height((ui.available_height() - 104.).max(48.))
            .show(ui, |ui| {
                self.playtest_records_ui(ui);
                ui.label(tr!(playtest.playtest_current_map_including_unsaved));
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(
                        &mut self.play_options.mission,
                        false,
                        tr!(playtest.skirmish_configure_ai),
                    );
                    ui.selectable_value(
                        &mut self.play_options.mission,
                        true,
                        tr!(playtest.single_player_mission),
                    );
                });
                ui.separator();
                let o = &mut self.play_options;
                if o.mission {
                    ui.strong(tr!(playtest.mission_difficulty));
                    ui.horizontal_wrapped(|ui| {
                        for (i, label) in [tr!(common.easy), tr!(common.normal), tr!(common.hard)]
                            .iter()
                            .enumerate()
                        {
                            ui.selectable_value(&mut o.mission_difficulty, i as u8, *label);
                        }
                    });
                    ui.small(tr!(playtest.mission_defines_ai_sides_units_credits));
                    if let Some(doc) = &self.session.document {
                        let player = doc.ini_text("Basic", "Player");
                        if !ra2_map_document::mission::ids(
                            doc,
                            ra2_map_document::mission::Kind::House,
                        )
                        .contains(&player)
                        {
                            invalid = Some(
                                tr!(playtest.single_player_missions_require_valid_player)
                                    .to_owned(),
                            );
                        }
                    }
                } else {
                    ui.strong(tr!(playtest.players_ai));
                    ui.checkbox(&mut o.observer, tr!(playtest.observe_ai_battle));
                    if o.observer {
                        ui.small(tr!(playtest.observer_takes_no_map_start_least));
                    }
                    let capacity = o.ai_capacity(starts.len());
                    ui.add_enabled_ui(!o.observer, |ui| {
                        country(
                            ui,
                            "playtest-player-country",
                            tr!(playtest.player_country),
                            &mut o.side,
                        );
                        ui.horizontal(|ui| {
                            ui.label(tr!(common.player_starts));
                            egui::ComboBox::from_id_salt("playtest-start")
                                .selected_text(tr!(common.waypoint_number, start = o.start))
                                .show_ui(ui, |ui| {
                                    for start in &starts {
                                        ui.selectable_value(
                                            &mut o.start,
                                            *start,
                                            tr!(common.waypoint_number, start = start),
                                        );
                                    }
                                });
                        });
                    });
                    ui.horizontal(|ui| {
                        let label = ui.label(tr!(playtest.ai_count));
                        egui::ComboBox::from_id_salt("playtest-ai-count")
                            .selected_text(if o.ai == 0 {
                                tr!(playtest.no_ai_opponents).into()
                            } else {
                                tr!(playtest.ai_opponents, count = o.ai)
                            })
                            .show_ui(ui, |ui| {
                                if !o.observer {
                                    ui.selectable_value(
                                        &mut o.ai,
                                        0,
                                        tr!(playtest.no_ai_opponents),
                                    );
                                }
                                for count in (if o.observer { 2 } else { 1 })..=capacity {
                                    ui.selectable_value(
                                        &mut o.ai,
                                        count,
                                        tr!(playtest.ai_opponents, count = count),
                                    );
                                }
                            })
                            .response
                            .labelled_by(label.id);
                    });
                    ui.add_enabled_ui(o.ai > 0, |ui| {
                        country(
                            ui,
                            "playtest-ai-country",
                            tr!(playtest.ai_country),
                            &mut o.ai_side,
                        );
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr!(playtest.ai_difficulty));
                            // Engine HouseHandicaps: 0 hard, 1 normal, 2 easy, 3 adaptive VERA AI.
                            for (value, label) in [
                                (2, tr!(common.easy)),
                                (1, tr!(common.normal)),
                                (0, tr!(common.hard)),
                                (3, "VERA AI"),
                            ] {
                                ui.selectable_value(&mut o.difficulty, value, label);
                            }
                        });
                    });
                    if o.ai_bot.is_empty() {
                        ui.small(tr!(playtest.ai_control_native_ai));
                    } else {
                        ui.small(tr!(playtest.ai_control_wasm_module_extension_system));
                        ui.small(tr!(playtest.select_validate_remove_module_ai_extension));
                        if o.ai > 0 {
                            match std::fs::symlink_metadata(&o.ai_bot) {
                                Ok(meta) if vera20k_core::util::file_system::is_link(&meta) => {
                                    invalid = Some(tr!(
                                        playtest.failed_read_playtest_ai_module_path,
                                        path = o.ai_bot
                                    ));
                                }
                                Ok(meta) if meta.is_file() => {}
                                _ => {
                                    invalid =
                                        Some(tr!(playtest.ai_wasm_module_file_does_not).into())
                                }
                            }
                        }
                    }
                    ui.small(tr!(
                        playtest.player_starts_available_up_capacity_ai,
                        arg0 = starts.len(),
                        capacity = capacity
                    ));
                    ui.small(tr!(playtest.all_ai_opponents_use_country_difficulty));
                    if o.ai >= PLAYER_COLOR_COUNT {
                        ui.small(tr!(playtest.above_8_players_existing_8_colors));
                    }
                    if o.observer && o.ai < 2 {
                        invalid = Some(tr!(playtest.observing_ai_battle_requires_least_2).into());
                    } else if !o.observer && !starts.contains(&o.start) {
                        invalid =
                            Some(tr!(playtest.playtest_starts_numbered_consecutively).to_owned());
                    } else if o.ai > capacity {
                        invalid = Some(tr!(
                            playtest.map_supports_up_capacity_ai_opponents,
                            capacity = capacity
                        ));
                    }
                }
                ui.separator();
                display(ui, o, &self.play_displays);
                ui.checkbox(&mut o.full_screen, tr!(playtest.fullscreen));
                let surface = resolution_surface(o, &self.play_displays);
                resolution(ui, o, surface);
                speed(ui, o);
                if !o.mission {
                    egui::CollapsingHeader::new(tr!(playtest.credits_units_game_rules))
                        .id_salt("playtest-game-rules")
                        .show(ui, |ui| {
                            ui.add(
                                egui::DragValue::new(&mut o.credits)
                                    .range(0..=1_000_000)
                                    .prefix(tr!(playtest.starting_credits)),
                            );
                            ui.add(
                                egui::Slider::new(&mut o.units, 0..=50)
                                    .text(tr!(playtest.starting_units)),
                            );
                            ui.add(
                                egui::Slider::new(&mut o.tech, 0..=10)
                                    .text(tr!(playtest.tech_level)),
                            );
                            ui.add_enabled(
                                !o.observer,
                                egui::Slider::new(&mut o.color, 0..=PLAYER_COLOR_COUNT - 1)
                                    .text(tr!(playtest.player_color)),
                            );
                            ui.add(
                                egui::DragValue::new(&mut o.seed).prefix(tr!(playtest.random_seed)),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.label(tr!(settings.fog_war));
                                let choices = [
                                    (PlaytestFog::Map, tr!(common.use_default)),
                                    (PlaytestFog::On, tr!(settings.enabled)),
                                    (PlaytestFog::Off, tr!(common.off)),
                                ];
                                egui::ComboBox::from_id_salt("playtest-fog")
                                    .selected_text(
                                        choices
                                            .iter()
                                            .find(|(mode, _)| *mode == o.fog_of_war)
                                            .unwrap()
                                            .1,
                                    )
                                    .show_ui(ui, |ui| {
                                        for (mode, label) in choices {
                                            ui.selectable_value(&mut o.fog_of_war, mode, label);
                                        }
                                    })
                                    .response
                                    .accessible_name(tr!(settings.fog_war));
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut o.superweapons, tr!(playtest.superweapons));
                                ui.checkbox(&mut o.crates, tr!(common.random_crates));
                                // A no-bases map temporarily overrides the saved preference.
                                let bases = self
                                    .session
                                    .document
                                    .as_ref()
                                    .is_none_or(ra2_map_document::map_settings::starting_bases);
                                let mut short_game = bases && o.short_game;
                                if ui
                                    .add_enabled(
                                        bases,
                                        egui::Checkbox::new(
                                            &mut short_game,
                                            tr!(playtest.short_game),
                                        ),
                                    )
                                    .changed()
                                {
                                    o.short_game = short_game;
                                }
                            });
                        });
                }
                egui::CollapsingHeader::new(tr!(playtest.game_executable))
                    .id_salt("playtest-game-executable")
                    .show(ui, |ui| {
                        if theme::path_entry(
                            ui,
                            &mut self.executable,
                            tr!(playtest.full_path_vera20k_exe),
                            tr!(common.choose),
                        ) && let Some(path) = rfd::FileDialog::new()
                            .add_filter("VERA20k", &["exe"])
                            .pick_file()
                        {
                            self.executable = path.display().to_string();
                        }
                    });
            });
        if self.executable != previous_executable || self.play_options != previous_options {
            let executable = std::mem::replace(&mut self.executable, previous_executable);
            let options = std::mem::replace(&mut self.play_options, previous_options);
            if let Err(error) = self.configure_playtest(executable, options) {
                invalid = Some(error.to_string());
            }
        }
        if !Path::new(&self.executable).is_file() {
            invalid = Some(tr!(playtest.select_vera20k_exe_under_game_executable).into());
        }
        if self.session.document.is_none() {
            invalid = Some(tr!(playtest.open_create_editable_map_first).into());
        }
        if let Some(message) = &invalid {
            ui.colored_label(theme::WARNING, message);
        }
        ui.separator();
        if ui
            .add_enabled(
                invalid.is_none() && self.can_start_playtest() && !self.gesture_active(),
                theme::primary(if self.launching {
                    tr!(playtest.preparing_playtest)
                } else {
                    tr!(playtest.launch_playtest)
                }),
            )
            .clicked()
        {
            self.play();
        }
        // The workbench also reports unrelated map edits and tool hints.
        if !self.playtest_status.is_empty() && self.status == self.playtest_status {
            ui.add(egui::Label::new(&self.status).truncate())
                .on_hover_text(&self.status);
        }
    }

    fn playtest_records_ui(&mut self, ui: &mut egui::Ui) {
        if self.playtest_recovery_pending {
            ui.label(tr!(playtest.checking_last_playtest));
        }
        if let Some(error) = &self.playtest_recovery_error {
            ui.colored_label(theme::WARNING, error);
            if ui.button(tr!(playtest.check_playtest_again)).clicked() {
                self.playtest_recovery_retry = true;
            }
        }
        let unresolved: Vec<_> = self
            .playtest_recovery_notices
            .iter()
            .filter(|(_, status, _)| status == "uncertain")
            .map(|(saved, _, _)| (saved.client.clone(), saved.launch_id.clone()))
            .collect();
        for (client, launch_id) in unresolved {
            ui.horizontal_wrapped(|ui| {
                ui.label(tr!(playtest.no_process_information_saved_last_playtest))
                    .on_hover_text(&launch_id);
                if ui
                    .push_id(&launch_id, |ui| ui.button(tr!(playtest.mark_resolved)))
                    .inner
                    .on_hover_text(tr!(playtest.after_reviewing_last_playtest_save_result))
                    .clicked()
                    && let Err(error) = self.dismiss_uncertain_playtest(&client, &launch_id)
                {
                    self.set_playtest_status(error.to_string());
                }
            });
        }
        let record_errors: Vec<_> = self
            .playtest_tracking
            .iter()
            .filter_map(|(id, tracking)| {
                tracking
                    .error()
                    .map(|error| tr!(playtest.playtest_record_id_error, id = id, error = error))
            })
            .collect();
        if !record_errors.is_empty() {
            ui.colored_label(theme::WARNING, tr!(playtest.playtest_record_not_saved))
                .on_hover_text(record_errors.join("\n"));
            if ui
                .button(tr!(playtest.retry_saving_playtest_records))
                .clicked()
            {
                self.retry_playtest_records();
            }
        }
        let finished: Vec<_> = self
            .playtest_tracking
            .values()
            .filter(|tracking| {
                matches!(tracking.saved().phase.as_str(), "exited" | "failed")
                    && self
                        .playtest_record_status(&tracking.saved().launch_id)
                        .is_some_and(|(saved, _)| saved)
                    && !self.playtest_forget_status(&tracking.saved().launch_id).0
            })
            .map(|tracking| {
                (
                    tracking.saved().client.clone(),
                    tracking.saved().launch_id.clone(),
                )
            })
            .collect();
        if !finished.is_empty()
            && ui
                .button(tr!(playtest.clear_finished_records))
                .on_hover_text(tr!(playtest.clear_finished_playtest_records_keep_logs))
                .clicked()
        {
            for (client, launch_id) in finished {
                if let Err(error) = self.forget_playtest(&client, &launch_id) {
                    self.set_playtest_status(error.to_string());
                }
            }
        }
        if self.playtest_forgetting.values().any(Option::is_none) {
            ui.label(tr!(playtest.clearing_playtest_records));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(25));
        }
        for error in self.playtest_forgetting.values().flatten() {
            ui.colored_label(
                theme::WARNING,
                tr!(playtest.could_not_clear_playtest_records),
            )
            .on_hover_text(error);
        }
        if self.playtest_tracking.len() >= 200 {
            ui.colored_label(
                theme::WARNING,
                tr!(editing.playtest_history_full_clear_finished_records),
            );
        }
        for runtime in self
            .playtest_observations()
            .into_iter()
            .filter(|runtime| runtime.phase == "running")
        {
            let folder = tr!(common.log_entry, arg0 = runtime.folder.display());
            let launch_id = runtime.launch_id;
            ui.add(egui::Label::new(&folder).truncate())
                .on_hover_text(&folder);
            if ui
                .push_id(&launch_id, |ui| ui.button(tr!(playtest.stop_playtest)))
                .inner
                .clicked()
                && let Err(e) = self.stop_playtest(&launch_id)
            {
                self.set_playtest_status(e.to_string());
            }
        }
    }
}

#[cfg(test)]
mod tests;
