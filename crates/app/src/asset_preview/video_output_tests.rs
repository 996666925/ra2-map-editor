use super::*;

fn output(rate: u32, channels: u16) -> VideoOutput {
    VideoOutput {
        shared: Arc::new(Shared {
            stream: Arc::new(Stream {
                queue: Mutex::new(Queue {
                    packets: VecDeque::with_capacity(MAX_QUEUE_CHUNKS),
                    current: None,
                    append_frame: 10,
                    awaiting_refill: false,
                }),
                rate: NonZero::new(rate).unwrap(),
                channels: NonZero::new(channels).unwrap(),
                emitted_frame: AtomicU64::new(10),
                starved: AtomicBool::new(false),
                retained_bytes: AtomicUsize::new(0),
                pending_frames: AtomicU64::new(0),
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
        }),
    }
}

fn enqueue(output: &VideoOutput, values: &[f32]) {
    assert!(output.try_push(&mut values.to_vec()).unwrap());
}

fn source(output: &VideoOutput, rate: u32) -> Samples {
    Samples::new(output.shared.stream.clone(), NonZero::new(rate).unwrap())
}

#[test]
fn queue_budget_counts_vector_capacity_and_preserves_rejected_packets() {
    let output = output(2, 2);
    let mut oversized = Vec::with_capacity(MAX_QUEUE_BYTES / size_of::<f32>() + 1);
    oversized.extend_from_slice(&[1., 2.]);
    assert!(output.try_push(&mut oversized).is_err());
    assert_eq!(oversized.len(), 2);

    let mut full = Vec::with_capacity(MAX_QUEUE_BYTES / size_of::<f32>());
    full.extend_from_slice(&[1., 2.]);
    assert!(output.try_push(&mut full).unwrap());
    assert!(full.is_empty());
    let mut rejected = vec![3., 4.];
    let capacity = rejected.capacity();
    let pointer = rejected.as_ptr();
    assert!(!output.try_push(&mut rejected).unwrap());
    assert_eq!(rejected, [3., 4.]);
    assert_eq!(rejected.capacity(), capacity);
    assert_eq!(rejected.as_ptr(), pointer);
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        MAX_QUEUE_BYTES
    );
    output.play(true);
    let mut samples = source(&output, 2);
    assert_eq!(samples.next(), Some(1.));
    assert_eq!(samples.next(), Some(2.));
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        0
    );
    assert!(output.try_push(&mut rejected).unwrap());
}

#[test]
fn packet_limit_includes_the_current_unread_packet() {
    let output = output(2, 2);
    enqueue(&output, &[1., 2., 3., 4.]);
    for _ in 1..MAX_QUEUE_CHUNKS {
        enqueue(&output, &[5., 6.]);
    }
    output.play(true);
    let mut samples = source(&output, 2);
    assert_eq!(samples.next(), Some(1.));
    assert_eq!(samples.next(), Some(2.));
    let mut packet = vec![7., 8.];
    assert!(!output.try_push(&mut packet).unwrap());
    assert_eq!(samples.next(), Some(3.));
    assert_eq!(samples.next(), Some(4.));
    assert!(output.try_push(&mut packet).unwrap());
}

#[test]
fn pause_and_resume_between_channels_preserve_output_frame_alignment() {
    for rate in [2, 4] {
        let output = output(2, 2);
        enqueue(&output, &[1., 2., 3., 4., 5., 6.]);
        output.play(true);
        let mut samples = source(&output, rate);
        assert_eq!(samples.next(), Some(1.));
        output.play(false);
        assert_eq!(samples.next(), Some(2.));
        assert_eq!(samples.next(), Some(0.));
        output.play(true);
        assert_eq!(samples.next(), Some(0.));
        let expected = if rate == 2 { [3., 4.] } else { [2., 3.] };
        assert_eq!(samples.next(), Some(expected[0]));
        assert_eq!(samples.next(), Some(expected[1]));
    }
}

#[test]
fn queue_contention_is_nonblocking_and_emits_complete_silent_frames() {
    let output = output(2, 2);
    enqueue(&output, &[1., 2.]);
    output.play(true);
    let mut samples = source(&output, 2);
    let guard = output.shared.stream.queue.lock().unwrap();
    assert_eq!(samples.next(), Some(0.));
    drop(guard);
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(
        output.shared.stream.pending_frames.load(Ordering::Acquire),
        1
    );
    assert_eq!(samples.next(), Some(1.));
    assert_eq!(samples.next(), Some(2.));
    assert_eq!(output.status().underruns, 1);
}

