//! Opt-in native audio probes. Child of audio so production view fields stay private.
use super::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Weak};

#[derive(Clone, Default)]
struct Targets(BTreeMap<String, egui::Pos2>);

#[derive(Clone)]
struct Click {
    point: egui::Pos2,
    step: u8,
    expected_playing: Option<bool>,
}

fn targets_id() -> egui::Id {
    egui::Id::unique("p6-native-audio-targets")
}
fn click_id() -> egui::Id {
    egui::Id::unique("p6-native-audio-click")
}

fn painted_text(shape: &egui::epaint::Shape, clip: egui::Rect, targets: &mut Targets) {
    match shape {
        egui::epaint::Shape::Text(text) => {
            let point = text.pos + text.galley.rect.center().to_vec2();
            if clip.contains(point) {
                targets.0.insert(text.galley.text().to_owned(), point);
            }
        }
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                painted_text(shape, clip, targets);
            }
        }
        _ => {}
    }
}

fn audio_input(ctx: &egui::Context, input: &mut egui::RawInput, playing: bool) {
    let Some(mut click) = ctx.data(|data| data.get_temp::<Click>(click_id())) else {
        return;
    };
    if click.step == 3 {
        ctx.data_mut(|data| {
            data.remove::<Click>(click_id());
        });
        return;
    }
    if click
        .expected_playing
        .is_some_and(|expected| expected != playing)
    {
        // EOF may turn Pause into Play during a stalled window. Release outside
        // every widget so a stale pending click cannot restart the bounded clip.
        let outside = egui::pos2(-1000., -1000.);
        input.events.push(egui::Event::PointerMoved(outside));
        input.events.push(egui::Event::PointerButton {
            pos: outside,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.data_mut(|data| {
            data.remove::<Click>(click_id());
        });
        ctx.request_repaint();
        return;
    }
    input.events.push(match click.step {
        0 => egui::Event::PointerMoved(click.point),
        step => egui::Event::PointerButton {
            pos: click.point,
            button: egui::PointerButton::Primary,
            pressed: step == 1,
            modifiers: egui::Modifiers::NONE,
        },
    });
    click.step += 1;
    ctx.data_mut(|data| data.insert_temp(click_id(), click));
    ctx.request_repaint();
}

fn bounded_samples(samples: &[f32], rate: u32, channels: u16) -> Result<Arc<[f32]>> {
    ensure!(
        rate > 0 && matches!(channels, 1 | 2),
        "Invalid smoke PCM layout"
    );
    let channels = usize::from(channels);
    ensure!(
        !samples.is_empty() && samples.len().is_multiple_of(channels),
        "Incomplete smoke PCM frame"
    );
    let frames = (u64::from(rate) * 4 / 5).min((samples.len() / channels) as u64);
    let count = usize::try_from(frames)?
        .checked_mul(channels)
        .context("Smoke PCM length overflow")?;
    ensure!(
        count > 0,
        "Sample rate cannot represent a bounded smoke frame"
    );
    Ok(Arc::from(&samples[..count]))
}

impl Browser {
    /// Observe painted production controls after Browser::show, before shapes drain.
    pub(crate) fn smoke_audio_ui(&mut self, ctx: &egui::Context, layer: egui::LayerId) {
        let mut targets = Targets::default();
        ctx.graphics(|graphics| {
            if let Some(list) = graphics.get(layer) {
                for entry in list.all_entries() {
                    painted_text(&entry.shape, entry.clip_rect, &mut targets);
                }
            }
        });
        ctx.data_mut(|data| data.insert_temp(targets_id(), targets));
        // No playback action here. Volume is restricted before any scripted Play.
    }

    pub(crate) fn smoke_audio_input(&self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let playing = self
            .audio_playback
            .as_ref()
            .is_some_and(|output| output.status().playing);
        audio_input(ctx, input, playing);
    }

    pub(crate) fn smoke_audio_click(&self, ctx: &egui::Context, label: &str) -> bool {
        if Self::smoke_audio_input_pending(ctx) {
            return false;
        }
        let point = ctx
            .data(|data| data.get_temp::<Targets>(targets_id()))
            .and_then(|targets| targets.0.get(label).copied());
        let Some(point) = point else { return false };
        ctx.data_mut(|data| {
            data.insert_temp(
                click_id(),
                Click {
                    point,
                    step: 0,
                    expected_playing: if label == tr!(common.pause) {
                        Some(true)
                    } else if label == tr!(common.play) {
                        Some(false)
                    } else {
                        None
                    },
                },
            )
        });
        ctx.request_repaint();
        true
    }

    /// Use the same playing snapshot as preview_audio's toggle dispatch. This
    /// closes the EOF race between raw-input delivery and production UI handling.
    pub(super) fn smoke_audio_transport_allowed(ctx: &egui::Context, playing: bool) -> bool {
        ctx.data(|data| data.get_temp::<Click>(click_id()))
            .and_then(|click| click.expected_playing)
            .is_none_or(|expected| expected == playing)
    }

    pub(crate) fn smoke_audio_input_pending(ctx: &egui::Context) -> bool {
        ctx.data(|data| data.get_temp::<Click>(click_id()).is_some())
    }

    pub(crate) fn smoke_audio_seek_click(
        &self,
        ctx: &egui::Context,
        fraction: f64,
    ) -> Result<bool> {
        if Self::smoke_audio_input_pending(ctx) {
            return Ok(false);
        }
        let rect = self
            .canvas_rect
            .context("Audio waveform has no production viewport")?;
        ensure!(
            fraction.is_finite() && (0.0..=1.0).contains(&fraction),
            "Invalid smoke seek fraction"
        );
        let point = egui::pos2(
            rect.left() + rect.width() * fraction as f32,
            rect.center().y,
        );
        ctx.data_mut(|data| {
            data.insert_temp(
                click_id(),
                Click {
                    point,
                    step: 0,
                    expected_playing: None,
                },
            )
        });
        ctx.request_repaint();
        Ok(true)
    }

    pub(crate) fn smoke_audio_snapshot(&self) -> Value {
        let status = self
            .audio_playback
            .as_ref()
            .map(|playback| playback.status());
        let view = self.audio_view.as_ref();
        let resource = view.map(|view| &view.resource);
        let clip = resource.and_then(|resource| resource.clip.as_ref());
        let entry = resource
            .and_then(|resource| resource.directory.as_ref()?.entries().get(resource.entry?));
        json!({
            "pending": self.request_id.is_some(), "browser_error": self.error,
            "device": status.map(|status| json!({"ready":status.ready,
                "playing":status.playing,"seconds":status.seconds,"error":status.error})),
            "name": resource.map(|resource| &resource.name),
            "source": resource.map(|resource| &resource.source),
            "index_name": resource.and_then(|resource| resource.index_name.as_ref()),
            "index_source": resource.and_then(|resource| resource.index_source.as_ref()),
            "bag_layout": resource.and_then(|resource| resource.bag_layout).map(|layout|format!("{layout:?}")),
            "directory_entries": resource.and_then(|resource| resource.directory.as_ref()).map(|dir|dir.entries().len()),
            "entry_index": resource.and_then(|resource| resource.entry),
            "entry": entry.map(|entry|json!({"name":entry.name,"offset":entry.offset,
                "size":entry.size,"sample_rate":entry.sample_rate,"flags":entry.flags,
                "chunk_size":entry.chunk_size})),
            "clip": clip.map(|clip|json!({"sample_rate":clip.sample_rate,"channels":clip.channels,
                "samples":clip.samples.len(),"pcm_bytes":std::mem::size_of_val(clip.samples.as_ref()),
                "codec":format!("{:?}",clip.metadata.codec),"input_bytes":clip.metadata.input_bytes,
                "decoded_frames":clip.metadata.decoded_frames,"duration_seconds":clip.metadata.duration_seconds})),
            "waveform_bins":resource.map(|resource|resource.waveform.len()),
            "volume":view.map(|view|view.volume),
            "directory": self.source.as_ref().map(|source|&source.directory),
        })
    }

    pub(crate) fn smoke_audio_pcm(&self) -> Option<Weak<[f32]>> {
        Some(Arc::downgrade(
            &self.audio_view.as_ref()?.resource.clip.as_ref()?.samples,
        ))
    }

    pub(crate) fn smoke_audio_directory(&self) -> Option<Weak<preview::audio::BagDirectory>> {
        Some(Arc::downgrade(
            self.audio_view.as_ref()?.resource.directory.as_ref()?,
        ))
    }

    /// Replace only the output PCM with a complete-frame prefix of at most 0.8s.
    /// Samples::next emits zero after this Arc ends, independently of UI/worker wakes.
    /// Retain the original resource/waveform for provenance and UI seek coverage.
    pub(crate) fn smoke_audio_limit(&mut self) -> Result<Arc<[f32]>> {
        let view = self
            .audio_view
            .as_mut()
            .context("Decoded audio view is absent")?;
        let clip = view
            .resource
            .clip
            .as_ref()
            .context("Decoded WAV is absent")?;
        let samples = bounded_samples(&clip.samples, clip.sample_rate, clip.channels)?;
        view.volume = 0.05;
        let playback = self
            .audio_playback
            .as_ref()
            .context("Audio output worker absent")?;
        // Load while paused, and set gain before a production Play can be clicked.
        playback.load(Arc::new(audio_output::Pcm {
            samples: samples.clone(),
            rate: NonZero::new(clip.sample_rate).context("Invalid sample rate")?,
            channels: NonZero::new(clip.channels).context("Invalid channel count")?,
        }))?;
        playback.volume(0.05);
        Ok(samples)
    }

    pub(crate) fn smoke_audio_entry_filter(&mut self, wanted: Option<&str>) -> Result<String> {
        let view = self
            .audio_view
            .as_mut()
            .context("BAG directory is absent")?;
        let directory = view
            .resource
            .directory
            .as_ref()
            .context("BAG has no IDX directory")?;
        let entry = match wanted {
            Some(wanted) => directory
                .entries()
                .iter()
                .find(|entry| entry.name.eq_ignore_ascii_case(wanted))
                .with_context(|| format!("Missing requested BAG entry {wanted}"))?,
            None => directory
                .entries()
                .iter()
                .find(|entry| entry.size > 0 && entry.sample_rate > 0)
                .context("BAG has no nonempty sound entry")?,
        };
        view.query = entry.name.clone();
        view.filtered = filter_entries(&view.resource, &view.query);
        Ok(entry.name.clone())
    }

    pub(crate) fn smoke_audio_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        path: &Path,
        waveform: bool,
    ) -> Result<Value> {
        let rgba: Vec<_> = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        let [width, height] = image.resolution();
        image::save_buffer(
            path,
            &rgba,
            u32::try_from(width)?,
            u32::try_from(height)?,
            image::ColorType::Rgba8,
        )?;
        let rect = self
            .canvas_rect
            .context("Audio smoke has no visible production canvas")?;
        let viewport = ctx.viewport_rect();
        ensure!(
            viewport.contains_rect(rect) && rect.width() > 20. && rect.height() > 20.,
            "Audio canvas is outside native window"
        );
        let sx = width as f32 / viewport.width();
        let sy = height as f32 / viewport.height();
        let left = ((rect.left() - viewport.left()) * sx).ceil().max(0.) as usize;
        let right = ((rect.right() - viewport.left()) * sx)
            .floor()
            .min(width as f32) as usize;
        let top = ((rect.top() - viewport.top()) * sy).ceil().max(0.) as usize;
        let bottom = ((rect.bottom() - viewport.top()) * sy)
            .floor()
            .min(height as f32) as usize;
        let mut background = 0usize;
        let mut wave = 0usize;
        for y in top..bottom {
            for x in left..right {
                let pixel = image.pixels()[y * width + x].to_array();
                background += usize::from(rgb_near(pixel, [11, 15, 20]));
                wave += usize::from(rgb_near(pixel, [95, 187, 206]));
            }
        }
        ensure!(
            background >= 100,
            "Audio native screenshot has no waveform canvas background"
        );
        ensure!(
            !waveform || wave >= 4,
            "Decoded waveform absent from native screenshot"
        );
        Ok(
            json!({"screenshot":path,"canvas_points":[rect.left(),rect.top(),rect.width(),rect.height()],
            "background_pixels":background,"waveform_pixels":wave,"waveform_required":waveform,
            "production_window_observed":true}),
        )
    }
}

fn rgb_near(pixel: [u8; 4], expected: [u8; 3]) -> bool {
    pixel[..3]
        .iter()
        .zip(expected)
        .all(|(&actual, expected)| actual.abs_diff(expected) <= 5)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_click_is_move_press_release_once() {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| {
            data.insert_temp(
                click_id(),
                Click {
                    point: egui::pos2(10., 20.),
                    step: 0,
                    expected_playing: None,
                },
            )
        });
        let mut input = egui::RawInput::default();
        for _ in 0..4 {
            audio_input(&ctx, &mut input, false);
        }
        assert_eq!(input.events.len(), 3);
        assert!(matches!(input.events[0], egui::Event::PointerMoved(_)));
        assert!(matches!(
            input.events[1],
            egui::Event::PointerButton { pressed: true, .. }
        ));
        assert!(matches!(
            input.events[2],
            egui::Event::PointerButton { pressed: false, .. }
        ));
        assert!(!Browser::smoke_audio_input_pending(&ctx));
    }
    #[test]
    fn stale_pause_release_cannot_restart_after_eof() {
        let ctx = egui::Context::default();
        ctx.data_mut(|data| {
            data.insert_temp(
                click_id(),
                Click {
                    point: egui::pos2(10., 20.),
                    step: 2,
                    expected_playing: Some(true),
                },
            )
        });
        let mut input = egui::RawInput::default();
        audio_input(&ctx, &mut input, false);
        assert!(matches!(input.events[1], egui::Event::PointerButton {
            pos, pressed: false, ..
        } if pos == egui::pos2(-1000., -1000.)));
        assert!(!Browser::smoke_audio_input_pending(&ctx));
    }

    #[test]
    fn production_toggle_rechecks_pause_identity_with_its_own_snapshot() {
        let ctx = egui::Context::default();
        assert!(Browser::smoke_audio_transport_allowed(&ctx, false));
        ctx.data_mut(|data| {
            data.insert_temp(
                click_id(),
                Click {
                    point: egui::pos2(10., 20.),
                    step: 3,
                    expected_playing: Some(true),
                },
            )
        });
        assert!(Browser::smoke_audio_transport_allowed(&ctx, true));
        assert!(!Browser::smoke_audio_transport_allowed(&ctx, false));
    }

    #[test]
    fn output_pcm_is_frame_aligned_and_never_exceeds_point_eight_seconds() {
        for rate in [2, 7, 8000, 22050, 44100, 48000, 192000] {
            for channels in [1, 2] {
                let original = vec![0.25; rate as usize * channels as usize * 2];
                let bounded = bounded_samples(&original, rate, channels).unwrap();
                let frames = bounded.len() / channels as usize;
                assert_eq!(frames, (u64::from(rate) * 4 / 5) as usize);
                assert!((frames as f64 / f64::from(rate)) <= 0.8);
                assert_eq!(&*bounded, &original[..bounded.len()]);
            }
        }
        assert_eq!(
            &*bounded_samples(&[0.25, -0.5], 22050, 2).unwrap(),
            &[0.25, -0.5]
        );
        assert!(bounded_samples(&[0.25], 22050, 2).is_err());
        assert!(bounded_samples(&[], 22050, 1).is_err());
        assert!(bounded_samples(&[0.25], 0, 1).is_err());
    }

    #[test]
    fn screenshot_colors_distinguish_waveform_and_background() {
        assert!(rgb_near([95, 187, 206, 255], [95, 187, 206]));
        assert!(!rgb_near([11, 15, 20, 255], [95, 187, 206]));
        assert!(!rgb_near([95, 187, 212, 255], [95, 187, 206]));
    }
}
