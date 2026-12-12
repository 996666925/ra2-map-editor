//! Native, current-viewport-only minimization gate for the installed long movie.
//! A detached timer restores the window even if minimized logic stops running;
//! only native feedback and observed transport counters can pass the gate.
use super::*;

const START_AFTER: Duration = Duration::from_secs(15);
const RESTORE_AFTER: Duration = Duration::from_secs(8);
const FEEDBACK_TIMEOUT: Duration = Duration::from_secs(15);
const MIN_MINIMIZED: Duration = Duration::from_secs(5);
const EDGE_GRACE: Duration = Duration::from_millis(500);
const FPS: f64 = 15.;

#[derive(Default)]
pub(super) struct MinimizeProbe {
    phase: Phase,
}

#[derive(Default)]
enum Phase {
    #[default]
    Waiting,
    Awaiting {
        requested: Instant,
        viewport: egui::ViewportId,
        command_before: Sample,
    },
    Minimized {
        requested: Instant,
        viewport: egui::ViewportId,
        evidence: Evidence,
    },
    Completed,
}

#[derive(Clone)]
struct Sample {
    snapshot: Value,
    device_seconds: f64,
    frame: u64,
    uploads: u64,
    generation: u64,
    output_identity: u64,
}

impl Sample {
    fn read(snapshot: &Value) -> Result<Self> {
        ensure!(
            snapshot["view"] == true && snapshot["playing"] == true && snapshot["failed"] == false,
            "Minimize probe lost healthy playing video: {snapshot}"
        );
        for error in [
            snapshot.get("error"),
            snapshot.get("audio_error"),
            snapshot["device"].get("error"),
        ] {
            ensure!(
                error.is_some_and(Value::is_null),
                "Minimize probe has missing or non-null output error: {error:?}"
            );
        }
        ensure!(
            snapshot["device"]["ready"] == true && snapshot["device"]["playing"] == true,
            "Minimize probe requires a running native audio device"
        );
        let device_seconds = snapshot["device"]["seconds"].as_f64();
        ensure!(
            device_seconds.is_some_and(|seconds| seconds.is_finite() && seconds >= 0.),
            "Minimize probe device clock missing or invalid"
        );
        let frame = snapshot["frame"].as_u64();
        let uploads = snapshot["transport"]["texture_uploads"].as_u64();
        let generation = snapshot["generation"].as_u64();
        let output_identity = snapshot["output_identity"].as_u64();
        ensure!(
            frame.is_some()
                && uploads.is_some()
                && generation.is_some()
                && output_identity.is_some(),
            "Minimize probe frame/upload/generation/output identity missing"
        );
        Ok(Self {
            snapshot: snapshot.clone(),
            device_seconds: device_seconds.unwrap(),
            frame: frame.unwrap(),
            uploads: uploads.unwrap(),
            generation: generation.unwrap(),
            output_identity: output_identity.unwrap(),
        })
    }

    fn follows(&self, previous: &Self) -> Result<()> {
        ensure!(
            self.generation == previous.generation
                && self.output_identity == previous.output_identity,
            "Minimize probe changed generation or audio output epoch"
        );
        // The production snapshot pins the output epoch with output_identity.
        // Also compare explicit epochs if a snapshot producer exposes them.
        for pointer in ["/epoch", "/device/epoch", "/transport/epoch"] {
            ensure!(
                self.snapshot.pointer(pointer) == previous.snapshot.pointer(pointer),
                "Minimize probe changed explicit epoch at {pointer}"
            );
        }
        ensure!(
            self.device_seconds >= previous.device_seconds
                && self.frame >= previous.frame
                && self.uploads >= previous.uploads,
            "Minimize probe device/frame/upload counter regressed"
        );
        Ok(())
    }

    fn progressed(&self, before: &Self, elapsed: Duration) -> Result<()> {
        self.follows(before)?;
        let required = (elapsed.as_secs_f64() - EDGE_GRACE.as_secs_f64()).max(0.);
        let device = self.device_seconds - before.device_seconds;
        let picture = (self.frame - before.frame) as f64 / FPS;
        ensure!(
            device + 1e-9 >= required && picture + 1e-9 >= required,
            "Minimize probe transport stalled: device={device:.3}s frame/15={picture:.3}s required={required:.3}s elapsed={:.3}s",
            elapsed.as_secs_f64()
        );
        Ok(())
    }
}

