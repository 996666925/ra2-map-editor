use super::*;
use ra2_map_assets::preview::video::{VideoFormat, VideoLimits};
use std::{
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use vera20k_core::{assets::bink_file::BinkFile, test_fixture};

const TIMEOUT: Duration = Duration::from_secs(10);

fn set_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

// The production BIKk constant-plane branch. Audio comes from the locked core's
// small synthetic oracle, never an installed game or a hardware output device.
fn picture(y: u8) -> Vec<u8> {
    let mut bytes = 0u32.to_le_bytes().to_vec();
    for color in [y, 128, 128] {
        bytes.extend_from_slice(&(1u32 | (u32::from(color) << 1)).to_le_bytes());
    }
    bytes
}

fn synthetic_bink(video: &[Vec<u8>], sound: bool) -> Vec<u8> {
    let source = sound.then(|| {
        let oracle = test_fixture::json("tools/bink_audio_oracle.json");
        test_fixture::unhex(oracle["synthetic"][0]["bik_hex"].as_str().unwrap())
    });
    let parsed = source
        .as_ref()
        .map(|bytes| BinkFile::parse(Arc::from(bytes.as_slice())).unwrap());
    let packet = parsed
        .as_ref()
        .map(|file| file.audio_packets(0).unwrap()[0].bytes.to_vec());
    let tracks = usize::from(sound);
    let mut bytes = vec![0; 48 + 12 * tracks + 4 * video.len()];
    bytes[..4].copy_from_slice(b"BIKk");
    set_u32(&mut bytes, 8, video.len() as u32);
    set_u32(&mut bytes, 20, 16);
    set_u32(&mut bytes, 24, 16);
    set_u32(&mut bytes, 28, 30);
    set_u32(&mut bytes, 32, 1);
    set_u32(&mut bytes, 40, tracks as u32);
    if let Some(source) = &source {
        bytes[52..56].copy_from_slice(&source[48..52]);
    }
    let mut largest = 0;
    for (index, frame) in video.iter().enumerate() {
        let offset = bytes.len();
        set_u32(&mut bytes, 48 + 12 * tracks + 4 * index, offset as u32 | 1);
        if let Some(packet) = &packet {
            bytes.extend_from_slice(&(packet.len() as u32).to_le_bytes());
            bytes.extend_from_slice(packet);
        }
        bytes.extend_from_slice(frame);
        if !bytes.len().is_multiple_of(2) {
            bytes.push(0);
        }
        largest = largest.max(bytes.len() - offset);
    }
    let length = bytes.len();
    set_u32(&mut bytes, 4, length as u32 - 8);
    set_u32(&mut bytes, 12, largest as u32);
    bytes
}

fn movie(frames: usize, sound: bool) -> Vec<u8> {
    let pictures: Vec<_> = (0..frames)
        .map(|index| picture(32 + (index % 160) as u8))
        .collect();
    synthetic_bink(&pictures, sound)
}

fn limits() -> VideoLimits {
    VideoLimits {
        max_step_packets: 1,
        max_packet_pcm_bytes: 5760,
        max_step_pcm_bytes: 5760,
        ..VideoLimits::default()
    }
}

fn open(bytes: Vec<u8>) -> VideoSession {
    VideoSession::open(bytes.into(), VideoFormat::Bink, limits(), &|| false).unwrap()
}

fn service(frames: usize, sound: bool) -> Service {
    Service::new(open(movie(frames, sound)), egui::Context::default()).unwrap()
}

fn decode(
    session: &mut VideoSession,
    job: &Job,
    cancelled: &dyn Fn() -> bool,
) -> Result<VideoStep> {
    session.step(job.target_frame, job.audio_mode, cancelled)
}

fn wait_until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + TIMEOUT;
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for video worker"
        );
        thread::yield_now();
    }
}

fn receive(service: &Service) -> Response {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(response) = service.try_recv().expect("video worker remains available") {
            return response;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for video response"
        );
        thread::yield_now();
    }
}

fn request(service: &Service, target: usize, mode: VideoAudioMode, rewind: bool) -> VideoStep {
    let id = service.request(target, mode, rewind).unwrap();
    let response = receive(service);
    assert_eq!(response.id, id);
    response.result.unwrap()
}

