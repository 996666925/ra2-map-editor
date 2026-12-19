//! Completion-driven building preview timeline.
//! `controls` reports only enable/disable and manual seek changes. Process work,
//! repaint scheduling and current-response identity checks belong to the caller.
use super::*;
use ra2_map_assets::building_animation_clock::MAX_BUILDING_ANIMATION_TICKS;

#[derive(Clone, Debug)]
pub(super) struct Timeline {
    pub enabled: bool,
    pub tick: u32,
    playing: bool,
    // Some(deadline): armed. None while playing: await the accepted sample.
    due: Option<f64>,
    fps: u32,
}

impl Default for Timeline {
    fn default() -> Self {
        Self {
            enabled: false,
            tick: 0,
            playing: false,
            due: None,
            fps: 15,
        }
    }
}

impl Timeline {
    /// Draw the same control rows when disabled, retaining their layout space.
    /// True requests either the activity pose or the published/static pose after
    /// a toggle, or the newly selected manual tick. Play/pause/rate are not seeks.
    pub fn controls(&mut self, ui: &mut egui::Ui, playback_available: bool) -> bool {
        // A failed sample must be explicitly retried or changed. Otherwise Play
        // would claim to run while the caller cannot dispatch another sample.
        if !playback_available {
            self.stop();
        }
        let now = ui.input(|input| input.time);
        let mut request = false;
        let mut seek = None;
        let mut toggle_playback = false;
        let mut fps = self.fps;

        ui.push_id("building-activity-timeline", |ui| {
            if ui
                .checkbox(
                    &mut self.enabled,
                    tr!(object_preview.enable_building_animation),
                )
                .changed()
            {
                self.stop();
                request = true;
            }
            if !self.enabled {
                self.stop();
            }

            ui.add_enabled_ui(self.enabled, |ui| {
                // Keep transport separate from numeric inputs: both languages
                // fit a 240-point inspector without value-dependent wrapping.
                ui.horizontal(|ui| {
                    let height = ui.spacing().interact_size.y;
                    if ui
                        .add_sized(
                            [36.0, height],
                            egui::Button::new("0").wrap_mode(egui::TextWrapMode::Extend),
                        )
                        .accessible_name(tr!(object_preview.go_frame_0))
                        .clicked()
                    {
                        seek = Some(0);
                    }
                    if ui
                        .add_enabled_ui(self.tick > 0, |ui| {
                            ui.add_sized(
                                [36.0, height],
                                egui::Button::new("-1").wrap_mode(egui::TextWrapMode::Extend),
                            )
                        })
                        .inner
                        .accessible_name(tr!(object_preview.previous_frame))
                        .clicked()
                    {
                        seek = Some(self.tick.saturating_sub(1));
                    }
                    if ui
                        .add_enabled_ui(self.tick < MAX_BUILDING_ANIMATION_TICKS, |ui| {
                            ui.add_sized(
                                [36.0, height],
                                egui::Button::new("+1").wrap_mode(egui::TextWrapMode::Extend),
                            )
                        })
                        .inner
                        .accessible_name(tr!(object_preview.next_frame))
                        .clicked()
                    {
                        seek = Some(self.tick.saturating_add(1));
                    }
                    let label = if self.playing() {
                        tr!(common.pause)
                    } else {
                        tr!(common.play)
                    };
                    // Full Play/Pause labels fit; the button never changes width.
                    toggle_playback = ui
                        .add_enabled_ui(
                            playback_available
                                && (self.playing() || self.tick < MAX_BUILDING_ANIMATION_TICKS),
                            |ui| {
                                ui.add_sized(
                                    [64.0, height],
                                    egui::Button::new(label).wrap_mode(egui::TextWrapMode::Extend),
                                )
                            },
                        )
                        .inner
                        .clicked();
                });
                ui.horizontal(|ui| {
                    let height = ui.spacing().interact_size.y;
                    let label = ui.label(tr!(object_preview.logic_frames));
                    let mut tick = self.tick.min(MAX_BUILDING_ANIMATION_TICKS);
                    let input = ui
                        .add_sized(
                            [82.0, height],
                            egui::DragValue::new(&mut tick)
                                .range(0..=MAX_BUILDING_ANIMATION_TICKS)
                                .speed(1)
                                .max_decimals(0)
                                .min_size(egui::vec2(82.0, height))
                                // All valid values fit. A long temporary edit
                                // scrolls internally instead of moving siblings.
                                .clip_text(true),
                        )
                        .labelled_by(label.id)
                        .accessible_name(tr!(object_preview.logic_frames));
                    // Enter is an explicit seek even when the numeric value is
                    // unchanged: it pauses playback, but does not request again.
                    if input.changed()
                        || (input.lost_focus()
                            && ui.input(|input| input.key_pressed(egui::Key::Enter)))
                    {
                        seek = Some(tick);
                    }
                });
                ui.horizontal(|ui| {
                    let height = ui.spacing().interact_size.y;
                    let label = ui.label(tr!(object_preview.preview_rate));
                    ui.add_sized(
                        [72.0, height],
                        egui::DragValue::new(&mut fps)
                            .range(1..=60)
                            .speed(1)
                            .max_decimals(0)
                            .min_size(egui::vec2(72.0, height))
                            .clip_text(true)
                            .suffix(" fps"),
                    )
                    .labelled_by(label.id)
                    .accessible_name(tr!(object_preview.preview_rate));
                });
            });
        });

        self.set_fps(fps, now);
        if let Some(tick) = seek {
            // An explicit manual seek wins over a same-frame playback action.
            request |= self.seek(tick);
        } else if toggle_playback {
            self.toggle_playback(now);
        }
        request
    }