/// Pure counter/feedback evidence. All times are offsets from the first native
/// `Some(true)` observation, not the minimize command or a nominal tick count.
struct Evidence {
    before: Sample,
    last: Sample,
    observed: Instant,
    last_elapsed: Duration,
    stable: Option<(Duration, u64)>,
    samples: u64,
    stable_samples: u64,
}

impl Evidence {
    fn new(before: Sample, observed: Instant) -> Self {
        Self {
            last: before.clone(),
            before,
            observed,
            last_elapsed: Duration::ZERO,
            stable: None,
            samples: 1,
            stable_samples: 0,
        }
    }

    fn observe(&mut self, sample: Sample, elapsed: Duration) -> Result<()> {
        ensure!(
            elapsed >= self.last_elapsed,
            "Minimize probe sample time regressed"
        );
        sample.follows(&self.last)?;
        sample.progressed(&self.before, elapsed)?;
        ensure!(
            sample.uploads - self.before.uploads <= 1,
            "Minimized video accumulated texture uploads (more than one transition upload)"
        );
        if let Some((_, uploads)) = self.stable {
            ensure!(
                sample.uploads == uploads,
                "Minimized video uploaded a texture in the stable interval"
            );
            self.stable_samples += 1;
        } else if elapsed >= EDGE_GRACE {
            // A delayed first poll must not be mistaken for a 100 ms poll.
            // Freeze the stable baseline at the first actual post-edge sample.
            self.stable = Some((elapsed, sample.uploads));
            self.stable_samples = 1;
        }
        self.samples += 1;
        self.last_elapsed = elapsed;
        self.last = sample;
        Ok(())
    }

    fn finish(&self, after: &Sample, elapsed: Duration) -> Result<Value> {
        ensure!(
            elapsed >= self.last_elapsed,
            "Minimize probe restore time regressed"
        );
        ensure!(
            elapsed >= MIN_MINIMIZED,
            "Native minimization lasted less than five seconds"
        );
        // A false observation alone overestimates the hidden interval. Require
        // five seconds proved by true feedback as well, and bound its last edge.
        ensure!(
            self.last_elapsed >= MIN_MINIMIZED && elapsed - self.last_elapsed <= EDGE_GRACE,
            "Native minimization lacks five seconds of true feedback or timely restore-edge evidence"
        );
        ensure!(
            self.stable_samples >= 2,
            "Native minimization lacks repeated stable-interval samples"
        );
        after.follows(&self.last)?;
        after.progressed(&self.before, elapsed)?;
        // The restoration tick may upload the newly visible frame. It must not
        // hide a backlog of uploads or loosen the minimized stable-interval gate.
        ensure!(
            after.uploads - self.last.uploads <= 1,
            "Native restore accumulated more than one transition texture upload"
        );
        let (stable_at, stable_uploads) = self.stable.unwrap();
        Ok(json!({
            "passed":true,
            "feedback":"minimized-then-restored",
            "before":self.before.snapshot,
            "after":after.snapshot,
            "seconds":elapsed.as_secs_f64(),
            "confirmed_minimized_seconds":self.last_elapsed.as_secs_f64(),
            "device_seconds":after.device_seconds-self.before.device_seconds,
            "frame_seconds":(after.frame-self.before.frame) as f64/FPS,
            "frames":after.frame-self.before.frame,
            "generation":after.generation,
            "output_epoch":after.output_identity,
            "epoch_source":"output_identity (plus explicit epoch fields when present)",
            "minimized_samples":self.samples,
            "stable_samples":self.stable_samples,
            "stable_seconds":(self.last_elapsed-stable_at).as_secs_f64(),
            "minimized_texture_uploads":self.last.uploads-self.before.uploads,
            "stable_texture_uploads":self.last.uploads-stable_uploads,
            "restore_texture_uploads":after.uploads-self.last.uploads,
            "edge_tolerance_seconds":EDGE_GRACE.as_secs_f64()
        }))
    }
}

