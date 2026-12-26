//! Audio metadata, indexed sound banks and callback-owned transport.
use super::media_controls::{AudioOp, BagLayout as AssetBagLayout};
use super::*;
use std::num::NonZero;

#[path = "smoke_support/smoke_audio.rs"]
#[cfg(feature = "smoke-test")]
mod smoke_audio;

pub(super) struct AudioView {
    resource: preview::AudioResource,
    query: String,
    filtered: Vec<usize>,
    volume: f32,
}

impl Browser {
    pub(super) fn pause_audio(&mut self) {
        if let Some(playback) = &self.audio_playback {
            playback.play(false);
        }
    }
    fn audio_command(&mut self, operation: &AudioOp, ctx: &egui::Context) -> Result<()> {
        ensure!(
            self.selection
                .as_ref()
                .is_some_and(|s| matches!(s.kind, AssetKind::Audio | AssetKind::SoundBag)),
            tr!(media.audio_command_requires_audio_bag_file)
        );
        if let AudioOp::Retry = operation {
            ensure!(
                self.request_id.is_none(),
                tr!(media.audio_request_still_pending)
            );
            if self
                .audio_view
                .as_ref()
                .is_some_and(|v| v.resource.clip.is_some())
            {
                self.load_audio_output(ctx)?;
            } else if let Some(entry) = self.audio_view.as_ref().and_then(|v| v.resource.entry) {
                self.request_audio_entry(Some(entry));
            } else {
                let selection = self
                    .selection
                    .clone()
                    .context(tr!(media.no_audio_selection))?;
                self.submit_selection(selection, false);
            }
            return Ok(());
        }
        if let AudioOp::Layout { layout } = operation {
            ensure!(
                self.selection
                    .as_ref()
                    .is_some_and(|s| s.kind == AssetKind::SoundBag),
                tr!(media.idx_layout_requires_bag)
            );
            let layout = match layout {
                AssetBagLayout::Auto => None,
                AssetBagLayout::Stock => Some(preview::audio::BagLayout::Stock),
                AssetBagLayout::Ares => Some(preview::audio::BagLayout::Ares),
            };
            if self.audio_layout != layout {
                self.audio_layout = layout;
                let selection = self.selection.clone().unwrap();
                self.submit_selection(selection, false);
            }
            return Ok(());
        }
        let view = self
            .audio_view
            .as_ref()
            .context(tr!(media.audio_not_decoded))?;
        match operation {
            AudioOp::Filter { query } => {
                ensure!(
                    query.len() <= 1024,
                    tr!(media.audio_filter_exceeds_utf8_budget)
                );
                ensure!(
                    view.resource.directory.is_some(),
                    tr!(media.current_audio_no_bag_directory)
                );
                if view.query != *query {
                    let view = self.audio_view.as_mut().unwrap();
                    view.query = query.clone();
                    view.filtered = filter_entries(&view.resource, query);
                }
            }
            AudioOp::Entry { index } => {
                ensure!(
                    self.request_id.is_none(),
                    tr!(media.audio_request_still_pending)
                );
                let directory = view
                    .resource
                    .directory
                    .as_ref()
                    .context(tr!(media.current_audio_no_bag_directory))?;
                ensure!(
                    (*index as usize) < directory.entries().len(),
                    tr!(media.audio_entry_index_exceeds_directory)
                );
                self.request_audio_entry(Some(*index as usize));
            }
            AudioOp::Volume { volume } => {
                ensure!(
                    volume.is_finite() && (0. ..=1.).contains(volume),
                    tr!(media.audio_volume_finite_0_1)
                );
                if view.volume != *volume {
                    self.audio_view.as_mut().unwrap().volume = *volume;
                    if let Some(playback) = &self.audio_playback {
                        playback.volume(*volume);
                    }
                }
            }
            AudioOp::Play | AudioOp::Pause | AudioOp::Stop | AudioOp::Seek { .. } => {
                ensure!(
                    self.request_id.is_none() && view.resource.clip.is_some(),
                    tr!(media.audio_clip_not_ready)
                );
                let duration = view
                    .resource
                    .clip
                    .as_ref()
                    .unwrap()
                    .metadata
                    .duration_seconds;
                if let AudioOp::Seek { seconds } = operation {
                    ensure!(
                        seconds.is_finite() && (0. ..=duration).contains(seconds),
                        tr!(media.audio_seek_finite_within_actual_clip)
                    );
                }
                if matches!(operation, AudioOp::Play) {
                    ensure!(
                        self.preview_visible,
                        tr!(media.audio_preview_hidden_explicitly_switch)
                    );
                    if self.audio_playback.is_none() {
                        self.load_audio_output(ctx)?;
                    }
                }
                let playback = self
                    .audio_playback
                    .as_ref()
                    .context(tr!(media.audio_output_unavailable_retry))?;
                match operation {
                    AudioOp::Play => playback.play(true),
                    AudioOp::Pause => playback.play(false),
                    AudioOp::Stop => {
                        playback.play(false);
                        playback.seek(0.);
                    }
                    AudioOp::Seek { seconds } => playback.seek(*seconds),
                    _ => unreachable!(),
                }
            }
            AudioOp::Layout { .. } | AudioOp::Retry => unreachable!(),
        }
        Ok(())
    }
    pub(super) fn clear_audio(&mut self) {
        self.audio_view = None;
        if let Some(playback) = &self.audio_playback {
            playback.clear();
        }
    }

