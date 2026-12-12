//! Fixed-layout source conversion before rodio's device-rate mixer.
use rodio::Source;
use std::{num::NonZero, time::Duration};

/// Linear interpolation with a bounded u64 fractional phase. The input must
/// retain its sample rate and channel count for the lifetime of this adapter.
/// Supply `with_alive` for immediate cancellation of cached input frames.
pub(crate) struct DeviceRateSource<I: Source> {
    inner: I,
    output_rate: NonZero<u32>,
    input_rate: NonZero<u32>,
    channels: NonZero<u16>,
    current: Vec<f32>,
    following: Vec<f32>,
    current_valid: bool,
    following_valid: bool,
    input_ended: bool,
    ended: bool,
    channel: usize,
    phase: u64,
    advance: u64,
    input_frames: u64,
    alive: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl<I: Source> DeviceRateSource<I> {
    pub(crate) fn new(inner: I, output_rate: NonZero<u32>) -> Self {
        let channels = inner.channels();
        let input_rate = inner.sample_rate();
        Self {
            inner,
            output_rate,
            input_rate,
            channels,
            current: vec![0.; usize::from(channels.get())],
            following: vec![0.; usize::from(channels.get())],
            current_valid: false,
            following_valid: false,
            input_ended: false,
            ended: false,
            channel: 0,
            phase: 0,
            advance: 0,
            input_frames: 0,
            alive: None,
        }
    }

    /// Checked before every output sample and around input traversal. False
    /// permanently ends this generation, even with buffered interpolation data.
    /// The underlying next/nth operations must themselves be nonblocking.
    pub(crate) fn with_alive(mut self, alive: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        self.alive = Some(Box::new(alive));
        self
    }

    /// After changing the input position, call `reset` before reading again.
    pub(crate) fn inner_mut(&mut self) -> &mut I {
        &mut self.inner
    }

    /// Start a new frame-aligned generation after seeking the underlying source.
    /// This also resets the input-frame progress counter.
    pub(crate) fn reset(&mut self) {
        self.current_valid = false;
        self.following_valid = false;
        self.input_ended = false;
        self.ended = false;
        self.channel = 0;
        self.phase = 0;
        self.advance = 0;
        self.input_frames = 0;
    }

    /// Whole input frames elapsed at completed output-frame boundaries.
    pub(crate) fn input_frames(&self) -> u64 {
        self.input_frames
    }

    fn is_alive(&self) -> bool {
        self.alive.as_ref().is_none_or(|alive| alive())
    }

    fn read_frame(&mut self, following: bool) -> bool {
        for channel in 0..usize::from(self.channels.get()) {
            if !self.is_alive() {
                self.ended = true;
                return false;
            }
            let Some(sample) = self.inner.next() else {
                self.input_ended = true;
                return false;
            };
            if following {
                self.following[channel] = sample;
            } else {
                self.current[channel] = sample;
            }
        }
        true
    }

    fn skip_frames(&mut self, mut frames: u64) -> bool {
        let channels = usize::from(self.channels.get());
        // Source-side nth can skip PCM or an underrun in constant time. Keep
        // the multiplication representable on both 32- and 64-bit platforms.
        while frames > 0 {
            if !self.is_alive() {
                self.ended = true;
                return false;
            }
            let count = frames.min((usize::MAX / channels) as u64) as usize;
            if self.inner.nth(count * channels - 1).is_none() {
                self.input_ended = true;
                return false;
            }
            frames -= count as u64;
        }
        if !self.is_alive() {
            self.ended = true;
            return false;
        }
        true
    }

    fn prepare_frame(&mut self) -> bool {
        if !self.current_valid {
            self.current_valid = self.read_frame(false);
        }
        if self.current_valid && self.advance > 0 {
            if self.following_valid {
                std::mem::swap(&mut self.current, &mut self.following);
                self.following_valid = false;
                self.advance -= 1;
            }
            if self.advance > 0 {
                self.current_valid = !self.input_ended
                    && self.skip_frames(self.advance - 1)
                    && self.read_frame(false);
                self.advance = 0;
            }
        }
        if !self.current_valid {
            self.ended = true;
            return false;
        }
        if !self.following_valid && !self.input_ended {
            self.following_valid = self.read_frame(true);
        }
        !self.ended
    }
}

impl<I: Source> Iterator for DeviceRateSource<I> {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.ended || !self.is_alive() {
            self.ended = true;
            return None;
        }
        // Avoid prefetching at equal rates. The mixer receives the actual
        // device rate, so its own sample-rate converter is a passthrough.
        if self.input_rate == self.output_rate {
            let Some(sample) = self.inner.next() else {
                self.ended = true;
                return None;
            };
            if !self.is_alive() {
                self.ended = true;
                return None;
            }
            self.channel += 1;
            if self.channel == usize::from(self.channels.get()) {
                self.channel = 0;
                self.input_frames = self.input_frames.saturating_add(1);
            }
            return Some(sample);
        }
        if self.channel == 0 && !self.prepare_frame() {
            return None;
        }
        // Cancellation can arrive while input frames are being fetched.
        if !self.is_alive() {
            self.ended = true;
            return None;
        }
        let first = f64::from(self.current[self.channel]);
        let following = if self.following_valid {
            f64::from(self.following[self.channel])
        } else {
            first
        };
        let fraction = self.phase as f64 / f64::from(self.output_rate.get());
        let sample = (first + (following - first) * fraction) as f32;
        self.channel += 1;
        if self.channel == usize::from(self.channels.get()) {
            self.channel = 0;
            // phase < output_rate, so this sum fits u64 for every nonzero u32 rate.
            let advance = self.phase + u64::from(self.input_rate.get());
            let output_rate = u64::from(self.output_rate.get());
            self.advance = advance / output_rate;
            self.phase = advance % output_rate;
            self.input_frames = self.input_frames.saturating_add(self.advance);
        }
        Some(sample)
    }
}

impl<I: Source> Source for DeviceRateSource<I> {
    fn current_span_len(&self) -> Option<usize> {
        self.ended.then_some(0)
    }

    fn channels(&self) -> NonZero<u16> {
        self.channels
    }

    fn sample_rate(&self) -> NonZero<u32> {
        self.output_rate
    }

    fn total_duration(&self) -> Option<Duration> {
        self.inner.total_duration()
    }

    fn try_seek(&mut self, position: Duration) -> Result<(), rodio::source::SeekError> {
        self.inner.try_seek(position)?;
        self.reset();
        Ok(())
    }
}
