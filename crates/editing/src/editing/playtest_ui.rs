//! Playtest settings, launch validation and process recovery.
mod controls;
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

    pub fn playtest_window(&mut self, ctx: &egui::Context, open: &mut bool, has_draft: bool) {
        theme::window(
            ctx,
            tr!(map.vera20k_playtest_settings),
            "playtest-settings",
            egui::vec2(580., 590.),
        )
        .open(open)
        .resizable(true)
        .show(ctx, |ui| {
            if has_draft {
                ui.colored_label(
                    theme::WARNING,
                    tr!(map.finish_cancel_mission_input_apply_edits),
                );
            }
            ui.add_enabled_ui(!has_draft, |ui| self.playtest_controls(ui));
        });
    }

    pub fn playtest_controls(&mut self, ui: &mut egui::Ui) {
        let mut executable = self.executable.clone();
        let mut options = self.play_options.clone();
        let starts = self.playtest_map_starts();

        // The workbench also reports unrelated map edits and tool hints.
        let show_status = !self.playtest_status.is_empty() && self.status == self.playtest_status;
        let footer_height = if show_status { 76. } else { 54. };
        // Keep the launch action outside the scrolling form, even during recovery.
        egui::ScrollArea::vertical()
            .id_salt("playtest-options")
            .auto_shrink([false, false])
            .min_scrolled_height(48.)
            .max_height((ui.available_height() - footer_height).max(48.))
            .show(ui, |ui| {
                self.playtest_records_ui(ui);
                ui.spacing_mut().item_spacing.y = 6.;
                controls::mode(ui, &mut options.mission);
                if options.mission {
                    controls::mission(ui, &mut options);
                } else {
                    let bases = self
                        .session
                        .document
                        .as_ref()
                        .is_none_or(ra2_map_document::map_settings::starting_bases);
                    controls::skirmish(ui, &mut options, &starts, bases);
                }
                controls::display(ui, &mut options, &self.play_displays);
                controls::executable(ui, &mut executable);
            });

        let mut invalid = None;
        if (executable != self.executable || options != self.play_options)
            && let Err(error) = self.configure_playtest(executable, options)
        {
            invalid = Some(error.to_string());
        }
        if self.session.document.is_none() {
            invalid = Some(tr!(playtest.open_create_editable_map_first).into());
        } else if !Path::new(&self.executable).is_file() {
            invalid = Some(tr!(playtest.select_vera20k_exe_under_game_executable).into());
        } else if invalid.is_none() {
            invalid = self.playtest_mode_error(&starts);
        }
        self.playtest_footer(ui, invalid.as_deref());
        if show_status {
            ui.add(egui::Label::new(&self.playtest_status).truncate())
                .on_hover_text(&self.playtest_status);
        }
    }

    fn playtest_mode_error(&self, starts: &[u8]) -> Option<String> {
        let o = &self.play_options;
        if o.mission {
            let doc = self.session.document.as_ref()?;
            let player = doc.ini_text("Basic", "Player");
            return (!ra2_map_document::mission::ids(doc, ra2_map_document::mission::Kind::House)
                .contains(&player))
            .then(|| tr!(playtest.single_player_missions_require_valid_player).to_owned());
        }

        let capacity = o.ai_capacity(starts.len());
        if o.observer && o.ai < 2 {
            return Some(tr!(playtest.observing_ai_battle_requires_least_2).into());
        }
        if !o.observer && !starts.contains(&o.start) {
            return Some(tr!(playtest.playtest_starts_numbered_consecutively).into());
        }
        if o.ai > capacity {
            return Some(tr!(
                playtest.map_supports_up_capacity_ai_opponents,
                capacity = capacity
            ));
        }
        if o.ai > 0 && !o.ai_bot.is_empty() {
            match std::fs::symlink_metadata(&o.ai_bot) {
                Ok(meta) if vera20k_core::util::file_system::is_link(&meta) => {
                    return Some(tr!(
                        playtest.failed_read_playtest_ai_module_path,
                        path = o.ai_bot
                    ));
                }
                Ok(meta) if meta.is_file() => {}
                _ => return Some(tr!(playtest.ai_wasm_module_file_does_not).into()),
            }
        }
        None
    }

    fn playtest_footer(&mut self, ui: &mut egui::Ui, invalid: Option<&str>) {
        ui.separator();
        ui.allocate_ui_with_layout(
            egui::vec2(ui.available_width(), 34.),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                if ui
                    .add_enabled(
                        invalid.is_none() && self.can_start_playtest() && !self.gesture_active(),
                        theme::primary(if self.launching {
                            tr!(playtest.preparing_playtest)
                        } else {
                            tr!(playtest.launch_playtest)
                        })
                        .min_size(egui::vec2(110., 32.)),
                    )
                    .clicked()
                {
                    self.play();
                }
                let (message, color) = match invalid {
                    Some(error) => (error, theme::WARNING),
                    None => (
                        tr!(playtest.playtest_current_map_including_unsaved),
                        theme::MUTED,
                    ),
                };
                // Keep long paths from pushing the launch button outside the window.
                // A truncated label automatically exposes the full message on hover.
                let mut job = egui::text::LayoutJob::simple(
                    message.to_owned(),
                    egui::TextStyle::Body.resolve(ui.style()),
                    color,
                    ui.available_width(),
                );
                job.wrap.max_rows = 2;
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(job).wrap());
                });
            },
        );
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
            let folder = tr!(
                common.log_entry,
                arg0 = crate::labels::path(&runtime.folder)
            );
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