fn feedback_in_time(elapsed: Duration) -> Result<()> {
    ensure!(
        elapsed <= FEEDBACK_TIMEOUT,
        "Native minimize/restore feedback did not complete within fifteen seconds"
    );
    Ok(())
}

impl MinimizeProbe {
    pub(super) fn completed(&self) -> bool {
        matches!(self.phase, Phase::Completed)
    }

    pub(super) fn tick(
        &mut self,
        ctx: &egui::Context,
        snapshot: &Value,
        play_elapsed: Duration,
        report: &mut Value,
    ) -> Result<()> {
        let result = self.tick_inner(ctx, snapshot, play_elapsed, report);
        if let Err(error) = &result {
            if !report["minimize_probe"].is_object() {
                report["minimize_probe"] = json!({});
            }
            report["minimize_probe"]["passed"] = false.into();
            report["minimize_probe"]["error"] = error.to_string().into();
        }
        result
    }

    fn tick_inner(
        &mut self,
        ctx: &egui::Context,
        snapshot: &Value,
        play_elapsed: Duration,
        report: &mut Value,
    ) -> Result<()> {
        if self.completed() {
            return Ok(());
        }
        let now = Instant::now();
        let minimized = ctx.input(|input| input.viewport().minimized);
        match &mut self.phase {
            Phase::Waiting => {
                if play_elapsed < START_AFTER {
                    return Ok(());
                }
                ensure!(
                    minimized == Some(false),
                    "Minimize probe requires initially non-minimized native viewport feedback"
                );
                let command_before = Sample::read(snapshot)?;
                let viewport = ctx.viewport_id();
                let restore_ctx = ctx.clone();
                // Spawn before minimizing, so a spawn failure cannot strand the
                // window. Dropping this handle detaches it; no UI/logic polling,
                // join, OS hotkey, or process/window enumeration is involved.
                std::thread::Builder::new()
                    .name("video-minimize-restore".into())
                    .spawn(move || {
                        std::thread::sleep(RESTORE_AFTER);
                        restore_ctx.send_viewport_cmd_to(
                            viewport,
                            egui::ViewportCommand::Minimized(false),
                        );
                        restore_ctx.request_repaint_of(viewport);
                        restore_ctx.request_repaint();
                    })?;
                report["minimize_probe"] = json!({
                    "passed":false,
                    "feedback":"awaiting-minimized",
                    "play_elapsed_seconds":play_elapsed.as_secs_f64(),
                    "restore_after_seconds":RESTORE_AFTER.as_secs_f64(),
                    "command_before":command_before.snapshot
                });
                self.phase = Phase::Awaiting {
                    requested: now,
                    viewport,
                    command_before,
                };
                ctx.send_viewport_cmd_to(viewport, egui::ViewportCommand::Minimized(true));
                ctx.request_repaint_of(viewport);
            }
            Phase::Awaiting {
                requested,
                viewport,
                command_before,
            } => {
                feedback_in_time(now.saturating_duration_since(*requested))?;
                ensure!(
                    ctx.viewport_id() == *viewport,
                    "Minimize probe changed viewport"
                );
                let sample = Sample::read(snapshot)?;
                sample.follows(command_before)?;
                if minimized == Some(true) {
                    report["minimize_probe"]["feedback"] = "awaiting-restored".into();
                    report["minimize_probe"]["before"] = sample.snapshot.clone();
                    report["minimize_probe"]["minimize_feedback_seconds"] = now
                        .saturating_duration_since(*requested)
                        .as_secs_f64()
                        .into();
                    self.phase = Phase::Minimized {
                        requested: *requested,
                        viewport: *viewport,
                        evidence: Evidence::new(sample, now),
                    };
                }
            }
            Phase::Minimized {
                requested,
                viewport,
                evidence,
            } => {
                feedback_in_time(now.saturating_duration_since(*requested))?;
                ensure!(
                    ctx.viewport_id() == *viewport,
                    "Minimize probe changed viewport"
                );
                let sample = Sample::read(snapshot)?;
                let elapsed = now.saturating_duration_since(evidence.observed);
                match minimized {
                    Some(true) => {
                        evidence.observe(sample, elapsed)?;
                        report["minimize_probe"]["minimized_samples"] = evidence.samples.into();
                        report["minimize_probe"]["confirmed_minimized_seconds"] =
                            elapsed.as_secs_f64().into();
                    }
                    Some(false) => {
                        // Preserve the failed restore sample too, so an error
                        // report distinguishes stalled counters from missing feedback.
                        report["minimize_probe"]["after"] = sample.snapshot.clone();
                        report["minimize_probe"]["seconds"] = elapsed.as_secs_f64().into();
                        let mut passed = evidence.finish(&sample, elapsed)?;
                        passed["command_before"] =
                            report["minimize_probe"]["command_before"].clone();
                        passed["play_elapsed_seconds"] =
                            report["minimize_probe"]["play_elapsed_seconds"].clone();
                        passed["minimize_feedback_seconds"] =
                            report["minimize_probe"]["minimize_feedback_seconds"].clone();
                        passed["restore_after_seconds"] = RESTORE_AFTER.as_secs_f64().into();
                        passed["command_to_completion_seconds"] = now
                            .saturating_duration_since(*requested)
                            .as_secs_f64()
                            .into();
                        report["minimize_probe"] = passed;
                        self.phase = Phase::Completed;
                    }
                    None => {
                        // Unknown feedback is never an acknowledgement. Keep
                        // validating counters, but do not count it as hidden.
                        sample.follows(&evidence.last)?;
                    }
                }
            }
            Phase::Completed => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(seconds: f64, frame: u64, uploads: u64) -> Sample {
        Sample::read(&json!({
            "view":true,"playing":true,"failed":false,"error":null,"audio_error":null,
            "device":{"ready":true,"playing":true,"seconds":seconds,"error":null},
            "frame":frame,"transport":{"texture_uploads":uploads},
            "generation":3,"output_identity":42,"epoch":7
        }))
        .unwrap()
    }

    fn proof() -> Evidence {
        let mut evidence = Evidence::new(sample(20., 300, 100), Instant::now());
        evidence
            .observe(sample(20.2, 303, 101), Duration::from_millis(200))
            .unwrap();
        evidence
            .observe(sample(20.8, 312, 101), Duration::from_millis(800))
            .unwrap();
        evidence
            .observe(sample(23.1, 346, 101), Duration::from_millis(3100))
            .unwrap();
        evidence
            .observe(sample(27.8, 417, 101), Duration::from_millis(7800))
            .unwrap();
        evidence
    }

    #[test]
    fn irregular_samples_prove_device_and_picture_progress_with_zero_stable_uploads() {
        let report = proof()
            .finish(&sample(28., 420, 102), Duration::from_secs(8))
            .unwrap();
        assert_eq!(report["passed"], true);
        assert_eq!(report["seconds"], 8.);
        assert_eq!(report["device_seconds"], 8.);
        assert_eq!(report["frame_seconds"], 8.);
        assert_eq!(report["stable_texture_uploads"], 0);
        assert_eq!(report["minimized_texture_uploads"], 1);
        assert_eq!(report["restore_texture_uploads"], 1);
    }

    #[test]
    fn repeated_minimized_samples_cannot_accumulate_uploads() {
        let mut evidence = proof();
        assert!(
            evidence
                .observe(sample(27.9, 418, 102), Duration::from_millis(7900))
                .is_err()
        );
        let mut evidence = Evidence::new(sample(20., 300, 100), Instant::now());
        evidence
            .observe(sample(21., 315, 100), Duration::from_secs(1))
            .unwrap();
        // Even the first upload is forbidden after a stable baseline exists.
        assert!(
            evidence
                .observe(sample(22., 330, 101), Duration::from_secs(2))
                .is_err()
        );
        let mut evidence = Evidence::new(sample(20., 300, 100), Instant::now());
        assert!(
            evidence
                .observe(sample(20.2, 303, 102), Duration::from_millis(200))
                .is_err()
        );
    }

    #[test]
    fn frozen_device_or_picture_cannot_pass_on_wallclock_alone() {
        for frozen in [sample(20., 420, 102), sample(28., 300, 102)] {
            assert!(proof().finish(&frozen, Duration::from_secs(8)).is_err());
        }
        for frozen in [sample(20., 330, 100), sample(22., 300, 100)] {
            let mut evidence = Evidence::new(sample(20., 300, 100), Instant::now());
            assert!(evidence.observe(frozen, Duration::from_secs(2)).is_err());
        }
    }

    #[test]
    fn half_second_progress_tolerance_is_bounded_for_each_counter() {
        let before = sample(20., 300, 100);
        assert!(
            sample(27.5, 413, 100)
                .progressed(&before, Duration::from_secs(8))
                .is_ok()
        );
        assert!(
            sample(27.49, 420, 100)
                .progressed(&before, Duration::from_secs(8))
                .is_err()
        );
        assert!(
            sample(28., 412, 100)
                .progressed(&before, Duration::from_secs(8))
                .is_err()
        );
    }

    #[test]
    fn changed_generation_output_epoch_or_explicit_epoch_fails() {
        for pointer in ["/generation", "/output_identity", "/epoch"] {
            let mut changed = sample(28., 420, 102).snapshot;
            *changed.pointer_mut(pointer).unwrap() = 999.into();
            assert!(
                proof()
                    .finish(&Sample::read(&changed).unwrap(), Duration::from_secs(8))
                    .is_err()
            );
            let mut evidence = proof();
            assert!(
                evidence
                    .observe(Sample::read(&changed).unwrap(), Duration::from_secs(8))
                    .is_err()
            );
        }
    }

    #[test]
    fn counter_resets_missing_fields_and_output_errors_are_rejected() {
        let before = sample(20., 300, 100);
        for regressed in [
            sample(19.9, 301, 101),
            sample(21., 299, 101),
            sample(21., 315, 99),
        ] {
            assert!(regressed.follows(&before).is_err());
        }
        for pointer in [
            "/error",
            "/audio_error",
            "/device/error",
            "/generation",
            "/output_identity",
            "/transport/texture_uploads",
            "/device/seconds",
        ] {
            let mut broken = before.snapshot.clone();
            *broken.pointer_mut(pointer).unwrap() = "bad-or-missing".into();
            assert!(Sample::read(&broken).is_err());
        }
        let mut missing = before.snapshot.clone();
        missing.as_object_mut().unwrap().remove("audio_error");
        assert!(Sample::read(&missing).is_err());
    }

    #[test]
    fn short_minimization_and_missing_hidden_samples_never_pass() {
        let mut short = Evidence::new(sample(20., 300, 100), Instant::now());
        short
            .observe(sample(21., 315, 100), Duration::from_secs(1))
            .unwrap();
        short
            .observe(sample(24.7, 370, 100), Duration::from_millis(4700))
            .unwrap();
        assert!(
            short
                .finish(&sample(24.9, 373, 101), Duration::from_millis(4900))
                .is_err()
        );
        // Delaying false feedback past five seconds cannot manufacture true evidence.
        assert!(
            short
                .finish(&sample(25.1, 376, 101), Duration::from_millis(5100))
                .is_err()
        );
        let unobserved = Evidence::new(sample(20., 300, 100), Instant::now());
        assert!(
            unobserved
                .finish(&sample(28., 420, 101), Duration::from_secs(8))
                .is_err()
        );
    }

    #[test]
    fn delayed_restore_feedback_and_restore_upload_backlog_fail() {
        assert!(
            proof()
                .finish(&sample(28.4, 426, 102), Duration::from_millis(8400))
                .is_err()
        );
        assert!(
            proof()
                .finish(&sample(28., 420, 103), Duration::from_secs(8))
                .is_err()
        );
        assert!(
            proof()
                .finish(&sample(28.3, 424, 102), Duration::from_millis(8300))
                .is_ok()
        );
    }

    #[test]
    fn issuing_a_command_is_not_completion_and_feedback_has_one_deadline() {
        assert!(!MinimizeProbe::default().completed());
        assert!(feedback_in_time(Duration::from_secs(15)).is_ok());
        assert!(feedback_in_time(Duration::from_millis(15001)).is_err());
    }
}