#[test]
fn one_request_advances_exactly_one_step_and_completed_target_is_noop() {
    let service = service(5, false);
    for next in 1..=5 {
        let step = request(&service, 4, VideoAudioMode::Discard, false);
        assert_eq!(step.next_frame, next);
        assert_eq!(step.packets_decoded, 1);
        assert_eq!(step.reached_target, next == 5);
        assert_eq!(step.frame.is_some(), next == 5);
        assert!(step.audio.is_empty());
        assert_eq!(step.generation, 0);
        assert!(!step.reset);
        assert!(service.try_recv().unwrap().is_none());
    }
    let repeat = request(&service, 4, VideoAudioMode::Emit, false);
    assert!(repeat.reached_target);
    assert_eq!(repeat.packets_decoded, 0);
    assert!(repeat.frame.is_none() && repeat.audio.is_empty());
}

#[test]
fn emit_returns_incremental_pcm_and_only_one_final_picture() {
    let frames = 80;
    let service = service(frames, true);
    let mut chunks = 0;
    let mut pictures = 0;
    let mut total_pcm_bytes = 0;
    for call in 0..2 * frames {
        let step = request(&service, frames - 1, VideoAudioMode::Emit, false);
        assert_eq!(step.packets_decoded, 1);
        assert!(step.audio.len() <= 1);
        let pcm_bytes: usize = step
            .audio
            .iter()
            .map(|chunk| std::mem::size_of_val(chunk.samples.as_slice()))
            .sum();
        assert!(pcm_bytes <= limits().max_step_pcm_bytes);
        for chunk in &step.audio {
            assert_eq!(chunk.packet_index, chunks);
            assert_eq!(chunk.start_sample_frame, chunks as u64 * 1440);
            assert_eq!(chunk.samples.len(), 1440);
            chunks += 1;
        }
        total_pcm_bytes += pcm_bytes;
        if let Some(frame) = &step.frame {
            pictures += 1;
            assert_eq!(frame.index, frames - 1);
            assert_eq!(frame.rgba.len(), 16 * 16 * 4);
        }
        assert_eq!(step.reached_target, call + 1 == 2 * frames);
        // Drop this batch before requesting the next one. The service has no queue.
    }
    assert_eq!(chunks, frames);
    assert_eq!(pictures, 1);
    assert!(total_pcm_bytes > limits().max_step_pcm_bytes);
}

#[test]
fn long_seek_discards_history_and_emit_resumes_at_the_next_packet() {
    let target = 100;
    let service = service(120, true);
    for call in 0..2 * (target + 1) {
        let step = request(&service, target, VideoAudioMode::Discard, false);
        assert_eq!(step.packets_decoded, 1);
        assert!(step.audio.is_empty());
        assert_eq!(step.frame.is_some(), call + 1 == 2 * (target + 1));
        assert_eq!(step.reached_target, call + 1 == 2 * (target + 1));
    }
    let next = request(&service, target + 1, VideoAudioMode::Emit, false);
    assert!(!next.reached_target);
    assert_eq!(next.audio.len(), 1);
    assert_eq!(next.audio[0].packet_index, target + 1);
    assert_eq!(next.audio[0].start_sample_frame, (target + 1) as u64 * 1440);
    let picture = request(&service, target + 1, VideoAudioMode::Emit, false);
    assert!(picture.reached_target);
    assert!(picture.audio.is_empty());
    assert_eq!(picture.frame.unwrap().index, target + 1);
}

#[test]
fn explicit_rewind_and_backward_seek_publish_reset_generations() {
    let service = service(3, false);
    for _ in 0..3 {
        request(&service, 2, VideoAudioMode::Discard, false);
    }
    let back = request(&service, 0, VideoAudioMode::Discard, false);
    assert!(back.reset && back.reached_target);
    assert_eq!(back.generation, 1);
    assert_eq!(&back.frame.unwrap().rgba[..4], &[32, 32, 32, 255]);
    let rewind = request(&service, 0, VideoAudioMode::Discard, true);
    assert!(rewind.reset && rewind.reached_target);
    assert_eq!(rewind.generation, 2);
    assert_eq!(rewind.packets_decoded, 1);
}

#[test]
fn cancel_idle_or_unread_result_forces_replay_without_stale_output() {
    let service = service(3, true);
    let first = request(&service, 2, VideoAudioMode::Emit, false);
    assert_eq!(first.audio[0].packet_index, 0);
    service.cancel();
    assert!(service.try_recv().unwrap().is_none());
    let reset = request(&service, 2, VideoAudioMode::Emit, false);
    assert!(reset.reset);
    assert_eq!(reset.generation, 1);
    assert_eq!(reset.audio[0].packet_index, 0);
    service.request(2, VideoAudioMode::Emit, false).unwrap();
    wait_until(|| service.shared.state.lock().unwrap().response.is_some());
    service.cancel();
    assert!(service.shared.state.lock().unwrap().response.is_none());
    let again = request(&service, 2, VideoAudioMode::Emit, false);
    assert!(again.reset);
    assert_eq!(again.generation, 2);
    assert_eq!(again.audio[0].start_sample_frame, 0);
}

