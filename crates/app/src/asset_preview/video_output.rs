//! Bounded movie PCM queue. Device operations run outside the UI and callback.
use super::audio_output::DeviceRateSource;
use crate::i18n::tr;
use anyhow::{Context, Result, ensure};
use eframe::egui;
use rodio::{DeviceSinkBuilder, MixerDeviceSink, Player, Source};
use std::{
    collections::VecDeque,
    num::NonZero,
    sync::{
        Arc, Condvar, Mutex, TryLockError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const MAX_QUEUE_BYTES: usize = 8 * 1024 * 1024;
const MAX_QUEUE_CHUNKS: usize = 32;

#[cfg(test)]
std::thread_local! {
    static TEST_WITHOUT_DEVICE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run real queue/transport code without starting a device actor on this thread.
/// Thread-local scoping keeps parallel tests and normal output tests independent.
#[cfg(test)]
pub(super) fn test_without_device<T>(run: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_WITHOUT_DEVICE.with(|flag| flag.set(self.0));
        }
    }
    let _restore = Restore(TEST_WITHOUT_DEVICE.with(|flag| flag.replace(true)));
    run()
}

struct Packet {
    samples: Vec<f32>,
    position: usize,
    start_frame: u64,
}

struct Queue {
    packets: VecDeque<Packet>,
    append_frame: u64,
    // A gap must be aligned by the producer before the callback reads again.
    awaiting_refill: bool,
    // Keep the unread packet with the stream across device replacement.
    current: Option<Packet>,
}

struct Stream {
    queue: Mutex<Queue>,
    rate: NonZero<u32>,
    channels: NonZero<u16>,
    emitted_frame: AtomicU64,
    starved: AtomicBool,
    retained_bytes: AtomicUsize,
    pending_frames: AtomicU64,
    #[cfg(test)]
    consumed_frames: AtomicU64,
    audible: AtomicBool,
    cancelled: AtomicBool,
    end: AtomicBool,
    finished: AtomicBool,
    underruns: AtomicU64,
}

impl Stream {
    fn revoke(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.audible.store(false, Ordering::Release);
        let mut queue = self.queue.lock().unwrap_or_else(|error| error.into_inner());
        queue.packets.clear();
        queue.current = None;
        self.retained_bytes.store(0, Ordering::Release);
        self.pending_frames.store(0, Ordering::Release);
    }
}

struct Control {
    volume: f32,
    retry: u64,
    ready: bool,
    error: Option<String>,
    stopped: bool,
}
struct Shared {
    stream: Arc<Stream>,
    control: Mutex<Control>,
    wake: Condvar,
}

pub(super) struct VideoOutput {
    shared: Arc<Shared>,
}

pub(super) struct Status {
    pub seconds: f64,
    pub ready: bool,
    pub playing: bool,
    pub finished: bool,
    pub starved: bool,
    pub pending_seconds: f64,
    /// Device-rate frames replaced with silence because PCM was unavailable.
    pub underruns: u64,
    pub error: Option<String>,
}

impl VideoOutput {
    pub fn new(
        ctx: egui::Context,
        rate: NonZero<u32>,
        channels: NonZero<u16>,
        origin_frame: u64,
    ) -> Result<Self> {
        ensure!(
            matches!(channels.get(), 1 | 2),
            tr!(media.invalid_movie_audio_channels)
        );
        let shared = Arc::new(Shared {
            stream: Arc::new(Stream {
                queue: Mutex::new(Queue {
                    packets: VecDeque::with_capacity(MAX_QUEUE_CHUNKS),
                    current: None,
                    append_frame: origin_frame,
                    awaiting_refill: false,
                }),
                rate,
                channels,
                emitted_frame: AtomicU64::new(origin_frame),
                starved: AtomicBool::new(false),
                retained_bytes: AtomicUsize::new(0),
                pending_frames: AtomicU64::new(0),
                #[cfg(test)]
                consumed_frames: AtomicU64::new(0),
                audible: AtomicBool::new(false),
                cancelled: AtomicBool::new(false),
                end: AtomicBool::new(false),
                finished: AtomicBool::new(false),
                underruns: AtomicU64::new(0),
            }),
            control: Mutex::new(Control {
                volume: 0.8,
                retry: 0,
                ready: false,
                error: None,
                stopped: false,
            }),
            wake: Condvar::new(),
        });
        #[cfg(test)]
        if TEST_WITHOUT_DEVICE.with(std::cell::Cell::get) {
            return Ok(Self { shared });
        }
        let worker = shared.clone();
        let language = crate::i18n::selected_language();
        std::thread::Builder::new()
            .name("resource-video-output".into())
            .spawn(move || {
                let _language = crate::i18n::enter(language);
                output_loop(worker, ctx);
            })
            .context(tr!(media.cannot_start_movie_audio_output))?;
        Ok(Self { shared })
    }

    /// Transfers the vector only on success. Backpressure leaves it with caller.
    #[cfg(test)]
    fn try_push(&self, samples: &mut Vec<f32>) -> Result<bool> {
        self.push_packet(None, samples)
    }

    pub fn try_push_at(&self, start_frame: u64, samples: &mut Vec<f32>) -> Result<bool> {
        self.push_packet(Some(start_frame), samples)
    }

    fn push_packet(&self, start_frame: Option<u64>, samples: &mut Vec<f32>) -> Result<bool> {
        let stream = &self.shared.stream;
        ensure!(
            !stream.cancelled.load(Ordering::Acquire),
            tr!(media.movie_output_revoked)
        );
        ensure!(
            !stream.end.load(Ordering::Acquire),
            tr!(media.movie_audio_ended)
        );
        let channels = usize::from(stream.channels.get());
        ensure!(
            samples.len().is_multiple_of(channels),
            tr!(media.incomplete_movie_pcm_frame)
        );
        ensure!(
            samples.iter().all(|sample| sample.is_finite()),
            tr!(media.nonfinite_movie_pcm)
        );
        if samples.is_empty() {
            return Ok(true);
        }
        let bytes = samples.capacity().saturating_mul(size_of::<f32>());
        ensure!(
            bytes <= MAX_QUEUE_BYTES,
            tr!(media.movie_pcm_packet_exceeds_queue_budget)
        );
        let mut queue = stream
            .queue
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        // Serialize publication with finish/revoke after potentially lengthy
        // packet validation. A concurrent EOF cannot accept another packet.
        ensure!(
            !stream.cancelled.load(Ordering::Acquire),
            tr!(media.movie_output_revoked)
        );
        ensure!(
            !stream.end.load(Ordering::Acquire),
            tr!(media.movie_audio_ended)
        );
        let chunks = queue.packets.len() + usize::from(queue.current.is_some());
        if chunks >= MAX_QUEUE_CHUNKS
            || stream.retained_bytes.load(Ordering::Acquire) > MAX_QUEUE_BYTES - bytes
        {
            return Ok(false);
        }
        let start_frame = start_frame.unwrap_or(queue.append_frame);
        ensure!(
            start_frame >= queue.append_frame,
            tr!(media.overlapping_movie_pcm_packets)
        );
        let frames = (samples.len() / channels) as u64;
        queue.append_frame = start_frame.saturating_add(frames);
        stream.retained_bytes.fetch_add(bytes, Ordering::AcqRel);
        stream.pending_frames.fetch_add(frames, Ordering::AcqRel);
        queue.packets.push_back(Packet {
            samples: std::mem::take(samples),
            position: 0,
            start_frame,
        });
        self.shared.wake.notify_one();
        Ok(true)
    }

    /// Release the callback's refill gate only after trimming all queued PCM
    /// older than the wall-clock playhead. The callback cannot pop a packet
    /// between trimming and releasing the gate.
    pub fn resume_at(&self, seconds: f64) {
        let stream = &self.shared.stream;
        if !stream.starved.load(Ordering::Acquire) {
            return;
        }
        let minimum = ((seconds * f64::from(stream.rate.get())).ceil() as u64)
            .max(stream.emitted_frame.load(Ordering::Acquire));
        let channels = usize::from(stream.channels.get());
        let mut queue = stream
            .queue
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if !queue.awaiting_refill {
            return;
        }
        loop {
            if queue.current.is_none() {
                queue.current = queue.packets.pop_front();
            }
            let Some(packet) = &mut queue.current else {
                break;
            };
            let frame = packet
                .start_frame
                .saturating_add((packet.position / channels) as u64);
            let available = (packet.samples.len() - packet.position) / channels;
            let skip = minimum.saturating_sub(frame).min(available as u64) as usize;
            packet.position += skip * channels;
            stream
                .pending_frames
                .fetch_sub(skip as u64, Ordering::AcqRel);
            if skip < available {
                // A discontinuity may put the next packet ahead of the clock.
                // Wait until its first sample is due rather than jumping ahead.
                queue.awaiting_refill = frame > minimum;
                break;
            }
            let bytes = packet.samples.capacity() * size_of::<f32>();
            stream.retained_bytes.fetch_sub(bytes, Ordering::AcqRel);
            queue.current = None;
        }
    }

    pub fn play(&self, playing: bool) {
        let mut state = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if state.stopped || self.shared.stream.cancelled.load(Ordering::Acquire) {
            return;
        }
        self.shared.stream.audible.store(
            playing && !self.shared.stream.finished.load(Ordering::Acquire),
            Ordering::Release,
        );
        if playing {
            state.retry = state.retry.wrapping_add(1);
            state.error = None;
        }
        self.shared.wake.notify_one();
    }

    pub fn volume(&self, volume: f32) {
        if volume.is_finite() {
            self.shared
                .control
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .volume = volume.clamp(0., 1.);
            self.shared.wake.notify_one();
        }
    }

    pub fn finish(&self) {
        if self.shared.stream.end.load(Ordering::Acquire) {
            return;
        }
        let _queue = self
            .shared
            .stream
            .queue
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        self.shared.stream.end.store(true, Ordering::Release);
        self.shared.wake.notify_one();
    }

    /// Read exactly the queued source-rate PCM through the production raw
    /// callback source, without interpolation, a hardware device, or an extra
    /// read past the queue's end (which would set its refill gate).
    /// This intentionally does not advance the transport's presentation clock.
    #[cfg(test)]
    pub(super) fn test_take_queued_pcm(&self) -> Vec<f32> {
        assert!(TEST_WITHOUT_DEVICE.with(std::cell::Cell::get));
        let count = usize::try_from(self.shared.stream.pending_frames.load(Ordering::Acquire))
            .unwrap()
            .checked_mul(usize::from(self.shared.stream.channels.get()))
            .unwrap();
        let mut source = QueueSamples::new(self.shared.stream.clone());
        let samples: Vec<_> = source.by_ref().take(count).collect();
        assert_eq!(
            samples.len(),
            count,
            "raw test callback could not drain queued PCM"
        );
        samples
    }

    /// An in-process consumer of the production callback/resampler, never an OS device.
    #[cfg(test)]
    pub(super) fn test_device(&self) -> TestDevice {
        self.shared
            .control
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .ready = true;
        TestDevice {
            samples: Samples::new(self.shared.stream.clone(), self.shared.stream.rate),
            channels: usize::from(self.shared.stream.channels.get()),
        }
    }

    #[cfg(test)]
    pub(super) fn test_queue_usage(&self) -> (usize, usize) {
        let queue = self.shared.stream.queue.lock().unwrap();
        (
            queue.packets.len() + usize::from(queue.current.is_some()),
            self.shared.stream.retained_bytes.load(Ordering::Acquire),
        )
    }

    #[cfg(test)]
    pub(super) fn test_queue_limits() -> (usize, usize) {
        (MAX_QUEUE_CHUNKS, MAX_QUEUE_BYTES)
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_identity(&self) -> usize {
        Arc::as_ptr(&self.shared.stream) as usize
    }

    #[cfg(any(test, feature = "smoke-test"))]
    pub(super) fn smoke_release_probe(&self) -> Box<dyn Fn() -> bool> {
        let stream = Arc::downgrade(&self.shared.stream);
        Box::new(move || stream.strong_count() == 0)
    }

    /// Native acceptance counters under the same lock as queue publication and
    /// consumption. Includes the partially consumed current packet's capacity.
    #[cfg(any(test, feature = "smoke-test"))]
    pub(super) fn smoke_queue_usage(&self) -> (usize, usize, usize, usize) {
        let queue = self
            .shared
            .stream
            .queue
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        (
            self.shared.stream.retained_bytes.load(Ordering::Acquire),
            queue.packets.len() + usize::from(queue.current.is_some()),
            MAX_QUEUE_BYTES,
            MAX_QUEUE_CHUNKS,
        )
    }

    pub fn status(&self) -> Status {
        let stream = &self.shared.stream;
        let state = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let finished = stream.finished.load(Ordering::Acquire);
        let starved = stream.starved.load(Ordering::Acquire);
        let emitted = stream.emitted_frame.load(Ordering::Acquire);
        Status {
            seconds: emitted as f64 / f64::from(stream.rate.get()),
            ready: state.ready,
            playing: stream.audible.load(Ordering::Acquire) && !finished,
            finished,
            starved,
            pending_seconds: stream.pending_frames.load(Ordering::Acquire) as f64
                / f64::from(stream.rate.get()),
            underruns: stream.underruns.load(Ordering::Acquire),
            error: state.error.clone(),
        }
    }
}

impl Drop for VideoOutput {
    fn drop(&mut self) {
        self.shared.stream.revoke();
        let mut state = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.ready = false;
        state.stopped = true;
        self.shared.wake.notify_one();
    }
}

/// Only this source accesses the queue. A complete input frame is copied under
/// try_lock, leaving no partially consumed packet owned by a device callback.
struct QueueSamples {
    stream: Arc<Stream>,
    frame: [f32; 2],
    channel: usize,
    first_frame: Option<u64>,
    read_through: u64,
    exhausted: Exhausted,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exhausted {
    Contended,
    Empty,
    Eof,
}

impl QueueSamples {
    fn new(stream: Arc<Stream>) -> Self {
        Self {
            stream,
            frame: [0.; 2],
            channel: 0,
            first_frame: None,
            read_through: 0,
            exhausted: Exhausted::Contended,
        }
    }

    fn read_frames(&mut self, mut count: u64, capture: bool) -> bool {
        self.frame = [0.; 2];
        // Publication holds this lock only while moving one bounded packet
        // into the queue. A callback that observes that short critical
        // section must not turn valid PCM into a silent frame; otherwise the
        // next successful read resumes at the same source frame and leaves a
        // one-frame hole in the output. Keep the callback non-blocking by
        // bounding the retry window, then report genuine contention as before.
        let mut retry_until = None;
        let mut queue = loop {
            match self.stream.queue.try_lock() {
                Ok(queue) => break queue,
                Err(TryLockError::Poisoned(error)) => break error.into_inner(),
                Err(TryLockError::WouldBlock) => {
                    if self.stream.end.load(Ordering::Acquire)
                        && self.stream.pending_frames.load(Ordering::Acquire) == 0
                    {
                        self.exhausted = Exhausted::Eof;
                        return false;
                    }
                    let deadline = retry_until
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(2));
                    if Instant::now() >= *deadline {
                        self.exhausted = Exhausted::Contended;
                        return false;
                    }
                    std::thread::yield_now();
                }
            }
        };
        let channels = usize::from(self.stream.channels.get());
        while count > 0 {
            if self.stream.cancelled.load(Ordering::Acquire) {
                return false;
            }
            if self.stream.end.load(Ordering::Acquire)
                && queue.current.is_none()
                && queue.packets.is_empty()
            {
                self.exhausted = Exhausted::Eof;
                return false;
            }
            if !queue.awaiting_refill && queue.current.is_none() {
                queue.current = queue.packets.pop_front();
            }
            if queue.awaiting_refill || queue.current.is_none() {
                queue.awaiting_refill = true;
                self.exhausted = Exhausted::Empty;
                return false;
            }
            let packet = queue.current.as_mut().expect("checked above");
            let start = packet
                .start_frame
                .saturating_add((packet.position / channels) as u64);
            if self.first_frame.is_some() && start != self.read_through {
                queue.awaiting_refill = true;
                self.exhausted = Exhausted::Empty;
                return false;
            }
            self.first_frame.get_or_insert(start);
            let available = (packet.samples.len() - packet.position) / channels;
            let frames = count.min(available as u64) as usize;
            if capture {
                self.frame[..channels]
                    .copy_from_slice(&packet.samples[packet.position..packet.position + channels]);
            }
            packet.position += frames * channels;
            self.read_through = start.saturating_add(frames as u64);
            self.stream
                .pending_frames
                .fetch_sub(frames as u64, Ordering::AcqRel);
            #[cfg(test)]
            self.stream
                .consumed_frames
                .fetch_add(frames as u64, Ordering::AcqRel);
            if packet.position == packet.samples.len() {
                let bytes = packet.samples.capacity() * size_of::<f32>();
                self.stream
                    .retained_bytes
                    .fetch_sub(bytes, Ordering::AcqRel);
                queue.current = None;
            }
            count -= frames as u64;
        }
        true
    }
}

impl Iterator for QueueSamples {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.stream.cancelled.load(Ordering::Acquire) {
            return None;
        }
        if self.channel == 0 && !self.read_frames(1, true) {
            return None;
        }
        let sample = self.frame[self.channel];
        self.channel = (self.channel + 1) % usize::from(self.stream.channels.get());
        Some(sample)
    }

    fn nth(&mut self, mut n: usize) -> Option<f32> {
        // Finish any partially read interleaved frame before bulk skipping.
        while self.channel != 0 && n > 0 {
            self.next()?;
            n -= 1;
        }
        let channels = usize::from(self.stream.channels.get());
        let frames = n / channels;
        if frames > 0 && !self.read_frames(frames as u64, false) {
            return None;
        }
        for _ in 0..n % channels {
            self.next()?;
        }
        self.next()
    }
}

impl Source for QueueSamples {
    fn current_span_len(&self) -> Option<usize> {
        None
    }
    fn channels(&self) -> NonZero<u16> {
        self.stream.channels
    }
    fn sample_rate(&self) -> NonZero<u32> {
        self.stream.rate
    }
    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Pause is sampled at output-frame boundaries, outside interpolation. A pause
/// between stereo channels completes that output frame. A paused silent frame
/// also completes before resume, keeping every sample in its original channel.
struct Samples {
    stream: Arc<Stream>,
    source: DeviceRateSource<QueueSamples>,
    channel: usize,
    silent_frame: bool,
    ended: bool,
}

impl Samples {
    fn new(stream: Arc<Stream>, output_rate: NonZero<u32>) -> Self {
        let alive = stream.clone();
        let source = DeviceRateSource::new(QueueSamples::new(stream.clone()), output_rate)
            .with_alive(move || !alive.cancelled.load(Ordering::Acquire));
        Self {
            stream,
            source,
            channel: 0,
            silent_frame: false,
            ended: false,
        }
    }
}

impl Iterator for Samples {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.ended || self.stream.cancelled.load(Ordering::Acquire) {
            return None;
        }
        if self.channel == 0 {
            self.silent_frame = !self.stream.audible.load(Ordering::Acquire);
        }
        let sample = if self.silent_frame {
            0.
        } else if let Some(sample) = self.source.next() {
            sample
        } else {
            if self.stream.cancelled.load(Ordering::Acquire) {
                return None;
            }
            let elapsed = self.source.input_frames();
            let input = self.source.inner_mut();
            if let Some(start) = input.first_frame {
                // Downsampling can consume skipped input during the final
                // unsuccessful read, within the last completed output frame.
                self.stream.emitted_frame.fetch_max(
                    start.saturating_add(elapsed).min(input.read_through),
                    Ordering::AcqRel,
                );
            }
            match input.exhausted {
                Exhausted::Eof => {
                    // The adapter has emitted its complete interpolation tail.
                    self.ended = true;
                    self.stream.finished.store(true, Ordering::Release);
                    self.stream.audible.store(false, Ordering::Release);
                    return None;
                }
                Exhausted::Empty => self.stream.starved.store(true, Ordering::Release),
                Exhausted::Contended => {}
            }
            // Count the silent device frame once, independently of its channel
            // count or how many input frames the resampler attempted to skip.
            self.stream.underruns.fetch_add(1, Ordering::Relaxed);
            input.first_frame = None;
            self.source.reset();
            self.silent_frame = true;
            0.
        };
        if self.stream.cancelled.load(Ordering::Acquire) {
            return None;
        }
        self.channel = (self.channel + 1) % usize::from(self.stream.channels.get());
        if self.channel == 0 && !self.silent_frame {
            let elapsed = self.source.input_frames();
            let input = self.source.inner_mut();
            if let Some(start) = input.first_frame {
                self.stream.emitted_frame.fetch_max(
                    start.saturating_add(elapsed).min(input.read_through),
                    Ordering::AcqRel,
                );
                self.stream.starved.store(false, Ordering::Release);
            }
        }
        Some(sample)
    }
}

impl Source for Samples {
    fn current_span_len(&self) -> Option<usize> {
        self.ended.then_some(0)
    }
    fn channels(&self) -> NonZero<u16> {
        self.stream.channels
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
    errors: std::sync::mpsc::Receiver<rodio::cpal::StreamError>,
    retry: u64,
}

fn open(stream: Arc<Stream>, retry: u64) -> Result<Output> {
    let (send, errors) = std::sync::mpsc::sync_channel(1);
    let mut device = DeviceSinkBuilder::from_default_device()?
        .with_error_callback(move |error| {
            let _ = send.try_send(error);
        })
        .open_sink_or_fallback()?;
    device.log_on_drop(false);
    let player = Player::connect_new(device.mixer());
    player.pause();
    player.append(Samples::new(stream, device.config().sample_rate()));
    Ok(Output {
        _device: device,
        player,
        errors,
        retry,
    })
}

fn record_device_failure(shared: &Shared, generation: u64, error: impl std::fmt::Display) {
    let mut state = shared
        .control
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    state.ready = false;
    if state.retry == generation && !state.stopped {
        state.error = Some(error.to_string());
        shared.stream.audible.store(false, Ordering::Release);
    }
}

struct ActorExit {
    shared: Arc<Shared>,
    ctx: egui::Context,
}

impl Drop for ActorExit {
    fn drop(&mut self) {
        self.shared.stream.revoke();
        let mut state = self
            .shared
            .control
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        state.ready = false;
        if !state.stopped && state.error.is_none() {
            state.error = Some(tr!(media.movie_audio_output_worker_exited).into());
        }
        state.stopped = true;
        self.ctx.request_repaint();
    }
}

fn output_loop(shared: Arc<Shared>, ctx: egui::Context) {
    let _exit = ActorExit {
        shared: shared.clone(),
        ctx: ctx.clone(),
    };
    let mut output: Option<Output> = None;
    let mut attempted = None;
    loop {
        let (retry, volume) = {
            let state = shared
                .control
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if state.stopped {
                break;
            }
            let (state, _) = shared
                .wake
                .wait_timeout(state, Duration::from_millis(20))
                .unwrap_or_else(|error| error.into_inner());
            if state.stopped {
                break;
            }
            (state.retry, state.volume)
        };
        if let Some((generation, error)) = output
            .as_ref()
            .and_then(|out| out.errors.try_recv().ok().map(|error| (out.retry, error)))
        {
            output = None;
            record_device_failure(&shared, generation, error);
            ctx.request_repaint();
        }
        if output.is_none()
            && shared.stream.end.load(Ordering::Acquire)
            && shared.stream.pending_frames.load(Ordering::Acquire) == 0
        {
            shared.stream.finished.store(true, Ordering::Release);
            shared.stream.audible.store(false, Ordering::Release);
        }
        if output.is_none()
            && shared.stream.audible.load(Ordering::Acquire)
            && attempted != Some(retry)
        {
            attempted = Some(retry);
            let result = open(shared.stream.clone(), retry);
            let mut state = shared
                .control
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            if state.stopped || state.retry != retry {
                continue;
            }
            match result {
                Ok(opened) => {
                    state.ready = true;
                    state.error = None;
                    output = Some(opened);
                }
                Err(error) => {
                    state.ready = false;
                    state.error = Some(format!("{error:#}"));
                    shared.stream.audible.store(false, Ordering::Release);
                }
            }
            ctx.request_repaint();
        }
        if let Some(out) = &mut output {
            // Acknowledge Play after draining errors from the older generation.
            out.retry = retry;
            attempted = Some(retry);
            out.player.set_volume(volume);
            if shared.stream.audible.load(Ordering::Acquire)
                && !shared.stream.finished.load(Ordering::Acquire)
            {
                out.player.play();
            } else {
                out.player.pause();
            }
        }
    }
}

#[cfg(test)]
#[path = "video_output_tests.rs"]
mod tests;

#[cfg(test)]
pub(super) struct TestDevice {
    samples: Samples,
    channels: usize,
}

#[cfg(test)]
impl TestDevice {
    pub(super) fn consume_frames(&mut self, frames: usize) -> Vec<f32> {
        self.samples.by_ref().take(frames * self.channels).collect()
    }
}