#[test]
fn underrun_recovers_when_a_later_packet_arrives_without_marking_eof() {
    let output = output(2, 2);
    output.play(true);
    let mut samples = source(&output, 2);
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(samples.next(), Some(0.));
    assert!(!output.status().finished);
    assert!(output.status().starved);
    enqueue(&output, &[3., 4.]);
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(samples.next(), Some(0.));
    output.resume_at(5.);
    assert_eq!(samples.next(), Some(3.));
    assert_eq!(samples.next(), Some(4.));
    assert!(!output.status().finished);
    assert_eq!(output.status().seconds, 5.5);
    assert!(!output.status().starved);
}

#[test]
fn eof_drains_interpolation_before_finishing_and_rejects_later_packets() {
    let output = output(2, 2);
    enqueue(&output, &[1., 2., 3., 4.]);
    output.finish();
    assert!(output.try_push(&mut vec![5., 6.]).is_err());
    output.play(true);
    let mut samples = source(&output, 4);
    for frame in [[1., 2.], [2., 3.], [3., 4.], [3., 4.]] {
        assert!(!output.status().finished);
        assert_eq!(samples.next(), Some(frame[0]));
        assert_eq!(samples.next(), Some(frame[1]));
    }
    assert!(!output.status().finished);
    assert_eq!(samples.next(), None);
    assert!(output.status().finished);
    assert!(!output.status().playing);
    assert_eq!(output.status().pending_seconds, 0.);
    assert_eq!(output.status().seconds, 6.);
    assert_eq!(output.status().underruns, 0);
    output.play(true);
    assert!(!output.status().playing);
}

#[test]
fn empty_eof_ends_without_an_underrun() {
    let output = output(2, 1);
    output.finish();
    output.play(true);
    let mut samples = source(&output, 4);
    assert_eq!(samples.next(), None);
    assert!(output.status().finished);
    assert_eq!(output.status().underruns, 0);
}

#[test]
fn device_source_replacement_retains_the_current_unread_packet() {
    let output = output(2, 2);
    enqueue(&output, &[1., 2., 3., 4., 5., 6.]);
    output.finish();
    output.play(true);
    let mut first = source(&output, 2);
    assert_eq!(first.next(), Some(1.));
    assert_eq!(first.next(), Some(2.));
    let bytes = output.shared.stream.retained_bytes.load(Ordering::Acquire);
    drop(first);
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        bytes
    );
    assert_eq!(
        output.shared.stream.pending_frames.load(Ordering::Acquire),
        2
    );
    let mut second = source(&output, 2);
    assert_eq!(second.next(), Some(3.));
    assert_eq!(second.next(), Some(4.));
    assert_eq!(second.next(), Some(5.));
    assert_eq!(second.next(), Some(6.));
    assert_eq!(second.next(), None);
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        0
    );
    assert_eq!(
        output.shared.stream.pending_frames.load(Ordering::Acquire),
        0
    );
}

#[test]
fn cancellation_discards_queue_and_cached_samples_without_waiting_for_callback_drop() {
    let output = output(2, 2);
    enqueue(&output, &[1., 2., 3., 4., 5., 6.]);
    output.play(true);
    let mut samples = source(&output, 4);
    assert_eq!(samples.next(), Some(1.));
    let stream = output.shared.stream.clone();
    let weak = Arc::downgrade(&stream);
    drop(output);
    assert_eq!(samples.next(), None);
    assert_eq!(stream.retained_bytes.load(Ordering::Acquire), 0);
    assert_eq!(stream.pending_frames.load(Ordering::Acquire), 0);
    assert!(stream.queue.lock().unwrap().current.is_none());
    drop(stream);
    drop(samples);
    assert!(weak.upgrade().is_none());
}

#[test]
fn invalid_packets_do_not_change_queue_accounting() {
    let output = output(2, 2);
    assert!(output.try_push(&mut vec![1.]).is_err());
    assert!(output.try_push(&mut vec![1., f32::NAN]).is_err());
    assert!(output.try_push(&mut vec![f32::INFINITY, 1.]).is_err());
    assert!(output.try_push(&mut Vec::new()).unwrap());
    assert_eq!(
        output.shared.stream.pending_frames.load(Ordering::Acquire),
        0
    );
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        0
    );
}