    /// Advance at most one logical tick. A dispatched tick consumes the deadline
    /// until `accepted`, even if the caller accidentally keeps `ready == true`.
    /// Busy work is never superseded by automatic playback.
    pub fn advance(&mut self, now: f64, ready: bool) -> bool {
        if !self.enabled {
            self.stop();
            return false;
        }
        if self.tick >= MAX_BUILDING_ANIMATION_TICKS {
            self.tick = MAX_BUILDING_ANIMATION_TICKS;
            self.stop();
            return false;
        }
        if !self.playing || !ready || !now.is_finite() {
            return false;
        }
        let Some(due) = self.due else {
            return false;
        };
        if now < due {
            return false;
        }

        self.tick += 1;
        self.due = None;
        if self.tick == MAX_BUILDING_ANIMATION_TICKS {
            // The final tick still needs its request; only further playback ends.
            self.stop();
        }
        true
    }

    /// Call only for the successfully accepted current sample, after identity
    /// validation and presentation. `finished` means animation exhaustion, not
    /// merely a completed request, an empty frame, or an old response.
    pub fn accepted(&mut self, now: f64, finished: bool) {
        if finished
            || !self.enabled
            || self.tick >= MAX_BUILDING_ANIMATION_TICKS
            || !now.is_finite()
        {
            self.stop();
        } else if self.playing {
            self.due = Some(now + self.interval());
        } else {
            self.due = None;
        }
    }

    /// Stop transport only. Keep the enabled flag, selected tick and rate.
    pub fn stop(&mut self) {
        self.playing = false;
        self.due = None;
    }

    #[cfg(test)]
    pub(super) fn set_enabled(&mut self, enabled: bool) -> bool {
        if self.enabled == enabled {
            return false;
        }
        self.enabled = enabled;
        self.stop();
        true
    }

    #[cfg(test)]
    pub(super) fn seek_to(&mut self, tick: u32) -> bool {
        self.seek(tick)
    }

    #[cfg(test)]
    pub(super) fn set_playing(&mut self, playing: bool, now: f64) {
        if playing {
            self.toggle_playback(now);
        } else {
            self.stop();
        }
    }

    pub fn playing(&self) -> bool {
        self.enabled && self.playing && self.tick < MAX_BUILDING_ANIMATION_TICKS
    }

    fn interval(&self) -> f64 {
        1.0 / f64::from(self.fps.clamp(1, 60))
    }

    fn seek(&mut self, tick: u32) -> bool {
        self.stop();
        let tick = tick.min(MAX_BUILDING_ANIMATION_TICKS);
        let changed = self.tick != tick;
        self.tick = tick;
        changed
    }

    fn toggle_playback(&mut self, now: f64) {
        if self.playing {
            self.stop();
        } else if self.enabled && self.tick < MAX_BUILDING_ANIMATION_TICKS && now.is_finite() {
            self.playing = true;
            self.due = Some(now + self.interval());
        }
    }

