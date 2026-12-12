use super::*;
use rodio::{buffer::SamplesBuffer, source::UniformSourceIterator};

pub(super) fn track(rate: u32, channels: u16, samples: &[f32]) -> Arc<Track> {
    Arc::new(Track {
        pcm: Arc::new(Pcm {
            samples: Arc::from(samples),
            rate: NonZero::new(rate).unwrap(),
            channels: NonZero::new(channels).unwrap(),
        }),
        cursor: Arc::new(Cursor::new(true)),
    })
}

fn playback(track: Arc<Track>, retry: u64) -> Playback {
    Playback {
        shared: Arc::new(Shared {
            state: Mutex::new(State {
                track: Some(track),
                retry,
                ready: true,
                ..State::default()
            }),
            wake: Condvar::new(),
        }),
        worker: None,
    }
}

#[test]
fn callback_pauses_seeks_and_cancels_without_retaining_old_pcm() {
    let track = track(2, 2, &[0.25, -0.5, 0.75, -1.]);
    let weak = Arc::downgrade(&track.pcm.samples);
    let mut source = Samples::new(&track, NonZero::new(2).unwrap());
    assert_eq!(source.next(), Some(0.25));
    track.cursor.audible.store(false, Ordering::Release);
    assert_eq!(source.next(), Some(0.));
    assert_eq!(track.cursor.sample(), 2);
    track.cursor.seek(2);
    track.cursor.audible.store(true, Ordering::Release);
    assert_eq!(source.next(), Some(0.75));
    assert_eq!(source.next(), Some(-1.));
    assert_eq!(source.next(), Some(0.));
    assert_eq!(track.cursor.sample(), 4);
    track.cursor.cancelled.store(true, Ordering::Release);
    assert_eq!(source.next(), None);
    drop(source);
    drop(track);
    assert!(weak.upgrade().is_none());
}

#[test]
fn same_position_seek_between_channels_survives_commit_and_resets_phase() {
    let track = track(2, 2, &[1., 2., 3., 4., 5., 6.]);
    let playback = playback(track.clone(), 0);
    let mut source = Samples::new(&track, NonZero::new(4).unwrap());
    assert_eq!(source.next(), Some(1.));
    assert_eq!(track.cursor.sample(), 0);
    playback.seek(0.);
    assert_eq!(source.next(), Some(2.));
    assert_eq!(source.next(), Some(1.));
    assert_eq!(source.next(), Some(2.));
    assert_eq!(source.next(), Some(2.));
    assert_eq!(source.next(), Some(3.));
    assert_eq!(track.cursor.sample(), 2);
    playback.seek(0.);
    assert_eq!(source.next(), Some(1.));
    assert_eq!(source.next(), Some(2.));
}

#[test]
fn callback_lock_contention_emits_a_complete_silent_frame_then_recovers() {
    let track = track(2, 2, &[1., 2., 3., 4.]);
    let mut source = Samples::new(&track, NonZero::new(2).unwrap());
    let guard = track.cursor.position.lock().unwrap();
    // Holding this lock in the calling thread also proves next never waits on it.
    assert_eq!(source.next(), Some(0.));
    drop(guard);
    assert_eq!(source.next(), Some(0.));
    assert_eq!(track.cursor.sample(), 0);
    assert_eq!(source.next(), Some(1.));
    assert_eq!(source.next(), Some(2.));
    assert_eq!(track.cursor.sample(), 2);
}

#[test]
fn deferred_frame_publication_commits_once_and_seek_supersedes_it() {
    for seek in [false, true] {
        let track = track(2, 2, &[1., 2., 3., 4., 5., 6.]);
        let mut source = Samples::new(&track, NonZero::new(2).unwrap());
        assert_eq!(source.next(), Some(1.));
        let guard = track.cursor.position.lock().unwrap();
        assert_eq!(source.next(), Some(2.));
        assert_eq!(guard.sample, 0);
        assert!(source.pending.is_some());
        drop(guard);
        if seek {
            track.cursor.seek(4);
        }
        let expected = if seek { [5., 6.] } else { [3., 4.] };
        assert_eq!(source.next(), Some(expected[0]));
        assert_eq!(source.next(), Some(expected[1]));
        assert_eq!(track.cursor.sample(), if seek { 6 } else { 4 });
        assert!(source.pending.is_none());
    }
}

