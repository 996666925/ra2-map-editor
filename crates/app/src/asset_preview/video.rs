//! Bounded, sequential movie transport. One decoder step and one future picture.
use super::media_controls::VideoOp;
use super::*;
use preview::video::{VideoAudioMode, VideoFrame, VideoInfo, VideoPcmChunk, VideoStep};
use std::{collections::VecDeque, num::NonZero};

#[path = "video_runtime.rs"]
mod runtime;
pub(super) use runtime::VideoView;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clock {
    Wall,
    Audio,
    Waiting,
}

pub(super) struct VideoState {
    name: String,
    resolved_name: String,
    source: String,
    info: VideoInfo,
    fallback_note: Option<crate::i18n::LocalizedString>,
    worker: video_worker::Service,
    pending: Option<u64>,
    target: usize,
    warmup: Option<usize>,
    next_frame: usize,
    generation: Option<u64>,
    picture: Option<VideoFrame>,
    // While paused, keep the next picture off the presentation path.
    paused_picture: Option<VideoFrame>,
    texture: Option<egui::TextureHandle>,
    // Logic can run without paint. Replace this single pending picture instead
    // of accumulating GPU texture deltas while the native viewport is hidden.
    upload: Option<VideoFrame>,
    transport_ticks: u64,
    texture_uploads: u64,
    uploaded_frame: Option<usize>,
    uploaded_generation: Option<u64>,
    last_tick: Instant,
    frame: usize,
    chunks: VecDeque<VideoPcmChunk>,
    output: Option<video_output::VideoOutput>,
    track: Option<usize>,
    volume: f32,
    playing: bool,
    clock_seconds: f64,
    clock_at: Instant,
    seek_seconds: f64,
    seek_clock_held: bool,
    reached: bool,
    failed: bool,
    clock: Clock,
    audio_error: Option<String>,
    audio_resync: bool,
    // Latch completion before releasing the device owner; reset with transport.
    audio_eof: bool,
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct VideoLayoutSnapshot {
    inspector: egui::Rect,
    scroll_viewport: egui::Rect,
    content_size: egui::Vec2,
}

#[cfg(test)]
#[path = "video_layout_tests.rs"]
mod layout_tests;

impl VideoState {
    fn command(&mut self, operation: &VideoOp, visible: bool) -> Result<()> {
        // Validate before changing PCM, position or preferences. The transport lock
        // serializes this same command with the actor and GUI controls.
        match operation {
            VideoOp::Play => ensure!(
                visible && self.has_picture() && !self.seek_clock_held && !self.failed,
                tr!(media.video_play_requires_ready_picture_visible)
            ),
            VideoOp::Seek { frame } => ensure!(
                (*frame as usize) < self.info.frame_count,
                tr!(media.video_frame_exceeds_actual_frame_count)
            ),
            VideoOp::Volume { volume } => ensure!(
                volume.is_finite() && (0. ..=1.).contains(volume),
                tr!(media.video_volume_finite_0_1)
            ),
            VideoOp::Track { index: Some(index) } => ensure!(
                self.info
                    .audio_tracks
                    .iter()
                    .any(|t| t.track_index == *index as usize),
                tr!(media.unknown_video_audio_track_index)
            ),
            VideoOp::Retry => anyhow::bail!(tr!(media.video_file_retry_requires_browser_context)),
            _ => {}
        }
        match operation {
            VideoOp::Play => {
                if !self.playing {
                    self.toggle_playback()?;
                    true
                } else {
                    false
                }
            }
            VideoOp::Pause => {
                let changed = self.playing;
                self.play(false);
                changed
            }
            VideoOp::Stop => {
                self.play(false);
                self.seek(0)?;
                true
            }
            VideoOp::Previous | VideoOp::Next => {
                let direction = if matches!(operation, VideoOp::Previous) {
                    -1
                } else {
                    1
                };
                self.play(false);
                self.seek(self.frame.saturating_add_signed(direction))?;
                true
            }
            VideoOp::Seek { frame } => {
                self.seek(*frame as usize)?;
                true
            }
            VideoOp::Volume { volume } => {
                let changed = self.volume != *volume;
                self.volume = *volume;
                if let Some(output) = &self.output {
                    output.volume(*volume);
                }
                changed
            }
            VideoOp::Track { index } => {
                let index = index.map(|i| i as usize);
                if self.track != index {
                    self.track = index;
                    self.seek(self.frame)?;
                    true
                } else {
                    false
                }
            }
            VideoOp::RetryAudio => {
                self.seek(self.frame)?;
                true
            }
            VideoOp::Retry => unreachable!(),
        };
        Ok(())
    }
    fn new(resource: preview::VideoResource, ctx: &egui::Context) -> Result<Self> {
        let track = resource
            .info
            .audio_tracks
            .first()
            .map(|track| track.track_index);
        let worker = video_worker::Service::new(resource.session, ctx.clone())?;
        let pending = Some(worker.request(0, VideoAudioMode::Emit, false)?);
        Ok(Self {
            name: resource.name,
            resolved_name: resource.resolved_name,
            source: resource.source,
            info: resource.info,
            fallback_note: resource.fallback_note,
            worker,
            pending,
            target: 0,
            warmup: None,
            next_frame: 0,
            generation: None,
            picture: None,
            paused_picture: None,
            texture: None,
            upload: None,
            transport_ticks: 0,
            texture_uploads: 0,
            uploaded_frame: None,
            uploaded_generation: None,
            last_tick: Instant::now(),
            frame: 0,
            chunks: VecDeque::new(),
            output: None,
            track,
            volume: 0.8,
            playing: false,
            clock_seconds: 0.,
            clock_at: Instant::now(),
            seek_seconds: 0.,
            seek_clock_held: true,
            reached: false,
            failed: false,
            clock: Clock::Wall,
            audio_error: None,
            audio_resync: false,
            audio_eof: false,
        })
    }