#[test]
fn replacing_unread_pcm_rewinds_instead_of_silently_skipping_audio() {
    let service = service(3, true);
    let first = service.request(2, VideoAudioMode::Emit, false).unwrap();
    wait_until(|| service.shared.state.lock().unwrap().response.is_some());
    let last = service.request(2, VideoAudioMode::Emit, false).unwrap();
    assert!(last > first);
    let response = receive(&service);
    assert_eq!(response.id, last);
    let replay = response.result.unwrap();
    assert!(replay.reset);
    assert_eq!(replay.audio[0].packet_index, 0);
    assert_eq!(replay.audio[0].start_sample_frame, 0);
    assert!(service.try_recv().unwrap().is_none());
}

#[test]
fn latest_pending_wins_and_late_success_from_replaced_job_is_discarded() {
    let (entered, calls) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut first = true;
    let service = Service::spawn(
        open(movie(4, false)),
        egui::Context::default(),
        move |session, job, cancelled| {
            if first {
                first = false;
                // Model an atomic codec returning success after its last cancel check.
                let result = decode(session, job, &|| false);
                entered.send(job.id).unwrap();
                gate.recv_timeout(TIMEOUT).unwrap();
                result
            } else {
                entered.send(job.id).unwrap();
                decode(session, job, cancelled)
            }
        },
    )
    .unwrap();
    let old = service.request(0, VideoAudioMode::Discard, false).unwrap();
    assert_eq!(calls.recv_timeout(TIMEOUT).unwrap(), old);
    let skipped = service.request(1, VideoAudioMode::Discard, true).unwrap();
    let latest = service.request(2, VideoAudioMode::Discard, false).unwrap();
    assert!(old < skipped && skipped < latest);
    {
        let state = service.shared.state.lock().unwrap();
        assert_eq!(state.pending.as_ref().unwrap().id, latest);
        assert!(state.response.is_none());
    }
    release.send(()).unwrap();
    let response = receive(&service);
    assert_eq!(response.id, latest);
    let result = response.result.unwrap();
    assert!(result.reset);
    assert_eq!(result.generation, 1);
    assert_eq!(result.next_frame, 1);
    assert_eq!(calls.recv_timeout(TIMEOUT).unwrap(), latest);
    assert!(matches!(calls.try_recv(), Err(mpsc::TryRecvError::Empty)));
    assert!(service.try_recv().unwrap().is_none());
}

#[test]
fn active_cancellation_discards_partial_pcm_then_rewinds_for_retry() {
    let (entered, started) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let mut first = true;
    let service = Service::spawn(
        open(movie(3, true)),
        egui::Context::default(),
        move |session, job, cancelled| {
            if first {
                first = false;
                let partial = decode(session, job, &|| false)?;
                assert_eq!(partial.audio.len(), 1);
                drop(partial);
                entered.send(()).unwrap();
                gate.recv_timeout(TIMEOUT).unwrap();
            }
            decode(session, job, cancelled)
        },
    )
    .unwrap();
    service.request(2, VideoAudioMode::Emit, false).unwrap();
    started.recv_timeout(TIMEOUT).unwrap();
    service.cancel();
    assert!(service.try_recv().unwrap().is_none());
    release.send(()).unwrap();
    wait_until(|| service.shared.state.lock().unwrap().active.is_none());
    assert!(service.try_recv().unwrap().is_none());
    let replay = request(&service, 2, VideoAudioMode::Emit, false);
    assert!(replay.reset);
    assert_eq!(replay.generation, 1);
    assert_eq!(replay.audio[0].packet_index, 0);
    assert_eq!(replay.audio[0].start_sample_frame, 0);
}

#[test]
fn validation_failure_rewinds_on_next_request_and_keeps_worker_alive() {
    let service = service(2, false);
    request(&service, 0, VideoAudioMode::Discard, false);
    let bad = service
        .request(usize::MAX, VideoAudioMode::Emit, false)
        .unwrap();
    let failure = receive(&service);
    assert_eq!(failure.id, bad);
    assert!(
        failure
            .result
            .unwrap_err()
            .to_string()
            .contains("out of range")
    );
    let recovered = request(&service, 0, VideoAudioMode::Emit, false);
    assert!(recovered.reset && recovered.reached_target);
    assert_eq!(recovered.generation, 1);
    assert!(recovered.frame.is_some());
}