#[test]
fn resampled_public_playhead_excludes_lookahead_and_replay_resets_eof() {
    let track = track(2, 1, &[1., 3.]);
    let playback = playback(track.clone(), 0);
    let mut source = Samples::new(&track, NonZero::new(4).unwrap());
    for (sample, position) in [(1., 0), (2., 1), (3., 1), (3., 2), (0., 2)] {
        assert_eq!(source.next(), Some(sample));
        assert_eq!(track.cursor.sample(), position);
    }
    assert!(!playback.status().playing);
    playback.seek(f64::NAN);
    assert_eq!(track.cursor.sample(), 2);
    playback.play(true);
    assert_eq!(source.next(), Some(1.));
    assert_eq!(source.next(), Some(2.));
    playback.seek(f64::INFINITY);
    assert_eq!(track.cursor.sample(), 1);
    playback.seek(-10.);
    assert_eq!(source.next(), Some(1.));
}

#[test]
fn unusual_rate_stays_correct_past_u32_products_in_rodio_mixer_adapter() {
    let input_frames = 100_010_u64;
    let pcm: Vec<f32> = (0..input_frames)
        .flat_map(|frame| {
            let value = (frame % 127) as f32 / 128.;
            [value, -value]
        })
        .collect();
    let track = track(96_001, 2, &pcm);
    let rate = NonZero::new(48_000).unwrap();
    let source = Samples::new(&track, rate);
    assert_eq!(source.sample_rate(), rate);
    let mut mixed = UniformSourceIterator::new(source, NonZero::new(2).unwrap(), rate);
    for output_frame in 0..50_000_u64 {
        let numerator = output_frame * 96_001;
        let frame = numerator / 48_000;
        let fraction = (numerator % 48_000) as f64 / 48_000.;
        let first = (frame % 127) as f64 / 128.;
        let next = ((frame + 1) % 127) as f64 / 128.;
        let expected = (first + (next - first) * fraction) as f32;
        assert_eq!(
            mixed.next(),
            Some(expected),
            "left output frame {output_frame}"
        );
        assert_eq!(
            mixed.next(),
            Some(-expected),
            "right output frame {output_frame}"
        );
    }
    assert_eq!(
        track.cursor.sample(),
        (50_000_u64 * 96_001 / 48_000 * 2) as usize
    );
}

#[test]
fn generic_resampler_upsamples_stereo_holds_final_frame_and_ends() {
    let input = SamplesBuffer::new(
        NonZero::new(2).unwrap(),
        NonZero::new(2).unwrap(),
        vec![1., -1., 3., -3.],
    );
    let mut source = DeviceRateSource::new(input, NonZero::new(4).unwrap());
    assert_eq!(
        source.by_ref().collect::<Vec<_>>(),
        vec![1., -1., 2., -2., 3., -3., 3., -3.]
    );
    assert_eq!(source.next(), None);
    assert_eq!(source.current_span_len(), Some(0));
    source.try_seek(Duration::ZERO).unwrap();
    assert_eq!(source.input_frames(), 0);
    assert_eq!(source.next(), Some(1.));
}

#[test]
fn generic_resampler_accepts_extreme_nonzero_rates_without_overflow() {
    for (input_rate, output_rate) in [(u32::MAX, 1), (1, u32::MAX)] {
        let input = SamplesBuffer::new(
            NonZero::new(1).unwrap(),
            NonZero::new(input_rate).unwrap(),
            vec![0.25, 0.75],
        );
        let mut source = DeviceRateSource::new(input, NonZero::new(output_rate).unwrap());
        assert_eq!(source.next(), Some(0.25));
        if output_rate == 1 {
            assert_eq!(source.next(), None);
        } else {
            for _ in 0..128 {
                assert!(source.next().unwrap().is_finite());
            }
        }
    }
}

