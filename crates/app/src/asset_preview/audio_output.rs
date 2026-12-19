//! Audio-device ownership and callback-safe cancellation for the resource browser.
use crate::i18n::tr;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use std::{
    num::NonZero,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, TryLockError, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

mod device_rate;
pub(super) use device_rate::DeviceRateSource;

/// The callback shares decoded samples. Replacing a clip never copies its PCM.
pub(super) struct Pcm {
    pub samples: Arc<[f32]>,
    pub rate: NonZero<u32>,
    pub channels: NonZero<u16>,
}

#[derive(Clone, Copy, Default)]
struct Position {
    sample: usize,
    revision: u64,
}

impl Position {
    fn commit(&mut self, rendered: Self) {
        if self.revision == rendered.revision {
            self.sample = rendered.sample;
        }
    }
}

struct Cursor {
    position: Mutex<Position>,
    audible: AtomicBool,
    cancelled: AtomicBool,
}

impl Cursor {
    fn new(audible: bool) -> Self {
        Self {
            position: Mutex::new(Position::default()),
            audible: AtomicBool::new(audible),
            cancelled: AtomicBool::new(false),
        }
    }

    fn sample(&self) -> usize {
        self.position
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .sample
    }

    fn seek(&self, sample: usize) {
        let mut position = self.position.lock().unwrap_or_else(|e| e.into_inner());
        position.sample = sample;
        position.revision = position.revision.wrapping_add(1);
    }

    // The device callback never waits for UI seek/status operations. A poisoned
    // control lock is recoverable, just like the actor's state lock.
    fn try_position(&self) -> Option<MutexGuard<'_, Position>> {
        match self.position.try_lock() {
            Ok(position) => Some(position),
            Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

struct Track {
    pcm: Arc<Pcm>,
    cursor: Arc<Cursor>,
}

#[derive(Default)]
struct State {
    track: Option<Arc<Track>>,
    volume: f32,
    retry: u64,
    error: Option<String>,
    ready: bool,
    stopped: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

pub(super) struct Playback {
    shared: Arc<Shared>,
    worker: Option<std::thread::JoinHandle<()>>,
}

pub(super) struct Status {
    pub seconds: f64,
    pub playing: bool,
    pub ready: bool,
    pub error: Option<String>,
}

impl Playback {
    pub fn new(ctx: egui::Context) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.state.lock().unwrap().volume = 0.8;
        let worker = shared.clone();
        let worker = std::thread::Builder::new()
            .name("resource-audio-output".into())
            .spawn(move || output_loop(worker, ctx))
            .context(tr!(media.unable_start_audio_output_worker))?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }

    pub fn load(&self, pcm: Arc<Pcm>) -> Result<()> {
        ensure!(
            matches!(pcm.channels.get(), 1 | 2)
                && !pcm.samples.is_empty()
                && pcm
                    .samples
                    .len()
                    .is_multiple_of(usize::from(pcm.channels.get())),
            tr!(media.invalid_audio_sample_layout)
        );
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!state.stopped, tr!(media.audio_output_worker_stopped));
        revoke(&mut state);
        state.track = Some(Arc::new(Track {
            pcm,
            cursor: Arc::new(Cursor::new(false)),
        }));
        state.error = None;
        self.shared.wake.notify_one();
        Ok(())
    }

    pub fn clear(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        revoke(&mut state);
        state.error = None;
        self.shared.wake.notify_one();
    }

    pub fn play(&self, playing: bool) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(track) = &state.track {
            if playing && track.cursor.sample() >= track.pcm.samples.len() {
                track.cursor.seek(0);
            }
            track.cursor.audible.store(playing, Ordering::Release);
        }
        // Each deliberate Play can retry a disconnected or newly available device.
        if playing {
            state.retry = state.retry.wrapping_add(1);
            state.error = None;
        }
        self.shared.wake.notify_one();
    }

    pub fn seek(&self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(track) = &state.track {
            let channels = usize::from(track.pcm.channels.get());
            let frames = track.pcm.samples.len() / channels;
            let frame =
                (seconds.max(0.) * f64::from(track.pcm.rate.get())).min(frames as f64) as usize;
            track.cursor.seek(frame * channels);
        }
        self.shared.wake.notify_one();
    }

    pub fn volume(&self, volume: f32) {
        if !volume.is_finite() {
            return;
        }
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .volume = volume.clamp(0., 1.);
        self.shared.wake.notify_one();
    }

    pub fn status(&self) -> Status {
        let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut status = Status {
            seconds: 0.,
            playing: false,
            ready: state.ready,
            error: state.error.clone(),
        };
        if let Some(track) = &state.track {
            let sample = track.cursor.sample().min(track.pcm.samples.len());
            status.seconds = sample as f64
                / f64::from(track.pcm.channels.get())
                / f64::from(track.pcm.rate.get());
            status.playing =
                track.cursor.audible.load(Ordering::Acquire) && sample < track.pcm.samples.len();
        }
        status
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            revoke(&mut state);
            state.stopped = true;
            self.shared.wake.notify_one();
        }
        // Do not return while a detached actor may still own the device stream.
        // The state lock must be released first so the worker can observe stop.
        if let Some(worker) = self.worker.take()
            && worker.thread().id() != std::thread::current().id()
        {
            let _ = worker.join();
        }
    }
}