    pub(super) fn accept_audio(&mut self, resource: preview::AudioResource, ctx: &egui::Context) {
        let old = self.audio_view.take();
        let query = old
            .as_ref()
            .map_or_else(String::new, |view| view.query.clone());
        let volume = old.as_ref().map_or(0.8, |view| view.volume);
        let filtered = filter_entries(&resource, &query);
        self.audio_view = Some(AudioView {
            resource,
            query,
            filtered,
            volume,
        });
        if self
            .audio_view
            .as_ref()
            .is_some_and(|view| view.resource.clip.is_some())
            && let Err(error) = self.load_audio_output(ctx)
        {
            self.error = Some(format!("{error:#}"));
        }
    }

    fn load_audio_output(&mut self, ctx: &egui::Context) -> Result<()> {
        let view = self
            .audio_view
            .as_ref()
            .context(tr!(media.no_decoded_audio))?;
        let clip = view
            .resource
            .clip
            .as_ref()
            .context(tr!(media.select_sound_entry))?;
        let pcm = Arc::new(audio_output::Pcm {
            samples: clip.samples.clone(),
            rate: NonZero::new(clip.sample_rate).context(tr!(media.invalid_sample_rate))?,
            channels: NonZero::new(clip.channels).context(tr!(media.invalid_channel_count))?,
        });
        if self.audio_playback.is_none() {
            self.audio_playback = Some(audio_output::Playback::new(ctx.clone())?);
        }
        let playback = self
            .audio_playback
            .as_ref()
            .context(tr!(media.audio_output_unavailable))?;
        playback.load(pcm)?;
        playback.volume(view.volume);
        Ok(())
    }

    fn request_audio_entry(&mut self, entry: Option<usize>) {
        let Some(view) = &mut self.audio_view else {
            return;
        };
        let request = preview::AudioRequest {
            name: view.resource.name.clone(),
            entry,
            bag_layout: self.audio_layout,
        };
        view.resource.entry = entry;
        view.resource.clip = None;
        view.resource.waveform.clear();
        if let Some(playback) = &self.audio_playback {
            playback.clear();
        }
        self.submit(PreviewAction::Audio(request), false, true);
    }