#[test]
fn generic_resampler_cancel_discards_cached_stereo_samples_immediately() {
    let alive = Arc::new(AtomicBool::new(true));
    let cancelled = alive.clone();
    let input = SamplesBuffer::new(
        NonZero::new(2).unwrap(),
        NonZero::new(1).unwrap(),
        vec![1., 2., 3., 4.],
    );
    let mut source = DeviceRateSource::new(input, NonZero::new(48_000).unwrap())
        .with_alive(move || cancelled.load(Ordering::Acquire));
    assert_eq!(source.next(), Some(1.));
    alive.store(false, Ordering::Release);
    assert_eq!(source.next(), None);
    assert_eq!(source.current_span_len(), Some(0));
}

#[test]
fn generic_resampler_cancel_interrupts_large_downsampling_skip() {
    use std::sync::atomic::AtomicUsize;
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let input = SamplesBuffer::new(
        NonZero::new(1).unwrap(),
        NonZero::new(u32::MAX).unwrap(),
        vec![1.; 4096],
    );
    let mut source = DeviceRateSource::new(input, NonZero::new(1).unwrap())
        .with_alive(move || observed.fetch_add(1, Ordering::Relaxed) < 5);
    assert_eq!(source.next(), Some(1.));
    assert_eq!(source.next(), None);
    assert_eq!(calls.load(Ordering::Relaxed), 6);
}

#[test]
fn output_error_generation_preserves_new_play_and_allows_retry() {
    let track = track(2, 1, &[1., 2.]);
    let playback = playback(track.clone(), 1);
    playback.play(true);
    {
        let mut state = playback.shared.state.lock().unwrap();
        assert_eq!(state.retry, 2);
        record_device_failure(&mut state, &track, 1, "old device disconnected");
        assert!(!state.ready);
        assert!(state.error.is_none());
        assert!(track.cursor.audible.load(Ordering::Acquire));
        assert_ne!(state.retry, 1);
        record_device_failure(&mut state, &track, 2, "current device disconnected");
        assert!(!track.cursor.audible.load(Ordering::Acquire));
        assert_eq!(state.error.as_deref(), Some("current device disconnected"));
    }
    playback.play(true);
    let state = playback.shared.state.lock().unwrap();
    assert_eq!(state.retry, 3);
    assert!(state.error.is_none());
    assert!(track.cursor.audible.load(Ordering::Acquire));
}

#[test]
fn replaced_track_ignores_previous_output_error() {
    let old = track(2, 1, &[1.]);
    let current = track(2, 1, &[2.]);
    let mut state = State {
        track: Some(current.clone()),
        retry: 1,
        ready: true,
        error: Some("current status".into()),
        ..State::default()
    };
    record_device_failure(&mut state, &old, 1, "old error");
    assert!(state.ready);
    assert_eq!(state.error.as_deref(), Some("current status"));
    assert!(current.cursor.audible.load(Ordering::Acquire));
}

#[test]
fn clear_cancels_sources_and_releases_pcm_while_callback_survives() {
    let track = track(2, 1, &[1., 2.]);
    let weak = Arc::downgrade(&track.pcm.samples);
    let playback = playback(track.clone(), 0);
    let mut source = Samples::new(&track, NonZero::new(4).unwrap());
    assert_eq!(source.next(), Some(1.));
    drop(track);
    playback.clear();
    assert!(weak.upgrade().is_none());
    assert_eq!(source.next(), None);
    assert!(!playback.status().ready);
}

#[test]
fn dropping_playback_joins_output_actor_before_releasing_owner() {
    let playback = Playback::new(egui::Context::default()).unwrap();
    let shared = Arc::clone(&playback.shared);
    let weak = Arc::downgrade(&shared);
    drop(playback);
    assert!(shared.state.lock().unwrap().stopped);
    assert_eq!(
        Arc::strong_count(&shared),
        1,
        "worker still owns audio state"
    );
    drop(shared);
    assert!(
        weak.upgrade().is_none(),
        "audio actor state leaked after Drop"
    );
}