#[test]
fn old_device_errors_preserve_new_play_and_current_errors_allow_retry() {
    let output = output(2, 2);
    enqueue(&output, &[1., 2.]);
    output.play(true);
    output.play(true);
    record_device_failure(&output.shared, 1, "old device error");
    assert!(output.status().playing);
    assert!(output.status().error.is_none());
    assert_eq!(output.shared.control.lock().unwrap().retry, 2);
    record_device_failure(&output.shared, 2, "current device error");
    assert!(!output.status().playing);
    assert_eq!(
        output.status().error.as_deref(),
        Some("current device error")
    );
    output.play(true);
    assert!(output.status().playing);
    assert!(output.status().error.is_none());
    assert_eq!(output.shared.control.lock().unwrap().retry, 3);
    assert_eq!(
        output.shared.stream.pending_frames.load(Ordering::Acquire),
        1
    );
}

#[test]
fn actor_exit_revokes_queued_audio_and_reports_stopped_instead_of_leaving_ready() {
    let _english = crate::i18n::enter(crate::i18n::Language::English);
    let output = output(2, 2);
    enqueue(&output, &[1., 2., 3., 4.]);
    output.play(true);
    output.shared.control.lock().unwrap().ready = true;
    let exit = ActorExit {
        shared: output.shared.clone(),
        ctx: egui::Context::default(),
    };
    drop(exit);
    assert!(!output.status().ready);
    assert!(!output.status().playing);
    assert_eq!(
        output.status().error.as_deref(),
        Some("Movie audio output worker exited")
    );
    assert!(output.shared.control.lock().unwrap().stopped);
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        0
    );
    assert!(output.try_push(&mut vec![5., 6.]).is_err());
    output.play(true);
    assert!(!output.status().playing);
}

#[test]
fn normal_actor_exit_preserves_the_existing_error() {
    let output = output(2, 1);
    {
        let mut state = output.shared.control.lock().unwrap();
        state.error = Some("device unavailable".into());
        state.stopped = true;
    }
    drop(ActorExit {
        shared: output.shared.clone(),
        ctx: egui::Context::default(),
    });
    assert_eq!(output.status().error.as_deref(), Some("device unavailable"));
}

#[test]
fn video_source_reports_actual_device_rate_for_unusual_input_rate() {
    let output = output(96_001, 2);
    let pcm: Vec<f32> = (0..100_010)
        .flat_map(|frame| {
            let value = (frame % 127) as f32 / 128.;
            [value, -value]
        })
        .collect();
    enqueue(&output, &pcm);
    output.finish();
    output.play(true);
    let source = source(&output, 48_000);
    let rate = NonZero::new(48_000).unwrap();
    assert_eq!(source.sample_rate(), rate);
    let mut mixed =
        rodio::source::UniformSourceIterator::new(source, NonZero::new(2).unwrap(), rate);
    for frame in 0..50_000_u64 {
        let numerator = frame * 96_001;
        let input = numerator / 48_000;
        let fraction = (numerator % 48_000) as f64 / 48_000.;
        let first = (input % 127) as f64 / 128.;
        let next = ((input + 1) % 127) as f64 / 128.;
        let expected = (first + (next - first) * fraction) as f32;
        assert_eq!(mixed.next(), Some(expected));
        assert_eq!(mixed.next(), Some(-expected));
    }
}

#[test]
fn extreme_movie_downsampling_skips_queue_and_underrun_without_frame_loops() {
    let output = output(u32::MAX, 2);
    enqueue(&output, &[1., 2., 3., 4., 5., 6.]);
    output.play(true);
    let mut samples = source(&output, 1);
    assert_eq!(samples.next(), Some(1.));
    assert_eq!(samples.next(), Some(2.));
    assert_eq!(output.status().underruns, 0);
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(
        output.shared.stream.pending_frames.load(Ordering::Acquire),
        0
    );
    assert_eq!(
        output.shared.stream.consumed_frames.load(Ordering::Acquire),
        3
    );
    let status = output.status();
    assert!(status.starved);
    assert!(!status.finished);
    assert_eq!(status.underruns, 1);
    output.finish();
    // An empty EOF still completes while the stream is awaiting refill.
    assert_eq!(samples.next(), None);
    let status = output.status();
    assert!(status.finished);
    assert_eq!(status.underruns, 1);
}