    fn set_fps(&mut self, fps: u32, now: f64) {
        let fps = fps.clamp(1, 60);
        if self.fps == fps {
            return;
        }
        self.fps = fps;
        // Preserve the acceptance latch while an automatic request is in flight.
        // An already-armed deadline is restarted at the new preview interval.
        if self.playing && self.due.is_some() {
            if now.is_finite() {
                self.due = Some(now + self.interval());
            } else {
                self.stop();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(now: f64) -> Timeline {
        let mut timeline = Timeline {
            enabled: true,
            ..Default::default()
        };
        timeline.toggle_playback(now);
        timeline
    }

    #[test]
    fn default_matches_native_tick_budget_and_preview_rate() {
        let timeline = Timeline::default();
        assert_eq!(MAX_BUILDING_ANIMATION_TICKS, 4096);
        assert!(!timeline.enabled);
        assert_eq!(timeline.tick, 0);
        assert_eq!(timeline.fps, 15);
        assert!(!timeline.playing());
        assert_eq!(timeline.due, None);
    }

    #[test]
    fn shared_native_controls_enable_seek_pause_and_play_with_gui_timing_rules() {
        let mut timeline = Timeline::default();
        assert!(timeline.set_enabled(true));
        assert!(!timeline.set_enabled(true));
        assert!(timeline.seek_to(12));
        assert_eq!(timeline.tick, 12);
        timeline.set_playing(true, 5.0);
        assert!(timeline.playing());
        assert!(!timeline.advance(5.01, true));
        timeline.set_playing(false, 5.01);
        assert!(!timeline.playing());
        assert_eq!(timeline.tick, 12);
        timeline.set_playing(true, 6.0);
        let due = 6.0 + timeline.interval();
        assert!(timeline.advance(due, true));
        assert_eq!(timeline.tick, 13);
        assert!(timeline.set_enabled(false));
        assert!(!timeline.playing());
    }

    #[test]
    fn play_and_pause_do_not_change_the_selected_tick() {
        let mut timeline = running(10.0);
        assert!(timeline.playing());
        assert_eq!(timeline.tick, 0);
        assert!(!timeline.advance(10.0, true));
        timeline.toggle_playback(10.01);
        assert!(!timeline.playing());
        assert_eq!(timeline.tick, 0);
        assert!(!timeline.advance(100.0, true));
    }

    #[test]
    fn busy_work_is_not_advanced_or_cancelled_even_after_deadline() {
        let mut timeline = running(0.0);
        let due = timeline.due;
        for now in [0.1, 1.0, 100.0] {
            assert!(!timeline.advance(now, false));
            assert_eq!(timeline.tick, 0);
            assert_eq!(timeline.due, due);
            assert!(timeline.playing());
        }
        // The host acknowledges the previously busy work before the next step.
        timeline.accepted(100.0, false);
        assert!(!timeline.advance(100.01, true));
        assert!(timeline.advance(100.1, true));
        assert_eq!(timeline.tick, 1);
    }

    #[test]
    fn each_automatic_request_requires_an_acceptance_even_if_ready_stays_true() {
        let mut timeline = running(0.0);
        assert!(timeline.advance(0.1, true));
        assert_eq!(timeline.tick, 1);
        assert_eq!(timeline.due, None);
        assert!(!timeline.advance(100.0, true));
        timeline.accepted(100.0, false);
        assert!(!timeline.advance(100.01, true));
        assert!(timeline.advance(100.1, true));
        assert_eq!(timeline.tick, 2);
    }

    #[test]
    fn deadline_is_inclusive_and_delays_never_trigger_catch_up_loops() {
        let mut timeline = running(3.0);
        let due = timeline.due.unwrap();
        assert!(!timeline.advance(due - 0.0001, true));
        assert!(timeline.advance(due, true));
        timeline.accepted(4.0, false);
        assert!(timeline.advance(10_000.0, true));
        assert_eq!(timeline.tick, 2);
        assert!(!timeline.advance(10_001.0, true));
    }

    #[test]
    fn manual_seek_stops_and_repeated_or_clamped_values_do_not_request() {
        let mut timeline = running(0.0);
        assert!(timeline.seek(12));
        assert_eq!(timeline.tick, 12);
        assert!(!timeline.playing());
        assert_eq!(timeline.due, None);
        timeline.toggle_playback(1.0);
        assert!(!timeline.seek(12));
        assert!(!timeline.playing());
        assert!(timeline.seek(u32::MAX));
        assert_eq!(timeline.tick, MAX_BUILDING_ANIMATION_TICKS);
        assert!(!timeline.seek(MAX_BUILDING_ANIMATION_TICKS));
        assert!(timeline.seek(0));
        assert!(!timeline.seek(0));
    }

    #[test]
    fn final_tick_is_requested_once_then_transport_stops() {
        let mut timeline = running(0.0);
        timeline.tick = MAX_BUILDING_ANIMATION_TICKS - 1;
        assert!(timeline.advance(0.1, true));
        assert_eq!(timeline.tick, MAX_BUILDING_ANIMATION_TICKS);
        assert!(!timeline.playing());
        assert!(!timeline.advance(10.0, true));
        timeline.accepted(10.0, false);
        timeline.toggle_playback(11.0);
        assert!(!timeline.playing());
        assert!(!timeline.advance(12.0, true));
    }

    #[test]
    fn finished_stops_but_an_ordinary_or_empty_accepted_frame_does_not() {
        let mut timeline = running(0.0);
        timeline.accepted(1.0, false);
        assert!(timeline.playing());
        assert!(timeline.due.unwrap() > 1.0);
        timeline.accepted(2.0, true);
        assert!(!timeline.playing());
        assert_eq!(timeline.due, None);
        assert!(!timeline.advance(100.0, true));
    }

    #[test]
    fn accepting_after_pause_does_not_restart_playback() {
        let mut timeline = running(0.0);
        assert!(timeline.advance(0.1, true));
        timeline.stop();
        timeline.accepted(1.0, false);
        assert!(!timeline.playing());
        assert_eq!(timeline.due, None);
        assert!(!timeline.advance(2.0, true));
    }

    #[test]
    fn disable_or_stop_preserves_tick_and_rate() {
        let mut timeline = running(0.0);
        timeline.tick = 17;
        timeline.set_fps(24, 0.0);
        timeline.stop();
        assert!(timeline.enabled);
        assert_eq!((timeline.tick, timeline.fps), (17, 24));
        timeline.toggle_playback(1.0);
        timeline.enabled = false;
        assert!(!timeline.advance(2.0, true));
        assert!(!timeline.playing());
        assert_eq!(timeline.due, None);
        assert_eq!((timeline.tick, timeline.fps), (17, 24));
    }

    #[test]
    fn rate_is_clamped_and_does_not_release_an_in_flight_acceptance_latch() {
        let mut timeline = running(0.0);
        timeline.set_fps(0, 2.0);
        assert_eq!(timeline.fps, 1);
        assert_eq!(timeline.due, Some(3.0));
        timeline.set_fps(100, 2.0);
        assert_eq!(timeline.fps, 60);
        assert!((timeline.due.unwrap() - (2.0 + 1.0 / 60.0)).abs() < 1e-10);
        assert!(timeline.advance(3.0, true));
        timeline.set_fps(30, 4.0);
        assert_eq!(timeline.due, None);
        assert!(!timeline.advance(100.0, true));
        timeline.accepted(100.0, false);
        assert!((timeline.due.unwrap() - (100.0 + 1.0 / 30.0)).abs() < 1e-10);
    }

    #[test]
    fn nonfinite_times_do_not_advance_or_schedule_invalid_deadlines() {
        let mut timeline = running(0.0);
        for now in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(!timeline.advance(now, true));
        }
        assert_eq!(timeline.tick, 0);
        timeline.accepted(f64::NAN, false);
        assert!(!timeline.playing());
        assert_eq!(timeline.due, None);
        timeline.toggle_playback(f64::INFINITY);
        assert!(!timeline.playing());
    }

    mod ui {
        use super::*;
        use egui_kittest::{
            Harness,
            kittest::{NodeT as _, Queryable as _},
        };

        #[derive(Default)]
        struct UiState {
            timeline: Timeline,
            requests: usize,
            layout: Option<LayoutRects>,
        }

        #[derive(Clone, Copy)]
        struct LayoutRects {
            inspector: egui::Rect,
            clip: egui::Rect,
            following: egui::Rect,
            canvas: egui::Rect,
        }

        fn install_fonts(ctx: &egui::Context) {
            theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        }

        fn harness(enabled: bool) -> Harness<'static, UiState> {
            let mut harness = Harness::builder()
                .with_size([420.0, 180.0])
                .with_accessibility_check(false)
                .with_max_steps(24)
                .with_context_setup(install_fonts)
                .build_ui_state(
                    |ui, state: &mut UiState| {
                        if state.timeline.controls(ui, true) {
                            state.requests += 1;
                        }
                    },
                    UiState {
                        timeline: Timeline {
                            enabled,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                );
            harness.run();
            harness
        }

        fn click(harness: &mut Harness<'_, UiState>, label: &str) {
            harness.get_by_label(label).click();
            harness.run();
        }

        fn set_number(harness: &mut Harness<'_, UiState>, label: &str, value: f64) {
            harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                .set_value_accesskit(value);
            harness.run();
        }

        #[test]
        fn disabled_controls_keep_placeholders_and_only_toggles_request() {
            let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
            let mut harness = harness(false);
            let spin = egui::accesskit::Role::SpinButton;
            let tick_rect = harness
                .get_by_role_and_label(spin, tr!(object_preview.logic_frames))
                .rect();
            let rate_rect = harness
                .get_by_role_and_label(spin, tr!(object_preview.preview_rate))
                .rect();
            assert!(
                harness
                    .get_by_role_and_label(spin, tr!(object_preview.logic_frames))
                    .accesskit_node()
                    .is_disabled()
            );
            assert!(
                harness
                    .get_by_role_and_label(spin, tr!(object_preview.preview_rate))
                    .accesskit_node()
                    .is_disabled()
            );
            assert!(
                harness
                    .get_by_label(tr!(common.play))
                    .accesskit_node()
                    .is_disabled()
            );
            assert_eq!(harness.state().requests, 0);

            click(&mut harness, tr!(object_preview.enable_building_animation));
            assert!(harness.state().timeline.enabled);
            assert_eq!(harness.state().requests, 1);
            assert!(
                !harness
                    .get_by_role_and_label(spin, tr!(object_preview.logic_frames))
                    .accesskit_node()
                    .is_disabled()
            );
            assert_eq!(
                harness
                    .get_by_role_and_label(spin, tr!(object_preview.logic_frames))
                    .rect(),
                tick_rect
            );
            assert_eq!(
                harness
                    .get_by_role_and_label(spin, tr!(object_preview.preview_rate))
                    .rect(),
                rate_rect
            );

            click(&mut harness, tr!(object_preview.enable_building_animation));
            assert!(!harness.state().timeline.enabled);
            assert_eq!(harness.state().requests, 2);
            assert_eq!(
                harness
                    .get_by_role_and_label(spin, tr!(object_preview.logic_frames))
                    .rect(),
                tick_rect
            );
            assert_eq!(
                harness
                    .get_by_role_and_label(spin, tr!(object_preview.preview_rate))
                    .rect(),
                rate_rect
            );
        }

        #[test]
        fn play_pause_and_rate_controls_never_request_a_sample() {
            let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
            let mut harness = harness(true);
            click(&mut harness, tr!(common.play));
            assert!(harness.state().timeline.playing());
            assert_eq!(harness.state().requests, 0);
            set_number(&mut harness, tr!(object_preview.preview_rate), 60.0);
            assert_eq!(harness.state().timeline.fps, 60);
            assert!(harness.state().timeline.playing());
            assert_eq!(harness.state().requests, 0);
            click(&mut harness, tr!(common.pause));
            assert!(!harness.state().timeline.playing());
            assert_eq!(harness.state().timeline.tick, 0);
            assert_eq!(harness.state().requests, 0);
        }

        #[test]
        fn step_and_reset_pause_and_repeated_zero_does_not_request() {
            let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
            let mut harness = harness(true);
            click(&mut harness, tr!(common.play));
            click(&mut harness, tr!(object_preview.next_frame));
            assert_eq!(harness.state().timeline.tick, 1);
            assert!(!harness.state().timeline.playing());
            assert_eq!(harness.state().requests, 1);
            click(&mut harness, tr!(object_preview.go_frame_0));
            assert_eq!(harness.state().timeline.tick, 0);
            assert_eq!(harness.state().requests, 2);
            click(&mut harness, tr!(object_preview.go_frame_0));
            assert_eq!(harness.state().requests, 2);
            assert!(
                harness
                    .get_by_label(tr!(object_preview.previous_frame))
                    .accesskit_node()
                    .is_disabled()
            );
        }

        #[test]
        fn numeric_seek_and_rate_clamp_without_duplicate_requests() {
            let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
            let mut harness = harness(true);
            click(&mut harness, tr!(common.play));
            set_number(&mut harness, tr!(object_preview.logic_frames), 12.0);
            assert_eq!(harness.state().timeline.tick, 12);
            assert!(!harness.state().timeline.playing());
            assert_eq!(harness.state().requests, 1);
            set_number(&mut harness, tr!(object_preview.logic_frames), 12.0);
            assert_eq!(harness.state().requests, 1);
            set_number(&mut harness, tr!(object_preview.logic_frames), 5000.0);
            assert_eq!(harness.state().timeline.tick, MAX_BUILDING_ANIMATION_TICKS);
            assert_eq!(harness.state().requests, 2);
            assert!(
                harness
                    .get_by_label(tr!(object_preview.next_frame))
                    .accesskit_node()
                    .is_disabled()
            );
            assert!(
                harness
                    .get_by_label(tr!(common.play))
                    .accesskit_node()
                    .is_disabled()
            );
            set_number(&mut harness, tr!(object_preview.preview_rate), 0.0);
            assert_eq!(harness.state().timeline.fps, 1);
            set_number(&mut harness, tr!(object_preview.preview_rate), 100.0);
            assert_eq!(harness.state().timeline.fps, 60);
            assert_eq!(harness.state().requests, 2);
        }

        #[test]
        fn keyboard_commit_of_same_tick_pauses_without_a_request() {
            let _language = crate::i18n::enter(crate::i18n::Language::Chinese);
            let mut harness = harness(true);
            harness.state_mut().timeline.tick = 17;
            click(&mut harness, tr!(common.play));
            harness
                .get_by_role_and_label(
                    egui::accesskit::Role::SpinButton,
                    tr!(object_preview.logic_frames),
                )
                .focus();
            harness.run();
            harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
            harness.event(egui::Event::Text("17".into()));
            harness.key_press(egui::Key::Enter);
            harness.run();
            assert_eq!(harness.state().timeline.tick, 17);
            assert!(!harness.state().timeline.playing());
            assert_eq!(harness.state().requests, 0);
        }

        // Like the real inspector, use a bounded panel and its actual scroll
        // clip, not just the outer window. No installation or process is used.
        fn narrow_harness(enabled: bool, ppp: f32) -> Harness<'static, UiState> {
            let mut harness = Harness::builder()
                .with_size([800.0, 600.0])
                .with_pixels_per_point(ppp)
                .with_accessibility_check(false)
                .with_max_steps(48)
                .with_context_setup(install_fonts)
                .build_ui_state(
                    |ui, state: &mut UiState| {
                        let mut layout = LayoutRects {
                            inspector: egui::Rect::NOTHING,
                            clip: egui::Rect::NOTHING,
                            following: egui::Rect::NOTHING,
                            canvas: egui::Rect::NOTHING,
                        };
                        egui::Panel::right("timeline-test-settings")
                            .exact_size(240.0)
                            .resizable(false)
                            .frame(egui::Frame::new().inner_margin(8.0))
                            .show(ui, |ui| {
                                layout.inspector = ui.max_rect();
                                egui::ScrollArea::vertical().show(ui, |ui| {
                                    layout.clip = ui.clip_rect();
                                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                                    ui.indent("timeline-test-collapse-indent", |ui| {
                                        if state.timeline.controls(ui, true) {
                                            state.requests += 1;
                                        }
                                    });
                                    layout.following = ui.label("following controls").rect;
                                });
                            });
                        egui::CentralPanel::default().show(ui, |ui| {
                            layout.canvas = ui.max_rect();
                        });
                        state.layout = Some(layout);
                    },
                    UiState {
                        timeline: Timeline {
                            enabled,
                            ..Default::default()
                        },
                        ..Default::default()
                    },
                );
            harness.run();
            assert!((harness.ctx.pixels_per_point() - ppp).abs() < 0.001);
            harness
        }

        fn text_rows(shape: &egui::Shape, label: &str, rows: &mut Vec<usize>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == label => {
                    rows.push(text.galley.rows.len())
                }
                egui::Shape::Vec(shapes) => {
                    for shape in shapes {
                        text_rows(shape, label, rows);
                    }
                }
                _ => {}
            }
        }

        #[test]
        fn transport_labels_do_not_wrap_in_the_real_wrapping_and_indented_inspector() {
            for language in [
                crate::i18n::Language::Chinese,
                crate::i18n::Language::English,
            ] {
                let _language = crate::i18n::enter(language);
                for ppp in [1.0, 1.75, 2.0] {
                    let mut h = narrow_harness(true, ppp);
                    for playing in [false, true] {
                        if playing {
                            click(&mut h, tr!(common.play));
                        }
                        control_rects(&h);
                        for label in [
                            "0",
                            "-1",
                            "+1",
                            if playing {
                                tr!(common.pause)
                            } else {
                                tr!(common.play)
                            },
                        ] {
                            let mut rows = Vec::new();
                            for clipped in &h.output().shapes {
                                text_rows(&clipped.shape, label, &mut rows);
                            }
                            assert!(!rows.is_empty(), "missing drawn label {label}");
                            assert!(
                                rows.iter().all(|rows| *rows == 1),
                                "wrapped transport {label} at {ppp}x: {rows:?}"
                            );
                        }
                    }
                }
            }
        }

        fn control_rects(harness: &Harness<'_, UiState>) -> Vec<egui::Rect> {
            use egui::accesskit::Role;
            use egui_kittest::kittest::By;

            let layout = harness.state().layout.expect("inspector was rendered");
            let playback = if harness.state().timeline.playing() {
                tr!(common.pause)
            } else {
                tr!(common.play)
            };
            let mut rects = vec![
                harness
                    .get_by_label(tr!(object_preview.enable_building_animation))
                    .rect(),
            ];
            for label in [
                tr!(object_preview.go_frame_0),
                tr!(object_preview.previous_frame),
                tr!(object_preview.next_frame),
                playback,
            ] {
                let node = harness.get_by_role_and_label(Role::Button, label);
                assert_eq!(
                    node.accesskit_node().is_disabled(),
                    !harness.state().timeline.enabled
                        || (label == tr!(object_preview.previous_frame)
                            && harness.state().timeline.tick == 0)
                        || ((label == tr!(object_preview.next_frame) || label == playback)
                            && harness.state().timeline.tick == MAX_BUILDING_ANIMATION_TICKS)
                );
                rects.push(node.rect());
            }
            // Both complete translated transport labels must fit the same
            // button. This does not accept ellipsis as a layout fix.
            let style = harness.ctx.global_style();
            for label in [tr!(common.play), tr!(common.pause)] {
                let width = harness.ctx.fonts_mut(|fonts| {
                    fonts
                        .layout_no_wrap(
                            label.to_owned(),
                            style.text_styles[&egui::TextStyle::Button].clone(),
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x
                });
                assert!(rects[4].width() + 0.5 >= width + 2.0 * style.spacing.button_padding.x);
            }
            assert!((rects[4].width() - 64.0).abs() <= 0.5);
            for (label, width) in [
                (tr!(object_preview.logic_frames), 82.0),
                (tr!(object_preview.preview_rate), 72.0),
            ] {
                let label_rect = harness.get(By::new().role(Role::Label).value(label)).rect();
                assert!(
                    label_rect.height() <= style.text_styles[&egui::TextStyle::Body].size * 1.8,
                    "translated label wrapped: {label}"
                );
                rects.push(label_rect);
                let input = harness.get_by_role_and_label(Role::SpinButton, label);
                assert_eq!(
                    input.accesskit_node().is_disabled(),
                    !harness.state().timeline.enabled
                );
                assert!(
                    (input.rect().width() - width).abs() <= 0.5,
                    "numeric input changed width: {label}: {:?}",
                    input.rect()
                );
                rects.push(input.rect());
            }
            let tolerance = 0.5 / harness.ctx.pixels_per_point();
            for rect in &rects {
                assert!(
                    layout.clip.expand(tolerance).contains_rect(*rect),
                    "control escaped scroll clip: {rect:?}, clip {:?}",
                    layout.clip
                );
                assert!(
                    layout.inspector.expand(tolerance).contains_rect(*rect),
                    "control escaped 240-point settings: {rect:?}"
                );
                assert!(
                    harness
                        .ctx
                        .content_rect()
                        .expand(tolerance)
                        .contains_rect(*rect)
                );
                assert!(
                    rect.left() >= layout.canvas.right(),
                    "control overlaps canvas"
                );
                assert!(
                    rect.bottom() < layout.following.top(),
                    "control overlaps following row"
                );
            }
            for (index, rect) in rects.iter().enumerate() {
                for other in &rects[index + 1..] {
                    assert!(
                        !rect.intersects(*other),
                        "controls overlap: {rect:?}, {other:?}"
                    );
                }
            }
            assert!(
                layout
                    .clip
                    .expand(tolerance)
                    .contains_rect(layout.following)
            );
            rects.extend([layout.following, layout.canvas]);
            rects
        }

        fn assert_stable_layout(harness: &Harness<'_, UiState>, baseline: &[egui::Rect]) {
            let actual = control_rects(harness);
            assert_eq!(actual.len(), baseline.len());
            let tolerance = 0.5 / harness.ctx.pixels_per_point();
            for (actual, expected) in actual.iter().zip(baseline) {
                for (a, b) in [
                    (actual.left(), expected.left()),
                    (actual.right(), expected.right()),
                    (actual.top(), expected.top()),
                    (actual.bottom(), expected.bottom()),
                ] {
                    assert!(
                        (a - b).abs() <= tolerance,
                        "timeline edit moved layout: {actual:?} != {expected:?}"
                    );
                }
            }
        }

        fn focus_number(harness: &mut Harness<'_, UiState>, label: &str) {
            harness
                .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                .focus();
            harness.run();
            assert!(
                harness
                    .get_by_role_and_label(egui::accesskit::Role::SpinButton, label)
                    .is_focused()
            );
        }

        #[test]
        fn bilingual_240_point_settings_keep_full_controls_at_800_by_600_and_2x() {
            for language in [
                crate::i18n::Language::Chinese,
                crate::i18n::Language::English,
            ] {
                let _language = crate::i18n::enter(language);
                for ppp in [1.0, 2.0] {
                    let mut harness = narrow_harness(false, ppp);
                    let baseline = control_rects(&harness);
                    click(&mut harness, tr!(object_preview.enable_building_animation));
                    assert_stable_layout(&harness, &baseline);
                    click(&mut harness, tr!(common.play));
                    assert!(harness.state().timeline.playing());
                    assert_stable_layout(&harness, &baseline);
                    click(&mut harness, tr!(common.pause));
                    assert_stable_layout(&harness, &baseline);
                    assert_eq!(harness.state().requests, 1);
                    click(&mut harness, tr!(object_preview.enable_building_animation));
                    assert_stable_layout(&harness, &baseline);
                    assert_eq!(harness.state().requests, 2);
                }
            }
        }

        #[test]
        fn continuous_numeric_edits_keep_layout_and_do_not_duplicate_requests() {
            for language in [
                crate::i18n::Language::Chinese,
                crate::i18n::Language::English,
            ] {
                let _language = crate::i18n::enter(language);
                for ppp in [1.0, 2.0] {
                    let mut harness = narrow_harness(true, ppp);
                    let baseline = control_rects(&harness);
                    for value in [1, 9, 10, 99, 100, 999, 1000, 4096, 4095, 0, 0] {
                        let old = harness.state().timeline.tick;
                        let requests = harness.state().requests;
                        focus_number(&mut harness, tr!(object_preview.logic_frames));
                        assert_stable_layout(&harness, &baseline);
                        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                        harness.event(egui::Event::Text(value.to_string()));
                        harness.run();
                        assert_eq!(harness.state().timeline.tick, value);
                        assert_stable_layout(&harness, &baseline);
                        harness.key_press(egui::Key::Enter);
                        harness.run();
                        assert_eq!(
                            harness.state().requests,
                            requests + usize::from(old != value)
                        );
                        assert_stable_layout(&harness, &baseline);
                    }
                    let requests = harness.state().requests;
                    for value in [1, 9, 10, 59, 60, 15] {
                        focus_number(&mut harness, tr!(object_preview.preview_rate));
                        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                        harness.event(egui::Event::Text(value.to_string()));
                        harness.run();
                        assert_eq!(harness.state().timeline.fps, value);
                        assert_stable_layout(&harness, &baseline);
                        harness.key_press(egui::Key::Enter);
                        harness.run();
                        assert_stable_layout(&harness, &baseline);
                        assert_eq!(harness.state().requests, requests);
                    }
                }
            }
        }

        #[test]
        fn long_temporary_text_scrolls_without_hiding_or_disabling_controls() {
            for language in [
                crate::i18n::Language::Chinese,
                crate::i18n::Language::English,
            ] {
                let _language = crate::i18n::enter(language);
                for ppp in [1.0, 2.0] {
                    let mut harness = narrow_harness(true, ppp);
                    let baseline = control_rects(&harness);
                    for (label, long_text, replacement) in [
                        (
                            tr!(object_preview.logic_frames),
                            "00000000000000000000000000000017",
                            "4095",
                        ),
                        (
                            tr!(object_preview.preview_rate),
                            "00000000000000000000000000000060",
                            "15",
                        ),
                    ] {
                        focus_number(&mut harness, label);
                        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                        harness.event(egui::Event::Text(long_text.into()));
                        harness.run();
                        assert_stable_layout(&harness, &baseline);
                        // A clipped edit remains fully editable by selection;
                        // it is not a truncated or disabled replacement label.
                        harness.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
                        harness.event(egui::Event::Text(replacement.into()));
                        harness.key_press(egui::Key::Enter);
                        harness.run();
                        assert_stable_layout(&harness, &baseline);
                    }
                    assert_eq!(harness.state().timeline.tick, 4095);
                    assert_eq!(harness.state().timeline.fps, 15);
                    click(&mut harness, tr!(common.play));
                    assert!(harness.state().timeline.playing());
                    assert_stable_layout(&harness, &baseline);
                }
            }
        }
    }
}