    fn frame_seconds(&self, frame: usize) -> f64 {
        frame as f64 * f64::from(self.info.fps_den) / f64::from(self.info.fps_num)
    }

    fn has_picture(&self) -> bool {
        self.texture.is_some() || self.upload.is_some()
    }

    fn upload_picture(&mut self, ctx: &egui::Context) {
        let Some(picture) = self.upload.take() else {
            return;
        };
        let size = [self.info.width as usize, self.info.height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &picture.rgba);
        if let Some(texture) = &mut self.texture {
            texture.set(image, egui::TextureOptions::LINEAR);
        } else {
            self.texture =
                Some(ctx.load_texture("resource-movie", image, egui::TextureOptions::LINEAR));
        }
        self.uploaded_frame = Some(picture.index);
        self.uploaded_generation = self.generation;
        self.texture_uploads = self.texture_uploads.saturating_add(1);
    }

    #[cfg(test)]
    fn tick(&mut self, ctx: &egui::Context) -> Result<()> {
        self.advance(ctx)?;
        self.upload_picture(ctx);
        Ok(())
    }

    fn seconds(&self) -> f64 {
        let status = self.output.as_ref().map(|output| output.status());
        self.seconds_at(status.as_ref(), Instant::now())
    }

    fn seconds_at(&self, status: Option<&video_output::Status>, now: Instant) -> f64 {
        if !self.playing || self.seek_clock_held {
            return self.clock_seconds;
        }
        match self.clock {
            Clock::Wall => self.clock_seconds + now.duration_since(self.clock_at).as_secs_f64(),
            Clock::Audio => status.map_or(self.clock_seconds, |status| {
                status.seconds.max(self.clock_seconds)
            }),
            Clock::Waiting => status
                .filter(|status| status.ready || status.finished || status.error.is_some())
                .map_or(self.clock_seconds, |status| {
                    status.seconds.max(self.clock_seconds)
                }),
        }
    }

    fn update_clock(&mut self) {
        let status = self.output.as_ref().map(|output| output.status());
        self.update_clock_from_status(status.as_ref(), Instant::now());
    }

    fn update_clock_from_status(&mut self, status: Option<&video_output::Status>, now: Instant) {
        // Use one snapshot for both the position and the transition. The device
        // may finish or fail between separate reads of its status.
        self.clock_seconds = self.seconds_at(status, now);
        self.clock_at = now;
        match status {
            Some(status) if status.error.is_some() => {
                self.fail_audio(status.error.as_ref().expect("checked above").clone());
            }
            Some(status) if status.finished => {
                self.audio_eof = true;
                self.output = None;
                self.clock = Clock::Wall;
            }
            Some(status) if status.starved => {
                if self.playing && !self.seek_clock_held {
                    self.clock_seconds = self.clock_seconds.max(status.seconds);
                }
                self.clock = Clock::Wall;
            }
            Some(status) if self.playing && status.ready && status.playing => {
                // The callback clears starved after emitting fresh PCM. Keep
                // the last wall position as the lower bound at the handoff.
                self.clock = Clock::Audio;
            }
            None => self.clock = Clock::Wall,
            _ => {}
        }
    }