    pub(super) fn preview_audio(&mut self, ui: &mut egui::Ui) {
        self.canvas_rect = None;
        let mut panes = layout::preview_panes(ui, "audio", self.selection.as_ref());
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("audio-format-settings")
                .max_height(100.)
                .show(settings, |ui| {
                    if self
                        .selection
                        .as_ref()
                        .is_some_and(|s| s.kind == AssetKind::SoundBag)
                    {
                        let old = self.audio_layout;
                        let mut layout = old;
                        ui.horizontal_wrapped(|ui| {
                            ui.label(tr!(media.idx_layout));
                            ui.selectable_value(&mut layout, None, tr!(common.auto));
                            ui.selectable_value(
                                &mut layout,
                                Some(preview::audio::BagLayout::Stock),
                                "Stock",
                            );
                            ui.selectable_value(
                                &mut layout,
                                Some(preview::audio::BagLayout::Ares),
                                "Ares",
                            );
                        });
                        if old != layout {
                            let layout = match layout {
                                None => AssetBagLayout::Auto,
                                Some(preview::audio::BagLayout::Stock) => AssetBagLayout::Stock,
                                Some(preview::audio::BagLayout::Ares) => AssetBagLayout::Ares,
                            };
                            if let Err(error) =
                                self.audio_command(&AudioOp::Layout { layout }, ui.ctx())
                            {
                                self.error = Some(format!("{error:#}"));
                            }
                        }
                    }
                    if let Some(error) = &self.error {
                        egui::ScrollArea::vertical()
                            .id_salt("preview-transport-error")
                            .max_height((ui.available_height() * 0.2).clamp(24., 80.))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(error).color(egui::Color32::LIGHT_RED),
                                    )
                                    .wrap(),
                                );
                            });
                    }
                });
        }
        let pending = self.request_id.is_some();
        let Some(view) = &mut self.audio_view else {
            let ui = &mut panes.canvas;
            ui.label(if pending {
                tr!(common.reading_assets)
            } else {
                tr!(media.audio_not_loaded)
            });
            if !pending
                && ui.button(tr!(common.retry)).clicked()
                && let Err(error) = self.audio_command(&AudioOp::Retry, ui.ctx())
            {
                self.error = Some(format!("{error:#}"));
            }
            return;
        };
        let status = self
            .audio_playback
            .as_ref()
            .map(|playback| playback.status());
        let duration = view
            .resource
            .clip
            .as_ref()
            .map_or(0., |clip| clip.metadata.duration_seconds);
        let mut seconds = status
            .as_ref()
            .map_or(0., |status| status.seconds)
            .clamp(0., duration);
        let playing = status.as_ref().is_some_and(|status| status.playing);
        let mut toggle = false;
        let mut stop = false;
        let mut seek = None;
        let mut entry = None;
        let mut query = view.query.clone();
        let mut volume = view.volume;
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("audio-settings")
                .auto_shrink([false, false])
                .show(settings, |ui| {
                    if self
                        .selection
                        .as_ref()
                        .is_none_or(|s| s.name != view.resource.name)
                    {
                        ui.strong(&view.resource.name);
                    }
                    ui.label(tr!(common.source, source = &view.resource.source));
                    if let Some(source) = &view.resource.index_source {
                        ui.label(tr!(media.index_source_source, source = source));
                    }
                    if let Some(clip) = &view.resource.clip {
                        ui.label(tr!(
                            media.rate_hz_channels_channels_codec,
                            rate = clip.sample_rate,
                            channels = clip.channels,
                            codec = format!("{:?}", clip.metadata.codec)
                        ));
                    }
                    if let Some(error) = status.as_ref().and_then(|status| status.error.as_ref()) {
                        ui.colored_label(egui::Color32::LIGHT_RED, error);
                    }

                    if let Some(directory) = &view.resource.directory {
                        ui.horizontal_wrapped(|ui| {
                            let label = ui.label(tr!(media.search_sound_entries));
                            ui.add(
                                egui::TextEdit::singleline(&mut query)
                                    .desired_width(ui.available_width().max(60.))
                                    .hint_text(tr!(media.search_sound_entries)),
                            )
                            .labelled_by(label.id);
                        });
                        let rows_height = (ui.available_height() * 0.38).clamp(32., 220.);
                        let row_height = ui.text_style_height(&egui::TextStyle::Body).max(22.);
                        egui::ScrollArea::vertical()
                            .id_salt("audio-bank-entries")
                            .max_height(rows_height)
                            .show_rows(ui, row_height, view.filtered.len(), |ui, range| {
                                for row in range {
                                    let index = view.filtered[row];
                                    let sound = &directory.entries()[index];
                                    if ui
                                        .add_enabled(
                                            !pending,
                                            egui::Button::new(&sound.name)
                                                .selected(view.resource.entry == Some(index)),
                                        )
                                        .clicked()
                                    {
                                        entry = Some(index);
                                    }
                                }
                            });
                    }
                    ui.add_enabled_ui(!pending && view.resource.clip.is_some(), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            toggle = ui
                                .button(if playing {
                                    tr!(common.pause)
                                } else {
                                    tr!(common.play)
                                })
                                .clicked();
                            stop = ui.button(tr!(media.stop)).clicked();
                            ui.label(format!("{} / {}", time_text(seconds), time_text(duration)));
                            if playing && status.as_ref().is_some_and(|status| !status.ready) {
                                ui.spinner();
                            }
                            ui.add(
                                egui::Slider::new(&mut volume, 0.0..=1.0).text(tr!(media.volume)),
                            );
                        });
                        if ui
                            .add(
                                egui::Slider::new(&mut seconds, 0.0..=duration.max(0.001))
                                    .text(tr!(media.playback_position))
                                    .show_value(false),
                            )
                            .changed()
                        {
                            seek = Some(seconds);
                        }
                    });
                });
        }
        let ui = &mut panes.canvas;
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(ui.available_width().max(1.), ui.available_height().max(1.)),
            egui::Sense::click(),
        );
        self.canvas_rect = Some(rect);
        ui.painter()
            .rect_filled(rect, 3., egui::Color32::from_rgb(11, 15, 20));
        let mid = rect.center().y;
        ui.painter().hline(
            rect.x_range(),
            mid,
            egui::Stroke::new(1., egui::Color32::DARK_GRAY),
        );
        let bins = &view.resource.waveform;
        for (index, range) in bins.iter().enumerate() {
            let x = rect.left() + (index as f32 + 0.5) / bins.len().max(1) as f32 * rect.width();
            ui.painter().line_segment(
                [
                    egui::pos2(x, mid - range[1] * rect.height() * 0.45),
                    egui::pos2(x, mid - range[0] * rect.height() * 0.45),
                ],
                egui::Stroke::new(1., egui::Color32::from_rgb(95, 187, 206)),
            );
        }
        if duration > 0. {
            let x = rect.left() + (seconds / duration) as f32 * rect.width();
            ui.painter().vline(
                x,
                rect.y_range(),
                egui::Stroke::new(1.5, egui::Color32::WHITE),
            );
            if response.clicked()
                && !pending
                && let Some(pos) = response.interact_pointer_pos()
            {
                seek = Some(
                    f64::from(((pos.x - rect.left()) / rect.width()).clamp(0., 1.)) * duration,
                );
            }
        }
        if pending || playing {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
        let query_changed = query != view.query;
        let volume_changed = volume != view.volume;
        if query_changed {
            let _ = self.audio_command(&AudioOp::Filter { query }, ui.ctx());
        }
        if volume_changed {
            let _ = self.audio_command(&AudioOp::Volume { volume }, ui.ctx());
        }
        if let Some(index) = entry {
            if let Err(error) = self.audio_command(
                &AudioOp::Entry {
                    index: index as u32,
                },
                ui.ctx(),
            ) {
                self.error = Some(format!("{error:#}"));
            }
        } else {
            let transport_allowed = {
                #[cfg(feature = "smoke-test")]
                {
                    Self::smoke_audio_transport_allowed(ui.ctx(), playing)
                }
                #[cfg(not(feature = "smoke-test"))]
                {
                    true
                }
            };
            if toggle && transport_allowed {
                let operation = if playing {
                    AudioOp::Pause
                } else {
                    AudioOp::Play
                };
                if let Err(error) = self.audio_command(&operation, ui.ctx()) {
                    self.error = Some(format!("{error:#}"));
                }
            }
            if stop && let Err(error) = self.audio_command(&AudioOp::Stop, ui.ctx()) {
                self.error = Some(format!("{error:#}"));
            }
            if let Some(seconds) = seek
                && let Err(error) = self.audio_command(&AudioOp::Seek { seconds }, ui.ctx())
            {
                self.error = Some(format!("{error:#}"));
            }
        }
    }
}

