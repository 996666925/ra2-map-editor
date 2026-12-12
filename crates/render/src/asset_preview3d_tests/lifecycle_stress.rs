//! Optional wall-clock headless renderer soak, NOT native-window interaction.
//! Runs real uploads/draws/submissions/readbacks until BOTH the requested time
//! and >=100 complete open/close cycles have elapsed. No pacing sleeps.
//! The existing await_capture helper yields only while an actual map is pending.
//! Reports tracked Rust/GPU cache ownership, not driver VRAM reclamation or RSS.

use super::*;
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const SECONDS_ENV: &str = "RA2_PREVIEW3D_STRESS_SECONDS";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Counts {
    scenes: usize,
    targets: usize,
    geometry_bytes: u64,
    target_bytes: u64,
    readbacks: usize,
}
impl Counts {
    fn sample(renderer: &Renderer3d) -> Self {
        let cache = renderer.cache.lock().unwrap();
        let value = Self {
            scenes: cache.scenes.len(),
            targets: cache.targets.len(),
            geometry_bytes: cache.scenes.iter().map(|scene| scene.bytes).sum(),
            target_bytes: cache.targets.iter().map(|target| target.bytes).sum(),
            readbacks: renderer.readbacks.load(Ordering::Acquire),
        };
        assert!(value.scenes <= MAX_SCENES, "{value:?}");
        assert!(value.targets <= MAX_TARGETS, "{value:?}");
        assert!(value.geometry_bytes <= GEOMETRY_BUDGET, "{value:?}");
        assert!(value.target_bytes <= TARGET_BUDGET, "{value:?}");
        assert!(value.readbacks <= MAX_READBACKS, "{value:?}");
        value
    }
    fn observe(&mut self, value: Self) {
        self.scenes = self.scenes.max(value.scenes);
        self.targets = self.targets.max(value.targets);
        self.geometry_bytes = self.geometry_bytes.max(value.geometry_bytes);
        self.target_bytes = self.target_bytes.max(value.target_bytes);
        self.readbacks = self.readbacks.max(value.readbacks);
    }
    fn json(self) -> serde_json::Value {
        serde_json::json!({
            "scenes": self.scenes, "targets": self.targets,
            "geometry_bytes": self.geometry_bytes, "target_bytes": self.target_bytes,
            "readback_slots": self.readbacks,
        })
    }
}

#[derive(Default)]
struct Work {
    frames: u64,
    opens: u64,
    closes: u64,
    scene_switches: u64,
    hva_changes: u64,
    resizes: u64,
    readbacks_completed: u64,
    readbacks_rejected: u64,
    readbacks_cancelled: u64,
}

struct Report {
    artifact: std::path::PathBuf,
    records: Vec<serde_json::Value>,
    requested_seconds: u64,
}
impl Report {
    fn progress(
        &mut self,
        phase: &str,
        elapsed: Duration,
        work: &Work,
        peak: Counts,
        current: Counts,
    ) {
        let record = serde_json::json!({
            "phase": phase,
            "scope": "headless render layer; no native window, UI input, or driver VRAM measurement",
            "requested_seconds": self.requested_seconds,
            "elapsed_seconds": elapsed.as_secs_f64(),
            "minimum_complete_open_close_cycles": 100,
            "frames": work.frames, "opens": work.opens, "closes": work.closes,
            "scene_switches": work.scene_switches,
            "hva_frame_changes": work.hva_changes, "resizes": work.resizes,
            "readbacks_completed": work.readbacks_completed,
            "readbacks_rejected_at_budget": work.readbacks_rejected,
            "readbacks_cancelled_before_submission": work.readbacks_cancelled,
            "cache_peak": peak.json(), "cache_current": current.json(),
        });
        println!("asset_preview3d_stress {record}");
        self.records.push(record);
        // Runtime output only: no source-tree artifacts. Retain every segment so a
        // final report cannot silently replace a shorter run with a 1200s claim.
        std::fs::write(
            &self.artifact,
            serde_json::to_vec_pretty(&self.records).unwrap(),
        )
        .unwrap();
    }
}

fn next_scene(serial: u64) -> Arc<Scene3d> {
    let mut source = visible_scene();
    source.name = format!("stress-{serial}");
    source.palette[1] = [(serial % 180 + 40) as u8, 91, 173, 255];
    source.frame_count = 2;
    source.parts[0].poses = vec![
        Mat4::IDENTITY.to_cols_array_2d(),
        Mat4::from_translation(Vec3::new(0.12, -0.08, 0.05)).to_cols_array_2d(),
    ];
    Arc::new(source)
}