    fn fail_audio(&mut self, error: String) {
        self.audio_error = Some(error);
        self.output = None;
        self.chunks.clear();
        self.clock = Clock::Wall;
    }

    fn play(&mut self, play: bool) {
        self.clock_seconds = self.seconds();
        self.clock_at = Instant::now();
        self.playing = play;
        if play {
            if let Some(picture) = self.paused_picture.take() {
                self.picture = Some(picture);
            }
        } else if !self.seek_clock_held
            && self.has_picture()
            && let Some(picture) = self.picture.take()
        {
            self.paused_picture = Some(picture);
        }
        self.clock = if self.output.is_some() {
            Clock::Waiting
        } else {
            Clock::Wall
        };
        if let Some(output) = &self.output {
            output.play(play && !self.seek_clock_held);
        }
    }

    fn toggle_playback(&mut self) -> Result<()> {
        if self.playing {
            self.play(false);
            return Ok(());
        }
        if self.audio_resync {
            // Rebuild discarded PCM from the picture already on screen.
            self.seek_with_picture(self.frame, true)?;
        } else if self.reached
            && self.next_frame >= self.info.frame_count
            && self.clock_seconds >= self.frame_seconds(self.info.frame_count)
            && self
                .output
                .as_ref()
                .is_none_or(|output| output.status().finished)
        {
            self.seek(0)?;
        }
        self.play(true);
        Ok(())
    }

    fn seek(&mut self, frame: usize) -> Result<()> {
        self.seek_with_picture(frame, false)
    }

    fn seek_with_picture(&mut self, frame: usize, retain_picture: bool) -> Result<()> {
        let frame = frame.min(self.info.frame_count.saturating_sub(1));
        self.output = None;
        self.chunks.clear();
        self.picture = None;
        self.paused_picture = None;
        if !retain_picture {
            self.texture = None;
            self.upload = None;
            self.uploaded_frame = None;
            self.uploaded_generation = None;
        }
        self.generation = None;
        self.frame = frame;
        self.clock_seconds = self.frame_seconds(frame);
        self.clock_at = Instant::now();
        self.seek_seconds = self.clock_seconds;
        self.seek_clock_held = true;
        self.reached = false;
        self.failed = false;
        self.clock = Clock::Wall;
        self.audio_resync = false;
        self.audio_error = None;
        self.audio_eof = false;
        // Audio carried by earlier video frames can extend beyond the seek
        // time (Bink deliberately prebuffers it). Decode all warmup PCM and
        // trim by sample time, not by the containing video frame index.
        self.warmup = (frame > 0).then_some(frame);
        self.target = frame.saturating_sub(1);
        self.pending = Some(
            self.worker
                .request(self.target, VideoAudioMode::Emit, true)?,
        );
        Ok(())
    }

    fn request(&mut self, target: usize, mode: VideoAudioMode) -> Result<()> {
        self.target = target;
        self.pending = Some(self.worker.request(target, mode, false)?);
        Ok(())
    }

    fn accept(&mut self, step: VideoStep) -> Result<()> {
        if self
            .generation
            .is_some_and(|generation| generation != step.generation)
        {
            self.output = None;
            self.chunks.clear();
            self.picture = None;
            self.paused_picture = None;
            self.upload = None;
        }
        self.generation = Some(step.generation);
        self.next_frame = step.next_frame;
        self.reached = step.reached_target;
        for mut chunk in step.audio {
            if Some(chunk.track_index) == self.track
                && self.audio_error.is_none()
                && !self.audio_resync
            {
                trim_leading_pcm(&mut chunk, self.seek_seconds);
                if !chunk.samples.is_empty() {
                    self.chunks.push_back(chunk);
                }
            }
        }
        if self.warmup.is_some() {
            // Never show the warmup picture. Continuations are scheduled by
            // tick only after this batch's PCM has passed output backpressure.
            return Ok(());
        }
        if let Some(picture) = step.frame {
            if self.playing || self.seek_clock_held || !self.has_picture() {
                self.picture = Some(picture);
            } else {
                self.paused_picture = Some(picture);
            }
        }
        Ok(())
    }