fn revoke(state: &mut State) {
    if let Some(track) = state.track.take() {
        track.cursor.cancelled.store(true, Ordering::Release);
        track.cursor.audible.store(false, Ordering::Release);
    }
    state.ready = false;
}

/// A finite, frame-aligned PCM reader. Output-frame publication belongs to
/// Samples, so interpolation lookahead never advances the public playhead.
struct PcmSource {
    track: Weak<Track>,
    channels: NonZero<u16>,
    rate: NonZero<u32>,
    sample: usize,
}

impl Iterator for PcmSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        self.nth(0)
    }

    fn nth(&mut self, n: usize) -> Option<f32> {
        let track = self.track.upgrade()?;
        if track.cursor.cancelled.load(Ordering::Acquire) {
            return None;
        }
        let samples = &track.pcm.samples;
        let index = self.sample.saturating_add(n).min(samples.len());
        self.sample = index.saturating_add(1).min(samples.len());
        samples.get(index).copied()
    }
}

impl Source for PcmSource {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZero<u16> {
        self.channels
    }
    fn sample_rate(&self) -> NonZero<u32> {
        self.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Publish progress only after a whole output frame. A seek increments the
/// revision even at the same position and supersedes any deferred publication.
/// Silence at EOF retains the source for subsequent seek or replay.
struct Samples {
    cursor: Arc<Cursor>,
    sample_count: usize,
    source: DeviceRateSource<PcmSource>,
    channel: usize,
    origin: usize,
    revision: Option<u64>,
    pending: Option<Position>,
    silent: bool,
}

impl Samples {
    fn new(track: &Arc<Track>, rate: NonZero<u32>) -> Self {
        let cursor = track.cursor.clone();
        let source = DeviceRateSource::new(
            PcmSource {
                track: Arc::downgrade(track),
                channels: track.pcm.channels,
                rate: track.pcm.rate,
                sample: 0,
            },
            rate,
        )
        .with_alive(move || !cursor.cancelled.load(Ordering::Acquire));
        Self {
            cursor: track.cursor.clone(),
            sample_count: track.pcm.samples.len(),
            source,
            channel: 0,
            origin: 0,
            revision: None,
            pending: None,
            silent: true,
        }
    }

    fn prepare_frame(&mut self) {
        self.silent = true;
        let Some(mut position) = self.cursor.try_position() else {
            return;
        };
        if let Some(rendered) = self.pending.take() {
            position.commit(rendered);
        }
        if self.revision != Some(position.revision) {
            self.source.inner_mut().sample = position.sample;
            self.source.reset();
            self.origin = position.sample;
            self.revision = Some(position.revision);
        }
        self.silent =
            !self.cursor.audible.load(Ordering::Acquire) || position.sample >= self.sample_count;
    }

    fn finish_frame(&mut self) {
        if !self.silent
            && let Some(revision) = self.revision
        {
            let channels = usize::from(self.source.channels().get());
            let remaining = (self.sample_count - self.origin) / channels;
            let frames = self.source.input_frames().min(remaining as u64) as usize;
            self.pending = Some(Position {
                sample: self.origin + frames * channels,
                revision,
            });
        }
        if self.pending.is_some()
            && let Some(mut position) = self.cursor.try_position()
            && let Some(rendered) = self.pending.take()
        {
            position.commit(rendered);
        }
    }
}

impl Iterator for Samples {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.cursor.cancelled.load(Ordering::Acquire) {
            return None;
        }
        if self.channel == 0 {
            self.prepare_frame();
        }
        let rendered = if self.silent {
            0.
        } else {
            self.source.next().unwrap_or(0.)
        };
        if self.cursor.cancelled.load(Ordering::Acquire) {
            return None;
        }
        let sample = if self.cursor.audible.load(Ordering::Acquire) {
            rendered
        } else {
            0.
        };
        self.channel = (self.channel + 1) % usize::from(self.source.channels().get());
        if self.channel == 0 {
            self.finish_frame();
        }
        Some(sample)
    }
}

impl Source for Samples {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZero<u16> {
        self.source.channels()
    }
    fn sample_rate(&self) -> NonZero<u32> {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

struct Output {
    _device: MixerDeviceSink,
    player: Player,
    // Device or mixer teardown may lag application-side revocation.
    track: Weak<Track>,
    error: std::sync::mpsc::Receiver<rodio::cpal::StreamError>,
    retry: u64,
}

fn open(track: &Arc<Track>, retry: u64) -> Result<Output> {
    let (callback_error, error) = std::sync::mpsc::sync_channel(1);
    let mut device = DeviceSinkBuilder::from_default_device()?
        .with_error_callback(move |failure| {
            // Formatting and UI wakeup stay on the control thread. The bounded
            // channel keeps the first outstanding device error.
            let _ = callback_error.try_send(failure);
        })
        .open_sink_or_fallback()?;
    device.log_on_drop(false);
    let player = Player::connect_new(device.mixer());
    player.pause();
    player.append(Samples::new(track, device.config().sample_rate()));
    Ok(Output {
        _device: device,
        player,
        track: Arc::downgrade(track),
        error,
        retry,
    })
}

fn record_device_failure(
    state: &mut State,
    track: &Arc<Track>,
    output_retry: u64,
    failure: impl std::fmt::Display,
) {
    if state
        .track
        .as_ref()
        .is_none_or(|current| !Arc::ptr_eq(current, track))
    {
        return;
    }
    state.ready = false;
    // An old stream may fail after the UI has submitted another Play. Keep
    // that request audible so the actor can open the device for its new retry.
    if state.retry == output_retry {
        track.cursor.audible.store(false, Ordering::Release);
        state.error = Some(format!("{failure}"));
    }
}

fn output_loop(shared: Arc<Shared>, ctx: egui::Context) {
    struct Exit(Arc<Shared>, egui::Context);
    impl Drop for Exit {
        fn drop(&mut self) {
            let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
            revoke(&mut state);
            state.stopped = true;
            self.1.request_repaint();
        }
    }
    let _exit = Exit(shared.clone(), ctx.clone());
    let mut output: Option<Output> = None;
    let mut attempted: Option<(usize, u64)> = None;
    loop {
        let (track, retry, volume) = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.stopped {
                break;
            }
            // Timed wake also observes device errors without queuing control messages.
            state = shared
                .wake
                .wait_timeout(state, Duration::from_millis(25))
                .unwrap_or_else(|e| e.into_inner())
                .0;
            if state.stopped {
                break;
            }
            (state.track.clone(), state.retry, state.volume)
        };
        if output.as_ref().is_some_and(|old| {
            track
                .as_ref()
                .is_none_or(|track| !std::ptr::eq(Arc::as_ptr(track), old.track.as_ptr()))
        }) {
            output = None;
            attempted = None;
        }
        let Some(track) = track else {
            continue;
        };
        if let Some((failure, output_retry)) = output.as_ref().and_then(|out| {
            out.error
                .try_recv()
                .ok()
                .map(|failure| (failure, out.retry))
        }) {
            output = None;
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            record_device_failure(&mut state, &track, output_retry, failure);
            ctx.request_repaint();
        }
        let identity = (Arc::as_ptr(&track) as usize, retry);
        if output.is_none()
            && track.cursor.audible.load(Ordering::Acquire)
            && attempted != Some(identity)
        {
            attempted = Some(identity);
            let result = open(&track, retry);
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if !state
                .track
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &track))
                || state.retry != retry
            {
                continue;
            }
            match result {
                Ok(opened) => {
                    output = Some(opened);
                    state.ready = true;
                    state.error = None;
                }
                Err(error) => {
                    track.cursor.audible.store(false, Ordering::Release);
                    state.error = Some(format!("{error:#}"));
                    state.ready = false;
                }
            }
            ctx.request_repaint();
        }
        if let Some(out) = &mut output {
            // A live output acknowledges this Play only after draining its old
            // errors. Future errors belong to the last acknowledged retry.
            out.retry = retry;
            attempted = Some(identity);
            out.player.set_volume(volume);
            if track.cursor.audible.load(Ordering::Acquire)
                && track.cursor.sample() < track.pcm.samples.len()
            {
                out.player.play();
            } else {
                out.player.pause();
            }
        }
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod frame_tests {
    use super::tests::track;
    use super::*;

    #[test]
    fn seek_between_channels_never_splices_frames() {
        let track = track(2, 2, &[1., 2., 3., 4., 5., 6.]);
        let mut source = Samples::new(&track, NonZero::new(2).unwrap());
        assert_eq!(source.next(), Some(1.));
        track.cursor.seek(4);
        assert_eq!(source.next(), Some(2.));
        assert_eq!(source.next(), Some(5.));
        assert_eq!(source.next(), Some(6.));
        assert_eq!(track.cursor.sample(), 6);
    }
}