#[test]
#[ignore = "GPU wall-clock soak; default 1200s, RA2_PREVIEW3D_STRESS_SECONDS overrides; >=100 opens/closes; render layer only"]
fn gpu_wall_clock_scene_hva_resize_lifecycle_stress() {
    let seconds = match std::env::var(SECONDS_ENV) {
        Ok(value) => value
            .parse::<u64>()
            .expect("RA2_PREVIEW3D_STRESS_SECONDS must be a positive integer"),
        Err(std::env::VarError::NotPresent) => 1200,
        Err(error) => panic!("{SECONDS_ENV}: {error}"),
    };
    assert!(seconds > 0, "{SECONDS_ENV} must be positive");
    let requested = Duration::from_secs(seconds);
    let (device, queue) = gpu_device();
    let renderer = Arc::new(Renderer3d::try_new(&device, wgpu::TextureFormat::Bgra8Unorm).unwrap());
    let artifact = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/asset-preview3d-stress.json");
    std::fs::create_dir_all(artifact.parent().unwrap()).unwrap();
    let mut report = Report {
        artifact,
        records: Vec::new(),
        requested_seconds: seconds,
    };
    let mut work = Work::default();
    let mut peak = Counts::default();
    let start = Instant::now();
    let mut reported = Duration::ZERO;
    report.progress(
        "start",
        start.elapsed(),
        &work,
        peak,
        Counts::sample(&renderer),
    );

    // Each open renders 32 updates, >=11 distinct scenes and 13 target sizes.
    // Keep 9 source scenes alive to exercise eviction at the 8-scene cap;
    // weak observations also prove clear releases cached wrapper ownership.
    while start.elapsed() < requested || work.closes < 100 {
        work.opens += 1;
        let mut retained = VecDeque::new();
        let mut scene_refs = Vec::new();
        let mut gpu_refs = Vec::new();
        let mut target_refs = Vec::new();
        for step in 0..32u32 {
            if step % 3 == 0 {
                let source = next_scene(work.scene_switches);
                scene_refs.push(Arc::downgrade(&source));
                retained.push_back(source);
                if retained.len() > MAX_SCENES + 1 {
                    retained.pop_front();
                }
                work.scene_switches += 1;
            }
            let source = retained.back().unwrap().clone();
            let expected = source.palette[1];
            let mut frame = fixture_frame(source);
            frame.frame_index = step as usize % 2;
            let size_step = step % 13;
            frame.size = [64 + 16 * size_step, 64 + 12 * ((size_step * 7) % 13)];
            let size = frame.size;
            let frame = Arc::new(frame);
            let rect = egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size[0] as f32, size[1] as f32),
            );
            if step == 0 {
                let (callback, readback) = renderer
                    .callback_with_readback(rect, frame.clone())
                    .unwrap();
                drop(callback);
                assert!(matches!(
                    *readback.shared.state.lock().unwrap(),
                    ReadbackState::Failed(_)
                ));
                drop(readback);
                assert_eq!(renderer.readbacks.load(Ordering::Acquire), 0);
                work.readbacks_cancelled += 1;
            }
            let (callback_a, readback_a) = renderer
                .callback_with_readback(rect, frame.clone())
                .unwrap();
            let (callback_b, readback_b) = renderer
                .callback_with_readback(rect, frame.clone())
                .unwrap();
            assert!(
                renderer
                    .callback_with_readback(rect, frame.clone())
                    .is_err()
            );
            assert_eq!(renderer.readbacks.load(Ordering::Acquire), MAX_READBACKS);
            work.readbacks_rejected += 1;
            let mut encoder = device.create_command_encoder(&Default::default());
            let (a, warning) = renderer
                .prepare(
                    &device,
                    &queue,
                    &mut encoder,
                    &frame,
                    Some(&readback_a.shared),
                )
                .unwrap();
            assert!(warning.is_none(), "{warning:?}");
            let (b, warning) = renderer
                .prepare(
                    &device,
                    &queue,
                    &mut encoder,
                    &frame,
                    Some(&readback_b.shared),
                )
                .unwrap();
            assert!(warning.is_none(), "{warning:?}");
            assert!(!Arc::ptr_eq(&a.target, &b.target));
            gpu_refs.push(Arc::downgrade(&a._scene));
            target_refs.extend([Arc::downgrade(&a.target), Arc::downgrade(&b.target)]);
            peak.observe(Counts::sample(&renderer));
            queue.submit([encoder.finish()]);
            drop((callback_a, callback_b)); // Mapping must survive callback drop.
            for readback in [&readback_a, &readback_b] {
                let image = await_capture(readback, &device);
                assert_eq!(image.size, size);
                let center = ((size[1] / 2 * size[0] + size[0] / 2) * 4) as usize;
                assert_eq!(&image.rgba[center..center + 4], &expected);
            }
            drop((a, b, readback_a, readback_b, frame));
            assert_eq!(Counts::sample(&renderer).readbacks, 0);
            work.frames += 2;
            work.readbacks_completed += 2;
            work.hva_changes += u64::from(step > 0);
            work.resizes += 1;
            let elapsed = start.elapsed();
            if elapsed.saturating_sub(reported) >= Duration::from_secs(30) {
                report.progress("progress", elapsed, &work, peak, Counts::sample(&renderer));
                reported = elapsed;
            }
        }
        drop(retained);
        renderer.clear();
        assert_eq!(Counts::sample(&renderer), Counts::default());
        assert!(scene_refs.iter().all(|weak| weak.upgrade().is_none()));
        assert!(gpu_refs.iter().all(|weak| weak.upgrade().is_none()));
        assert!(target_refs.iter().all(|weak| weak.upgrade().is_none()));
        work.closes += 1;
    }
    let elapsed = start.elapsed();
    assert!(elapsed >= requested);
    assert_eq!(work.opens, work.closes);
    assert!(work.closes >= 100);
    assert!(work.frames >= 6400);
    assert_eq!(peak.scenes, MAX_SCENES);
    assert_eq!(peak.targets, MAX_TARGETS);
    assert_eq!(peak.readbacks, MAX_READBACKS);
    let final_counts = Counts::sample(&renderer);
    assert_eq!(final_counts, Counts::default());
    report.progress("complete", elapsed, &work, peak, final_counts);
    println!(
        "headless renderer soak report: {}",
        report.artifact.display()
    );
}