    fn feed_audio(&mut self, ctx: &egui::Context) -> Result<()> {
        let minimum_seconds = if self.playing && self.clock == Clock::Wall {
            self.seconds().max(self.seek_seconds)
        } else {
            self.seek_seconds
        };
        while let Some(chunk) = self.chunks.front_mut() {
            if self.output.is_none() {
                trim_leading_pcm(chunk, minimum_seconds);
                if chunk.samples.is_empty() {
                    self.chunks.pop_front();
                    continue;
                }
                let output = match video_output::VideoOutput::new(
                    ctx.clone(),
                    NonZero::new(chunk.sample_rate)
                        .context(tr!(media.invalid_movie_sample_rate))?,
                    NonZero::new(chunk.channels).context(tr!(media.invalid_movie_channel_count))?,
                    chunk.start_sample_frame,
                ) {
                    Ok(output) => output,
                    Err(error) => {
                        self.fail_audio(format!("{error:#}"));
                        return Ok(());
                    }
                };
                output.volume(self.volume);
                self.output = Some(output);
                self.audio_eof = false;
                self.clock_seconds = self.clock_seconds.max(minimum_seconds);
                self.clock_at = Instant::now();
                self.clock = Clock::Waiting;
            }
            let output = self.output.as_ref().expect("created above");
            let accepted = match output.try_push_at(chunk.start_sample_frame, &mut chunk.samples) {
                Ok(accepted) => accepted,
                Err(error) => {
                    // A worker/device can stop after update_clock's snapshot.
                    // Revoke only the audio transport and keep decoding pictures.
                    self.fail_audio(format!("{error:#}"));
                    return Ok(());
                }
            };
            if !accepted {
                if !self.playing || (self.seek_clock_held && !self.has_picture()) {
                    // The decoder can fill the queue with an audio tail before
                    // publishing the target picture. Finish obtaining the
                    // picture, then rebuild audio when playback can drain it.
                    self.output = None;
                    self.chunks.clear();
                    self.audio_resync = true;
                    self.clock = Clock::Wall;
                }
                break;
            }
            self.chunks.pop_front();
        }
        if self.playing && self.seek_clock_held && self.has_picture() && self.output.is_some() {
            // Audio reconstruction after a seek already has the target picture.
            self.release_seek_clock();
        }
        if let Some(output) = &self.output {
            if self.playing && !self.seek_clock_held && self.clock == Clock::Wall {
                output.resume_at(self.seconds());
            }
            let status = output.status();
            if self.playing
                && !self.seek_clock_held
                && !status.playing
                && !status.finished
                && status.error.is_none()
            {
                output.play(true);
            }
            if let Some(error) = status.error {
                self.fail_audio(error);
                return Ok(());
            }
            if self.next_frame >= self.info.frame_count && self.reached && self.chunks.is_empty() {
                output.finish();
            }
        }
        Ok(())
    }

    fn release_seek_clock(&mut self) {
        self.seek_clock_held = false;
        self.clock_at = Instant::now();
    }

    pub(super) fn pause(&mut self) {
        let _ = self.command(&VideoOp::Pause, false);
    }

    fn fail(&mut self) {
        self.play(false);
        self.worker.cancel();
        self.pending = None;
        self.warmup = None;
        self.picture = None;
        self.paused_picture = None;
        self.seek_clock_held = false;
        self.chunks.clear();
        self.output = None;
        self.clock = Clock::Wall;
        self.upload = None;
        self.failed = true;
    }

    // Called only once the decoder and pending PCM/picture work are drained.
    // The callback can finish after tick's first clock snapshot. Consume the
    // final snapshot for both clock/EOF acknowledgement and the stop decision.
    fn finish_playback_from_status(&mut self, status: Option<&video_output::Status>, now: Instant) {
        let should_stop = self.playing
            && self.seconds_at(status, now) >= self.frame_seconds(self.info.frame_count)
            && status.is_none_or(|status| status.finished);
        // An early EOF poll must not re-anchor the clock after presenting a seek
        // target. Only consume a second snapshot when it carries a terminal
        // device transition or we actually reach the end of the movie.
        if should_stop || status.is_some_and(|status| status.finished || status.error.is_some()) {
            self.update_clock_from_status(status, now);
        }
        if should_stop {
            self.play(false);
        }
    }