#[test]
fn refill_drops_stale_packets_and_partial_stereo_prefix_on_same_source() {
    let output = output(2, 2);
    output.shared.control.lock().unwrap().ready = true;
    output.play(true);
    let mut samples = source(&output, 2);
    assert_eq!(samples.next(), Some(0.));
    assert!(output.status().starved);
    assert!(output.try_push_at(10, &mut vec![1., 2., 3., 4.]).unwrap());
    assert!(output.try_push_at(12, &mut vec![5., 6., 7., 8.]).unwrap());
    // Cut at frame 13 while a silent stereo frame is still in progress.
    output.resume_at(6.5);
    assert!(output.status().starved);
    assert_eq!(output.status().pending_seconds, 0.5);
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(samples.next(), Some(7.));
    assert!(output.status().starved);
    assert_eq!(samples.next(), Some(8.));
    let status = output.status();
    assert!(status.ready);
    assert!(status.playing);
    assert!(!status.starved);
    assert_eq!(status.seconds, 7.);
    assert_eq!(status.pending_seconds, 0.);
    assert_eq!(output.shared.control.lock().unwrap().retry, 1);
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        0
    );
}

#[test]
fn future_refill_stays_gated_until_due_and_eof_can_drain_after_refill() {
    let output = output(2, 1);
    output.play(true);
    let mut samples = source(&output, 4);
    assert_eq!(samples.next(), Some(0.));
    assert!(output.try_push_at(14, &mut vec![7., 9.]).unwrap());
    output.finish();
    output.resume_at(6.);
    assert_eq!(samples.next(), Some(0.));
    assert!(output.status().starved);
    assert!(!output.status().finished);
    assert_eq!(output.status().pending_seconds, 1.);
    output.resume_at(7.);
    for expected in [7., 8., 9., 9.] {
        assert_eq!(samples.next(), Some(expected));
        assert!(!output.status().finished);
        assert!(!output.status().starved);
    }
    assert_eq!(samples.next(), None);
    assert!(output.status().finished);
    assert_eq!(output.status().seconds, 8.);
}

#[test]
fn temporary_empty_lookahead_drains_last_frame_then_restarts_cleanly() {
    let output = output(2, 1);
    enqueue(&output, &[4.]);
    output.play(true);
    let mut samples = source(&output, 4);
    assert_eq!(samples.next(), Some(4.));
    assert_eq!(output.status().pending_seconds, 0.);
    assert_eq!(output.status().seconds, 5.);
    assert!(!output.status().starved);
    assert!(output.try_push_at(11, &mut vec![9., 11.]).unwrap());
    assert_eq!(samples.next(), Some(4.));
    assert!(!output.status().starved);
    assert_eq!(output.status().seconds, 5.5);
    assert_eq!(samples.next(), Some(0.));
    assert!(output.status().starved);
    output.resume_at(6.);
    assert_eq!(samples.next(), Some(11.));
    assert_eq!(samples.next(), Some(11.));
    assert_eq!(output.status().seconds, 6.5);
}

#[test]
fn eof_when_wall_clock_has_passed_all_refill_pcm_drops_every_stale_frame() {
    let output = output(2, 2);
    output.play(true);
    let mut samples = source(&output, 4);
    assert_eq!(samples.next(), Some(0.));
    assert_eq!(samples.next(), Some(0.));
    assert!(output.try_push_at(10, &mut vec![1., 2., 3., 4.]).unwrap());
    output.finish();
    output.resume_at(6.);
    assert_eq!(output.status().pending_seconds, 0.);
    assert_eq!(
        output.shared.stream.retained_bytes.load(Ordering::Acquire),
        0
    );
    assert_eq!(samples.next(), None);
    assert!(output.status().finished);
    assert_eq!(output.status().seconds, 5.);
}

#[test]
fn smoke_queue_counts_current_packet_capacity_and_output_release_owner() {
    let output = output(2, 1);
    let released = output.smoke_release_probe();
    let mut packet = Vec::with_capacity(1024);
    packet.extend_from_slice(&[1., 2., 3.]);
    assert!(output.try_push(&mut packet).unwrap());
    let mut raw = QueueSamples::new(output.shared.stream.clone());
    assert_eq!(raw.next(), Some(1.));
    assert_eq!(
        output.smoke_queue_usage(),
        (4096, 1, MAX_QUEUE_BYTES, MAX_QUEUE_CHUNKS)
    );
    assert!(!released());
    drop(output);
    assert!(
        !released(),
        "The callback still owns the stream after the UI and control actor release it"
    );
    drop(raw);
    assert!(released());
}