fn filter_entries(resource: &preview::AudioResource, query: &str) -> Vec<usize> {
    let query = query.trim().to_ascii_uppercase();
    resource
        .directory
        .as_ref()
        .map_or_else(Vec::new, |directory| {
            directory
                .entries()
                .iter()
                .enumerate()
                .filter_map(|(index, entry)| entry.name.contains(&query).then_some(index))
                .collect()
        })
}

fn time_text(seconds: f64) -> String {
    let seconds = seconds.max(0.) as u64;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable as _};

    fn resource() -> preview::AudioResource {
        preview::AudioResource {
            bag_layout: None,
            name: "tone.wav".into(),
            source: "test.mix".into(),
            index_name: None,
            index_source: None,
            directory: None,
            entry: None,
            clip: Some(preview::audio::AudioClip {
                samples: Arc::from(vec![0.25; 1000]),
                sample_rate: 1000,
                channels: 1,
                metadata: preview::audio::AudioMetadata {
                    codec: preview::audio::AudioCodec::Pcm16,
                    input_bytes: 2000,
                    decoded_frames: 1000,
                    duration_seconds: 1.,
                },
            }),
            waveform: vec![[0., 0.25]; 64],
        }
    }

    #[test]
    fn audio_transport_and_waveform_fit_compact_hidpi_in_both_languages() {
        for language in [
            crate::i18n::Language::Chinese,
            crate::i18n::Language::English,
        ] {
            let _language = crate::i18n::enter(language);
            let mut harness = Harness::builder()
                .with_size([640., 480.])
                .with_pixels_per_point(2.)
                .with_accessibility_check(false)
                .with_context_setup(|ctx| {
                    theme::install(ctx);
                    ctx.add_font_provider(Arc::new(
                        egui_system_font_provider::SystemFontProvider::new(),
                    ));
                })
                .build_ui_state(
                    |ui, browser| browser.preview_audio(ui),
                    Browser::new(egui::Context::default(), None, &AssetSelection::default())
                        .unwrap(),
                );
            let ctx = harness.ctx.clone();
            harness.state_mut().accept_audio(resource(), &ctx);
            harness.run();
            let canvas = harness.state().canvas_rect.unwrap();
            assert!(
                canvas.width() >= 300. && canvas.height() >= 350.,
                "{canvas:?}"
            );
            let bounds = harness.ctx.content_rect();
            assert!(bounds.contains_rect(canvas));
            for label in [tr!(common.play), tr!(media.stop)] {
                assert!(bounds.contains_rect(harness.get_by_label(label).rect()));
            }
            let playback = harness.state().audio_playback.as_ref().unwrap();
            playback.seek(0.5);
            assert_eq!(playback.status().seconds, 0.5);
            harness.state_mut().pause();
            assert!(
                !harness
                    .state()
                    .audio_playback
                    .as_ref()
                    .unwrap()
                    .status()
                    .playing
            );
        }
    }

    #[test]
    fn switching_to_an_unsupported_resource_revokes_decoded_pcm() {
        let ctx = egui::Context::default();
        let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
        let resource = resource();
        let weak = Arc::downgrade(&resource.clip.as_ref().unwrap().samples);
        browser.accept_audio(resource, &ctx);
        browser.open_name("unavailable.xyz".into(), 0);
        assert!(browser.audio_view.is_none());
        assert!(!browser.audio_playback.as_ref().unwrap().status().playing);
        let deadline = Instant::now() + Duration::from_secs(3);
        while weak.upgrade().is_some() {
            assert!(Instant::now() < deadline, "Revoked audio PCM retained");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