    fn advance(&mut self, ctx: &egui::Context) -> Result<()> {
        self.transport_ticks = self.transport_ticks.saturating_add(1);
        self.last_tick = Instant::now();
        if self.failed {
            return Ok(());
        }
        self.update_clock();
        if let Some(response) = self.worker.try_recv()?
            && self.pending == Some(response.id)
        {
            self.pending = None;
            self.accept(response.result?)?;
        }
        self.feed_audio(ctx)?;
        let due = !self.playing
            || self.picture.as_ref().is_some_and(|picture| {
                self.seconds() + 0.000_001 >= self.frame_seconds(picture.index)
            });
        if due && let Some(picture) = self.picture.take() {
            let size = [self.info.width as usize, self.info.height as usize];
            ensure!(
                size.iter()
                    .all(|side| *side <= ctx.input(|input| input.max_texture_side)),
                tr!(media.movie_exceeds_device_texture_dimensions)
            );
            self.frame = picture.index;
            self.upload = Some(picture);
            if self.playing && self.audio_resync {
                self.seek_with_picture(self.frame, true)?;
            } else if self.seek_clock_held {
                self.release_seek_clock();
                if self.playing
                    && let Some(output) = &self.output
                {
                    output.play(true);
                }
            }
        }
        if self.pending.is_none() && self.picture.is_none() && self.chunks.is_empty() {
            if self.reached
                && let Some(wanted) = self.warmup.take()
            {
                self.request(
                    wanted,
                    if self.audio_resync {
                        VideoAudioMode::Discard
                    } else {
                        VideoAudioMode::Emit
                    },
                )?;
            } else if !self.reached {
                self.request(
                    self.target,
                    if self.audio_resync {
                        VideoAudioMode::Discard
                    } else {
                        VideoAudioMode::Emit
                    },
                )?;
            } else if self.playing && self.next_frame < self.info.frame_count {
                self.request(self.next_frame, VideoAudioMode::Emit)?;
            } else if self.playing {
                let status = self.output.as_ref().map(|output| output.status());
                self.finish_playback_from_status(status.as_ref(), Instant::now());
            }
        }
        if self.playing || self.pending.is_some() {
            ctx.request_repaint_after(Duration::from_millis(10));
        }
        Ok(())
    }
}

fn trim_leading_pcm(chunk: &mut VideoPcmChunk, seconds: f64) {
    let minimum = (seconds.max(0.) * f64::from(chunk.sample_rate)).ceil() as u64;
    let frames = chunk.samples.len() / usize::from(chunk.channels);
    let skip = minimum
        .saturating_sub(chunk.start_sample_frame)
        .min(frames as u64) as usize;
    let samples = skip * usize::from(chunk.channels);
    if samples > 0 {
        chunk.samples.drain(..samples);
    }
    chunk.start_sample_frame += skip as u64;
    chunk.pts_ns = ((u128::from(chunk.start_sample_frame) * 1_000_000_000)
        / u128::from(chunk.sample_rate)) as u64;
}

// Slider allocates its rail, number editor and label separately. Reserve the
// actual text/button widths before allocating the rail, including the largest
// frame number, so neither locale nor playback can expand the inspector.
fn fit_video_slider(ui: &mut egui::Ui, label: &str, max_value: Option<&str>) {
    let color = ui.visuals().text_color();
    let label_width = ui
        .painter()
        .layout_no_wrap(
            label.to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            color,
        )
        .size()
        .x;
    let value_width = max_value.map_or(0., |text| {
        let font = ui.style().drag_value_text_style.resolve(ui.style());
        (ui.painter()
            .layout_no_wrap(text.to_owned(), font, color)
            .size()
            .x
            + 2. * ui.spacing().button_padding.x)
            .max(ui.spacing().interact_size.x)
    });
    let gaps = if max_value.is_some() { 2. } else { 1. };
    ui.spacing_mut().slider_width = (ui.available_width()
        - label_width
        - value_width
        - gaps * ui.spacing().item_spacing.x
        - 2.)
        .max(1.);
}

// Paths and codec errors often contain long tokens without spaces. Normal word
// wrapping can still grow a ScrollArea; explicit hard wrapping keeps all text
// readable inside the existing panel instead of creating a hidden horizontal tail.
fn video_message(ui: &mut egui::Ui, text: impl ToString, color: egui::Color32) {
    let mut job = egui::text::LayoutJob::simple(
        text.to_string(),
        egui::TextStyle::Small.resolve(ui.style()),
        color,
        ui.available_width(),
    );
    job.wrap.break_anywhere = true;
    ui.add(egui::Label::new(job).wrap());
}

impl Browser {
    fn video_command(&mut self, operation: &VideoOp) -> Result<()> {
        ensure!(
            self.selection
                .as_ref()
                .is_some_and(|s| s.kind == AssetKind::Video),
            tr!(media.video_command_requires_video_file_mode)
        );
        if matches!(operation, VideoOp::Retry) {
            ensure!(
                self.request_id.is_none(),
                tr!(media.video_initialization_pending)
            );
            let selection = self
                .selection
                .clone()
                .context(tr!(media.no_video_selection))?;
            self.submit_selection(selection, false);
        } else {
            self.video_view
                .as_ref()
                .context(tr!(media.video_not_initialized))?
                .state_mut()
                .command(operation, self.preview_visible)?;
        }
        Ok(())
    }
    pub(super) fn clear_video(&mut self) {
        self.video_view = None;
    }