#[test]
fn damaged_codec_packet_reports_error_and_replays_an_earlier_frame() {
    let session = open(synthetic_bink(&[picture(40), vec![0, 0]], false));
    let service = Service::new(session, egui::Context::default()).unwrap();
    request(&service, 0, VideoAudioMode::Discard, false);
    let id = service.request(1, VideoAudioMode::Discard, false).unwrap();
    let response = receive(&service);
    assert_eq!(response.id, id);
    assert!(response.result.is_err());
    let recovered = request(&service, 0, VideoAudioMode::Discard, false);
    assert!(recovered.reset);
    assert_eq!(&recovered.frame.unwrap().rgba[..4], &[40, 40, 40, 255]);
}

#[test]
fn panic_returns_current_error_and_explicitly_closes_the_service() {
    let service = Service::spawn(
        open(movie(1, false)),
        egui::Context::default(),
        |_, _, _| panic!("synthetic video decoder panic"),
    )
    .unwrap();
    let id = service.request(0, VideoAudioMode::Discard, false).unwrap();
    let failure = receive(&service);
    assert_eq!(failure.id, id);
    assert!(
        failure
            .result
            .unwrap_err()
            .to_string()
            .contains(tr!(media.video_preview_worker_panicked_recreate))
    );
    assert!(
        service
            .try_recv()
            .unwrap_err()
            .to_string()
            .contains(tr!(media.video_preview_worker_panicked_recreate))
    );
    assert!(
        service
            .request(0, VideoAudioMode::Discard, true)
            .unwrap_err()
            .to_string()
            .contains(tr!(media.video_preview_worker_panicked_recreate))
    );
}

#[test]
fn panic_in_replaced_work_reports_exit_without_publishing_a_stale_id() {
    let (entered, started) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let service = Service::spawn(
        open(movie(2, false)),
        egui::Context::default(),
        move |_, _, _| {
            entered.send(()).unwrap();
            gate.recv_timeout(TIMEOUT).unwrap();
            panic!("synthetic replaced decoder panic")
        },
    )
    .unwrap();
    service.request(0, VideoAudioMode::Discard, false).unwrap();
    started.recv_timeout(TIMEOUT).unwrap();
    service.request(1, VideoAudioMode::Discard, false).unwrap();
    release.send(()).unwrap();
    wait_until(|| service.shared.state.lock().unwrap().stopped);
    assert!(
        service
            .try_recv()
            .unwrap_err()
            .to_string()
            .contains(tr!(media.video_preview_worker_panicked_recreate))
    );
    assert!(service.shared.state.lock().unwrap().pending.is_none());
}

#[test]
fn drop_never_joins_an_atomic_decode_and_worker_eventually_releases_input() {
    let input: Arc<[u8]> = movie(1, false).into();
    let input_weak = Arc::downgrade(&input);
    let session = VideoSession::open(input, VideoFormat::Bink, limits(), &|| false).unwrap();
    let (entered, started) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let service = Service::spawn(
        session,
        egui::Context::default(),
        move |session, job, cancelled| {
            entered.send(()).unwrap();
            gate.recv_timeout(TIMEOUT).unwrap();
            decode(session, job, cancelled)
        },
    )
    .unwrap();
    let shared_weak = Arc::downgrade(&service.shared);
    service.request(0, VideoAudioMode::Discard, false).unwrap();
    started.recv_timeout(TIMEOUT).unwrap();
    let (dropped, done) = mpsc::channel();
    let dropper = thread::spawn(move || {
        drop(service);
        dropped.send(()).unwrap();
    });
    // Release the codec even if the non-joining assertion fails.
    let immediate = done.recv_timeout(Duration::from_secs(1));
    release.send(()).unwrap();
    dropper.join().unwrap();
    assert!(
        immediate.is_ok(),
        "Service::drop waited for the blocked codec"
    );
    wait_until(|| shared_weak.strong_count() == 0 && input_weak.strong_count() == 0);
}

#[test]
fn idle_drop_wakes_worker_and_request_id_exhaustion_preserves_current_response() {
    let service = service(1, false);
    let id = service.request(0, VideoAudioMode::Discard, false).unwrap();
    wait_until(|| service.shared.state.lock().unwrap().response.is_some());
    service.shared.state.lock().unwrap().last_id = u64::MAX;
    assert!(service.request(0, VideoAudioMode::Discard, true).is_err());
    let response = receive(&service);
    assert_eq!(response.id, id);
    assert!(response.result.is_ok());
    service.cancel();
    assert!(service.try_recv().unwrap().is_none());
    let weak = Arc::downgrade(&service.shared);
    drop(service);
    wait_until(|| weak.strong_count() == 0);
}