    pub(super) fn accept_video(&mut self, resource: preview::VideoResource, ctx: &egui::Context) {
        match VideoView::new(resource, ctx) {
            Ok(view) => self.video_view = Some(view),
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    // App::logic receives errors only. The independent owner advances transport;
    // painting only drains the latest upload.
    pub(crate) fn poll_video(&mut self, ctx: &egui::Context) {
        // The transport actor progresses independently of native/UI cadence.
        // This consumer only publishes errors; it must never tick a second time.
        let _ = ctx;
        if let Some(view) = &self.video_view
            && let Some(error) = view.take_error()
        {
            self.error = Some(error);
        }
    }

    pub(super) fn preview_video(&mut self, ui: &mut egui::Ui) {
        self.canvas_rect = None;
        let mut panes = layout::preview_panes(ui, "video", self.selection.as_ref());
        let mut retry = false;
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("video-error-settings")
                .max_height(100.)
                .show(settings, |ui| {
                    retry = if let Some(error) = &self.error {
                        egui::ScrollArea::vertical()
                            .id_salt("preview-transport-error")
                            .max_height((ui.available_height() * 0.2).clamp(24., 80.))
                            .auto_shrink([false, true])
                            .show(ui, |ui| {
                                video_message(ui, error, crate::ui_theme::ERROR);
                            });
                        ui.button(tr!(common.retry_selected_asset)).clicked()
                    } else {
                        false
                    };
                });
        }
        if retry && let Err(error) = self.video_command(&VideoOp::Retry) {
            self.error = Some(format!("{error:#}"));
        }
        let Some(view) = &mut self.video_view else {
            let ui = &mut panes.canvas;
            let (rect, _) = ui.allocate_exact_size(
                ui.available_size().max(egui::vec2(1., 1.)),
                egui::Sense::hover(),
            );
            self.canvas_rect = Some(rect);
            ui.painter()
                .rect_filled(rect, 0., egui::Color32::from_rgb(10, 12, 16));
            let pending = self.request_id.is_some();
            if pending {
                ui.put(
                    egui::Rect::from_center_size(
                        rect.center() - egui::vec2(0., 18.),
                        egui::vec2(20., 20.),
                    ),
                    egui::Spinner::new(),
                );
            }
            // Keep the placeholder in the canvas and in the accessibility tree.
            // Direct painter text would be invisible to screen readers.
            let message = if pending {
                tr!(common.reading_assets)
            } else {
                tr!(media.no_video_loaded)
            };
            ui.put(
                egui::Rect::from_center_size(
                    rect.center() + egui::vec2(0., if pending { 12. } else { 0. }),
                    egui::vec2(rect.width(), 22.),
                ),
                egui::Label::new(egui::RichText::new(message).color(egui::Color32::LIGHT_GRAY))
                    .wrap(),
            );
            return;
        };
        let mut state = view.state_mut();
        let view = &mut *state;
        view.upload_picture(ui.ctx());
        if let Some(settings) = panes.settings.as_mut() {
            #[cfg(test)]
            let inspector = settings.max_rect();
            let _scroll = egui::ScrollArea::vertical()
                .id_salt("video-settings")
                .auto_shrink([false, false])
                .show(settings, |ui| {
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(6., 3.);
                        ui.spacing_mut().button_padding = egui::vec2(8., 4.);
                        // Stable two-column controls: Play/Pause and frame digits
                        // must not reshuffle the rows as playback changes state.
                        ui.columns(2, |columns| {
                            let label = if view.playing {
                                tr!(common.pause)
                            } else {
                                tr!(common.play)
                            };
                            let size = egui::vec2(
                                columns[0].available_width(),
                                columns[0].spacing().interact_size.y,
                            );
                            if columns[0]
                                .add_sized(size, egui::Button::new(label).wrap())
                                .clicked()
                                && let Err(error) = view.command(
                                    &if view.playing {
                                        VideoOp::Pause
                                    } else {
                                        VideoOp::Play
                                    },
                                    true,
                                )
                            {
                                self.error = Some(format!("{error:#}"));
                            }
                            let size = egui::vec2(
                                columns[1].available_width(),
                                columns[1].spacing().interact_size.y,
                            );
                            if columns[1]
                                .add_sized(size, egui::Button::new(tr!(media.stop)).wrap())
                                .clicked()
                                && let Err(error) = view.command(&VideoOp::Stop, true)
                            {
                                self.error = Some(format!("{error:#}"));
                            }
                            for (column, label, direction) in [
                                (0, tr!(common.previous_frame), -1isize),
                                (1, tr!(common.next_frame), 1),
                            ] {
                                let ui = &mut columns[column];
                                if ui
                                    .add_sized(
                                        [ui.available_width(), ui.spacing().interact_size.y],
                                        egui::Button::new(label).wrap(),
                                    )
                                    .clicked()
                                    && let Err(error) = view.command(
                                        &if direction < 0 {
                                            VideoOp::Previous
                                        } else {
                                            VideoOp::Next
                                        },
                                        true,
                                    )
                                {
                                    self.error = Some(format!("{error:#}"));
                                }
                            }
                        });
                        let mut track_choice = view.track;
                        egui::ComboBox::from_id_salt("movie-audio-track")
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(view.track.map_or_else(
                                || tr!(media.muted).to_string(),
                                |track| tr!(media.audio_track_index, index = track + 1),
                            ))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut track_choice, None, tr!(media.muted));
                                for track in &view.info.audio_tracks {
                                    ui.selectable_value(
                                        &mut track_choice,
                                        Some(track.track_index),
                                        tr!(
                                            media.index_rate_hz_channels_ch,
                                            index = track.track_index + 1,
                                            rate = track.sample_rate,
                                            channels = track.channels
                                        ),
                                    );
                                }
                            });
                        if track_choice != view.track
                            && let Err(error) = view.command(
                                &VideoOp::Track {
                                    index: track_choice.map(|i| i as u32),
                                },
                                true,
                            )
                        {
                            self.error = Some(format!("{error:#}"));
                        }
                        fit_video_slider(ui, tr!(media.volume), None);
                        let mut volume = view.volume;
                        if ui
                            .add(
                                egui::Slider::new(&mut volume, 0.0..=1.0)
                                    .text(tr!(media.volume))
                                    .show_value(false),
                            )
                            .changed()
                            && let Err(error) = view.command(&VideoOp::Volume { volume }, true)
                        {
                            self.error = Some(format!("{error:#}"));
                        }
                        let last = view.info.frame_count.saturating_sub(1);
                        fit_video_slider(ui, tr!(common.frame), Some(&last.to_string()));
                        let mut frame = view.frame;
                        if ui
                            .add(egui::Slider::new(&mut frame, 0..=last).text(tr!(common.frame)))
                            .changed()
                            && let Err(error) = view.command(
                                &VideoOp::Seek {
                                    frame: frame as u32,
                                },
                                true,
                            )
                        {
                            self.error = Some(format!("{error:#}"));
                        }
                        ui.small(format!(
                            "{:.2} / {:.2} s · {} × {} · {:.3} fps",
                            view.seconds(),
                            view.frame_seconds(view.info.frame_count),
                            view.info.width,
                            view.info.height,
                            f64::from(view.info.fps_num) / f64::from(view.info.fps_den)
                        ));
                    });
                    if let Some(error) = view.audio_error.clone() {
                        video_message(
                            ui,
                            tr!(
                                media.audio_device_error_video_continues_muted,
                                error = error
                            ),
                            crate::ui_theme::WARNING,
                        );
                        if ui.button(tr!(media.retry_audio_device)).clicked()
                            && let Err(error) = view.command(&VideoOp::RetryAudio, true)
                        {
                            self.error = Some(format!("{error:#}"));
                        }
                    }

                    if self.selection.as_ref().is_none_or(|s| s.name != view.name) {
                        ui.add(egui::Label::new(&view.name).truncate())
                            .on_hover_text(&view.name);
                    }
                    let source = format!("{} · {}", view.resolved_name, view.source);
                    ui.add(egui::Label::new(egui::RichText::new(&source).small()).truncate())
                        .on_hover_text(&source);
                    if view.fallback_note.is_some() || !view.info.warnings.is_empty() {
                        egui::CollapsingHeader::new(tr!(media.warning))
                            .id_salt("video-warnings")
                            .show(ui, |ui| {
                                if let Some(note) = &view.fallback_note {
                                    video_message(ui, note, ui.visuals().weak_text_color());
                                }
                                for warning in &view.info.warnings {
                                    video_message(ui, warning, ui.visuals().weak_text_color());
                                }
                            });
                    }
                    if let Some(output) = &view.output {
                        let status = output.status();
                        ui.small(tr!(
                            media.audio_buffer_seconds_underruns_count,
                            seconds = format!("{:.2}", status.pending_seconds),
                            count = status.underruns
                        ));
                    }
                });
            #[cfg(test)]
            settings.ctx().data_mut(|data| {
                data.insert_temp(
                    egui::Id::unique("video-layout-snapshot"),
                    VideoLayoutSnapshot {
                        inspector,
                        scroll_viewport: _scroll.inner_rect,
                        content_size: _scroll.content_size,
                    },
                );
            });
        }
        let ui = &mut panes.canvas;
        let (rect, _) = ui.allocate_exact_size(
            ui.available_size().max(egui::vec2(1., 1.)),
            egui::Sense::hover(),
        );
        self.canvas_rect = Some(rect);
        ui.painter()
            .rect_filled(rect, 0., egui::Color32::from_rgb(10, 12, 16));
        if let Some(texture) = &view.texture {
            let size = egui::vec2(view.info.width as f32, view.info.height as f32);
            let scale = (rect.width() / size.x).min(rect.height() / size.y);
            let fitted = egui::Rect::from_center_size(rect.center(), size * scale);
            ui.painter().image(
                texture.id(),
                fitted,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                egui::Color32::WHITE,
            );
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                tr!(common.loading_game_assets),
                egui::FontId::proportional(14.),
                egui::Color32::LIGHT_GRAY,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pcm_seek_trimming_keeps_complete_stereo_frames_and_contiguous_clock() {
        let mut chunk = VideoPcmChunk {
            track_index: 0,
            packet_index: 0,
            sample_rate: 1000,
            channels: 2,
            start_sample_frame: 4,
            pts_ns: 4_000_000,
            source_time_ns: None,
            samples: vec![1., 2., 3., 4., 5., 6.],
        };
        trim_leading_pcm(&mut chunk, 0.005);
        assert_eq!(chunk.samples, [3., 4., 5., 6.]);
        assert_eq!(chunk.start_sample_frame, 5);
        assert_eq!(chunk.pts_ns, 5_000_000);
        trim_leading_pcm(&mut chunk, 1.);
        assert!(chunk.samples.is_empty());
        assert_eq!(chunk.start_sample_frame, 7);
    }
}

#[cfg(test)]
#[path = "video_ui_tests.rs"]
mod ui_tests;

#[path = "smoke_support/smoke_video.rs"]
#[cfg(feature = "smoke-test")]
mod smoke;

#[cfg(test)]
#[path = "video_seek_tests.rs"]
mod seek_tests;

#[cfg(test)]
#[path = "video_autonomous_audio_tests.rs"]
mod autonomous_audio_tests;
