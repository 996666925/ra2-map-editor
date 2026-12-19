//! Independent installed long-movie gate: real time from frame zero through EOF.
//! Does not reuse the short GLB/video sequence or the 3D-only soak contract.
use super::preview_video_smoke::{PlaybackProbe, picture_clock_gap};
use super::*;
use crate::asset_preview::Browser;
use ra2_map_assets::preview::PreviewSource;
use serde_json::{Value, json};

#[path = "app_preview_video_minimize.rs"]
mod minimize;

const MOVIE: &str = "A00_F00E.BIK";
const FRAMES: u64 = 3579;
const DURATION: f64 = 238.6;

pub(super) struct LongVideoSmoke {
    phase: u8,
    since: Instant,
    started: Instant,
    play_started: Option<Instant>,
    sampled: Instant,
    initialization_stage: Option<&'static str>,
    original_viewport_size: Option<egui::Vec2>,
    progress: Progress,
    minimize: minimize::MinimizeProbe,
    callback: Option<PlaybackProbe>,
    callback_verified: bool,
    identity: Option<Value>,
    capture_midpoint: bool,
    midpoint_saved: bool,
    textures: Vec<egui::TextureId>,
    output_released: Option<Box<dyn Fn() -> bool>>,
    directory: Option<PathBuf>,
    report: Value,
}

struct Progress {
    frame: u64,
    seconds: f64,
    changed: Instant,
    bad_gap: Option<Instant>,
    max_gap: f64,
}
impl Progress {
    fn new(now: Instant) -> Self {
        Self {
            frame: 0,
            seconds: 0.,
            changed: now,
            bad_gap: None,
            max_gap: 0.,
        }
    }
    fn observe(&mut self, snapshot: &Value, now: Instant) -> Result<()> {
        let frame = snapshot["frame"].as_u64().context("Movie frame missing")?;
        let seconds = snapshot["seconds"]
            .as_f64()
            .context("Movie clock missing")?;
        ensure!(
            seconds.is_finite() && seconds + 1e-6 >= self.seconds,
            "Continuous movie clock regressed: {} -> {seconds}",
            self.seconds
        );
        ensure!(frame >= self.frame, "Continuous movie picture regressed");
        if frame > self.frame {
            self.changed = now;
        }
        ensure!(
            now.saturating_duration_since(self.changed) < Duration::from_secs(10),
            "Long movie picture stalled for ten seconds at {frame}"
        );
        let (gap, tolerance) = picture_clock_gap(snapshot)?;
        self.max_gap = self.max_gap.max(gap.abs());
        if gap.abs() > tolerance {
            let since = *self.bad_gap.get_or_insert(now);
            ensure!(
                now.saturating_duration_since(since) < Duration::from_secs(10),
                "Long movie clock/picture gap persisted: {gap}s at {frame}"
            );
        } else {
            self.bad_gap = None;
        }
        self.frame = frame;
        self.seconds = seconds;
        Ok(())
    }
}

pub(super) fn healthy(snapshot: &Value) -> Result<()> {
    ensure!(
        snapshot["view"] == true && snapshot["failed"] == false,
        "Long movie lost its view: {snapshot}"
    );
    for field in ["error", "audio_error"] {
        ensure!(
            snapshot.get(field).is_some_and(Value::is_null),
            "Long movie {field}: {}",
            snapshot[field]
        );
    }
    ensure!(
        snapshot["device"]["error"].is_null(),
        "Long movie device failed"
    );
    if let Some(queue) = snapshot
        .get("output_queue")
        .filter(|value| !value.is_null())
    {
        let bytes = queue["retained_bytes"]
            .as_u64()
            .context("Queue bytes missing")?;
        let packets = queue["packets"]
            .as_u64()
            .context("Queue packet count missing")?;
        ensure!(
            bytes
                <= queue["byte_limit"]
                    .as_u64()
                    .context("Queue limit missing")?
                && packets
                    <= queue["packet_limit"]
                        .as_u64()
                        .context("Packet limit missing")?,
            "Movie output exceeded its actual capacity limits: {queue}"
        );
    }
    Ok(())
}

fn completed(snapshot: &Value, elapsed: Duration) -> Result<bool> {
    if snapshot["playing"] != false {
        return Ok(false);
    }
    healthy(snapshot)?;
    ensure!(
        snapshot["reached"] == true
            && snapshot["frame"] == FRAMES - 1
            && snapshot["decode_pending"].is_null(),
        "Movie stopped before the last decoded picture: {snapshot}"
    );
    ensure!(
        snapshot["audio_eof"] == true
            && snapshot["decoder_at_end"] == true
            && snapshot["batch_pcm_packets"] == 0
            && snapshot["warmup"].is_null()
            && snapshot["request_pending"] == false,
        "Movie stopped without acknowledged decoder/audio EOF and drained pending work"
    );
    ensure!(
        elapsed.as_secs_f64() >= DURATION - 0.5,
        "Long movie ended too early to prove continuous real-time playback"
    );
    let (gap, tolerance) = picture_clock_gap(snapshot)?;
    ensure!(
        gap.abs() <= tolerance
            && snapshot["seconds"]
                .as_f64()
                .is_some_and(|value| value >= DURATION),
        "Terminal picture and clock do not establish movie completion: {gap}"
    );
    Ok(true)
}

fn verify_identity(initial: &Value, snapshot: &Value) -> Result<()> {
    for key in [
        "name",
        "resolved_name",
        "source",
        "size",
        "frames",
        "fps",
        "audio_tracks",
        "track",
        "audio_sample_rate",
        "generation",
    ] {
        ensure!(
            snapshot.get(key).is_some() && initial.get(key) == snapshot.get(key),
            "Continuous movie changed {key}"
        );
    }
    ensure!(
        !initial["output_identity"].is_null(),
        "Initial soundtrack output was missing"
    );
    ensure!(
        snapshot["output_identity"] == initial["output_identity"]
            || (snapshot["output_identity"].is_null() && snapshot["audio_eof"] == true),
        "Continuous movie replaced or lost its pinned audio output"
    );
    Ok(())
}

impl LongVideoSmoke {
    pub(super) fn from_env(smoke: bool, map: bool) -> Result<Option<Self>> {
        let value = std::env::var("RA2_EDITOR_PREVIEW_VIDEO_LONG").unwrap_or_default();
        if value.is_empty() || value == "0" {
            return Ok(None);
        }
        validate_mode(&value, smoke, map)?;
        Ok(Some(Self::new(Instant::now())))
    }
    fn new(now: Instant) -> Self {
        Self {
            phase: 0,
            since: now,
            started: now,
            play_started: None,
            sampled: now,
            initialization_stage: None,
            original_viewport_size: None,
            progress: Progress::new(now),
            minimize: minimize::MinimizeProbe::default(),
            callback: None,
            callback_verified: false,
            identity: None,
            capture_midpoint: false,
            midpoint_saved: false,
            textures: vec![],
            output_released: None,
            directory: None,
            report: json!({"passed":false,"mode":"independent-installed-long-video",
                "movie":MOVIE,"samples":[],"captures":[],
                "scope":"One installed BIK from frame zero through actual EOF, controlled native minimization/resume, output queue capacities and observed owner release; not source/seek endurance or a GPU allocator leak proof",
                "interaction":"Production egui pointer input; zero gain, no human listening",
                "human_listening_performed":false}),
        }
    }
    fn save(&self) -> Result<()> {
        if let Some(directory) = &self.directory {
            std::fs::write(
                directory.join("video-long-report.json"),
                serde_json::to_vec_pretty(&self.report)?,
            )?;
        }
        Ok(())
    }
    fn sample(&mut self, snapshot: Value, event: &str) -> Result<()> {
        self.report["samples"].as_array_mut().unwrap().push(json!({
            "elapsed_seconds":self.started.elapsed().as_secs_f64(),
            "play_seconds":self.play_started.map(|started|started.elapsed().as_secs_f64()),
            "event":event,"snapshot":snapshot}));
        self.sampled = Instant::now();
        self.save()
    }
    fn observe_initialization(&mut self, snapshot: &Value) -> Result<()> {
        let stage = Browser::smoke_video_initialization_stage(snapshot);
        self.report["initialization_wait"] = stage.into();
        if self.initialization_stage != Some(stage)
            || self.sampled.elapsed() >= Duration::from_secs(1)
        {
            self.initialization_stage = Some(stage);
            self.sample(snapshot.clone(), "initializing")?;
        }
        Ok(())
    }

    fn phase(&mut self, next: u8) {
        self.phase = next;
        self.since = Instant::now();
    }
    fn capture(
        &mut self,
        browser: &Browser,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        name: &str,
        paused: bool,
    ) -> Result<()> {
        let path = self
            .directory
            .as_ref()
            .context("Long video output missing")?
            .join(name);
        let evidence = if paused {
            browser.smoke_video_window(ctx, image, &path, false)?
        } else {
            let rgba: Vec<_> = image
                .pixels()
                .iter()
                .flat_map(|pixel| pixel.to_array())
                .collect();
            let [width, height] = image.resolution();
            image::save_buffer(
                &path,
                &rgba,
                u32::try_from(width)?,
                u32::try_from(height)?,
                image::ColorType::Rgba8,
            )?;
            json!({"screenshot":path,"scope":"Live window; capture delivery may follow the requested sample by several frames"})
        };
        self.report["captures"]
            .as_array_mut()
            .unwrap()
            .push(evidence);
        Ok(())
    }
    fn tick(&mut self, browser: &mut Browser, ctx: &egui::Context) -> Result<bool> {
        let snapshot = browser.smoke_video_snapshot();
        if self.phase == 0 {
            // Preserve the current wait even on the tick that expires the gate.
            // This diagnoses loading vs decoding vs presentation, not the
            // unobserved execution stage of the primary resource worker.
            self.observe_initialization(&snapshot)?;
        }
        ensure!(
            self.started.elapsed() < Duration::from_secs(420),
            "Long video total watchdog expired"
        );
        ensure!(
            self.since.elapsed()
                < if self.phase == 3 {
                    Duration::from_secs(330)
                } else {
                    Duration::from_secs(60)
                },
            "Long video phase {} stalled{}",
            self.phase,
            if self.phase == 0 {
                format!(
                    ": waiting for {}",
                    self.initialization_stage.unwrap_or("unknown")
                )
            } else {
                String::new()
            }
        );
        if (self.phase <= 4 || (7..=10).contains(&self.phase)) && snapshot["view"] == true {
            healthy(&snapshot)?;
        }
        if (1..=4).contains(&self.phase) || (7..=10).contains(&self.phase) {
            verify_identity(
                self.identity.as_ref().context("Missing pinned identity")?,
                &snapshot,
            )?;
        }
        match self.phase {
            0 if browser.smoke_video_ready()? => {
                ensure!(
                    snapshot["resolved_name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(MOVIE))
                        && snapshot["size"] == json!([800, 600])
                        && snapshot["frames"] == FRAMES
                        && snapshot["fps"] == json!([15, 1])
                        && snapshot["frame"] == 0
                        && snapshot["audio_tracks"]
                            .as_u64()
                            .is_some_and(|count| count > 0),
                    "Installed long movie identity changed: {snapshot}"
                );
                ensure!(
                    snapshot["source"]
                        .as_str()
                        .is_some_and(|source| source.eq_ignore_ascii_case("movmd03.mix")),
                    "Long movie did not resolve from installed movmd03.mix: {}",
                    snapshot["source"]
                );
                browser.smoke_video_silent()?;
                self.identity = Some(browser.smoke_video_snapshot());
                self.output_released = browser.smoke_video_output_release_probe();
                self.sample(browser.smoke_video_snapshot(), "loaded-paused-zero")?;
                crate::screen_capture::request(ctx);
                self.phase(1);
            }
            1 => {
                if let Some(image) = crate::screen_capture::take(ctx) {
                    self.capture(browser, ctx, &image, "video-long-first-window.png", true)?;
                    self.original_viewport_size = Some(ctx.viewport_rect().size());
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(900., 600.)));
                    self.phase(8);
                }
            }
            8 if self.since.elapsed() >= Duration::from_millis(300)
                && viewport_size_matches(ctx.viewport_rect().size(), egui::vec2(900., 600.)) =>
            {
                crate::screen_capture::request(ctx);
                self.phase(9);
            }
            9 => {
                if let Some(image) = crate::screen_capture::take(ctx) {
                    self.capture(browser, ctx, &image, "video-long-compact-window.png", true)?;
                    self.report["compact_viewport_points"] = json!([900, 600]);
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(
                        self.original_viewport_size
                            .context("Original viewport size missing")?,
                    ));
                    self.phase(10);
                }
            }
            10 if self.since.elapsed() >= Duration::from_millis(300)
                && self.original_viewport_size.is_some_and(|size| {
                    viewport_size_matches(ctx.viewport_rect().size(), size)
                }) =>
            {
                self.sample(snapshot, "viewport-restored-before-playback")?;
                self.phase(2);
            }
            2 => {
                if snapshot["playing"] == true && !Browser::smoke_video_input_pending(ctx) {
                    let now = Instant::now();
                    self.play_started = Some(now);
                    self.progress = Progress::new(now);
                    self.phase(3);
                } else if !Browser::smoke_video_input_pending(ctx)
                    && self.callback.is_none()
                    && browser.smoke_video_click(ctx, tr!(common.play))
                {
                    self.callback = Some(PlaybackProbe::new(&snapshot, Instant::now())?);
                }
            }
            3 => {
                let elapsed = self
                    .play_started
                    .context("Playback never started")?
                    .elapsed();
                self.minimize
                    .tick(ctx, &snapshot, elapsed, &mut self.report)?;
                if completed(&snapshot, elapsed)? {
                    ensure!(
                        self.minimize.completed(),
                        "Native minimization was not verified"
                    );
                    ensure!(
                        self.callback_verified && self.midpoint_saved,
                        "Long movie is missing live callback or midpoint evidence"
                    );
                    self.report["play_elapsed_seconds"] = elapsed.as_secs_f64().into();
                    self.report["max_observed_clock_picture_gap_seconds"] =
                        self.progress.max_gap.into();
                    self.sample(snapshot, "transport-eof")?;
                    self.phase(7);
                } else {
                    self.progress.observe(&snapshot, Instant::now())?;
                    if !self.callback_verified {
                        self.callback_verified = self
                            .callback
                            .as_mut()
                            .context("Play click was not observed")?
                            .observe(&snapshot, Instant::now())?;
                    }
                    if self.output_released.is_none() {
                        self.output_released = browser.smoke_video_output_release_probe();
                    }
                    if let Some(texture) = browser.smoke_video_texture()
                        && !self.textures.contains(&texture)
                    {
                        self.textures.push(texture);
                    }
                    if snapshot["frame"].as_u64().unwrap_or(0) >= FRAMES / 2
                        && !self.capture_midpoint
                    {
                        crate::screen_capture::request(ctx);
                        self.capture_midpoint = true;
                    }
                    if self.capture_midpoint
                        && !self.midpoint_saved
                        && let Some(image) = crate::screen_capture::take(ctx)
                    {
                        self.capture(
                            browser,
                            ctx,
                            &image,
                            "video-long-midpoint-window.png",
                            false,
                        )?;
                        self.midpoint_saved = true;
                    }
                    if self.sampled.elapsed() >= Duration::from_secs(1) {
                        self.sample(snapshot, "playing")?;
                    }
                }
            }
            7 if final_picture_uploaded(&snapshot) => {
                self.sample(snapshot, "actual-eof")?;
                crate::screen_capture::request(ctx);
                self.phase(4);
            }
            4 => {
                if let Some(image) = crate::screen_capture::take(ctx) {
                    self.capture(browser, ctx, &image, "video-long-eof-window.png", true)?;
                    browser.smoke_open("gi.shp", 0);
                    self.phase(5);
                }
            }
            5 if snapshot["view"] == false && snapshot["request_pending"] == false => {
                if let Some(error) = snapshot["error"].as_str() {
                    anyhow::bail!("Release resource failed: {error}");
                }
                if !Browser::smoke_video_textures_released(ctx, &self.textures)
                    || !self
                        .output_released
                        .as_ref()
                        .is_some_and(|released| released())
                {
                    return Ok(false);
                }
                let restored = browser.smoke_probe()?.context("Restored SHP not ready")?;
                ensure!(
                    restored["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case("gi.shp")),
                    "Long video did not restore the requested SHP"
                );
                self.report["released_output_shared_owner"] = true.into();
                self.report["released_texture_ids"] = self.textures.len().into();
                self.report["restored"] = restored;
                self.sample(snapshot, "released-and-restored-shp")?;
                self.phase(6);
            }
            6 if self.since.elapsed() >= Duration::from_secs(3) => {
                self.report["passed"] = true.into();
                self.report["callback_advanced"] = self.callback_verified.into();
                self.report["elapsed_seconds"] = self.started.elapsed().as_secs_f64().into();
                self.save()?;
                return Ok(true);
            }
            _ => {}
        }
        Ok(false)
    }
}
// Accept fractional native-DPI rounding, but not the previous viewport size.
fn viewport_size_matches(actual: egui::Vec2, expected: egui::Vec2) -> bool {
    (actual.x - expected.x).abs() <= 2. && (actual.y - expected.y).abs() <= 2.
}

// Upload acknowledgement is distinct from transport EOF. A hidden viewport
// can finish decoding/audio before its final picture has entered a UI pass.
fn final_picture_uploaded(snapshot: &Value) -> bool {
    snapshot["texture"] == true
        && snapshot["transport"]["upload_pending"].is_null()
        && snapshot["transport"]["uploaded_frame"].as_u64() == Some(FRAMES - 1)
        && !snapshot["generation"].is_null()
        && snapshot["transport"]["uploaded_generation"] == snapshot["generation"]
}

fn validate_mode(value: &str, smoke: bool, map: bool) -> Result<()> {
    ensure!(
        value == "1" && smoke && !map,
        "Long video smoke requires value 1, --smoke-test, and no map"
    );
    Ok(())
}

impl EditorApp {
    pub(super) fn smoke_begin_long_video(&mut self) -> Result<()> {
        ensure!(
            !self.selection.directory.as_os_str().is_empty(),
            "Long video smoke needs --game-dir"
        );
        let source = PreviewSource {
            directory: self.selection.directory.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            // Directory mode has no applied map revision; the backend computes it.
            revision: String::new(),
        };
        self.smoke.smoke_source = Some(source.clone());
        self.browser.smoke_mount_source(source);
        self.browser.smoke_open(MOVIE, 0);
        if let Some(state) = &mut self.smoke.preview_video_long {
            // Phase zero measures the submitted load, not app construction.
            state.phase(0);
        }
        Ok(())
    }
    pub(super) fn smoke_long_video(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.smoke.preview_video_long.take() else {
            return;
        };
        let result = (|| -> Result<bool> {
            if state.directory.is_none() {
                let directory = self
                    .smoke
                    .smoke_output
                    .as_ref()
                    .context("Long video output missing")?
                    .join("native-video-long");
                std::fs::create_dir_all(&directory)?;
                state.directory = Some(directory);
                state.report["started_unix_seconds"] = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_secs_f64()
                    .into();
                let adapter = self.gpu.adapter.get_info();
                state.report["gpu"] =
                    json!({"name":adapter.name,"backend":format!("{:?}",adapter.backend)});
                state.save()?;
            }
            ensure!(
                self.smoke.smoke_source.as_ref() == Some(&self.browser.smoke_current_source()?),
                "Long video resource mount changed during acceptance"
            );
            state.tick(&mut self.browser, ctx)
        })();
        self.smoke.preview_video_long = Some(state);
        match result {
            Ok(true) => self.finish_smoke(ctx, Ok(())),
            Err(error) => self.finish_smoke(ctx, Err(error)),
            Ok(false) => ctx.request_repaint_after(Duration::from_millis(10)),
        }
    }
    pub(super) fn smoke_long_video_failure(&mut self, error: &str) {
        if let Some(state) = &mut self.smoke.preview_video_long {
            state.report["passed"] = false.into();
            state.report["error"] = error.into();
            state.report["failed_phase"] = state.phase.into();
            let snapshot = self.browser.smoke_video_snapshot();
            if state.phase == 0 {
                state.report["initialization_wait"] =
                    Browser::smoke_video_initialization_stage(&snapshot).into();
            }
            state.report["last_snapshot"] = snapshot;
            let _ = state.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot(frame: u64, seconds: f64) -> Value {
        json!({"view":true,"failed":false,"error":null,
        "audio_error":null,"frame":frame,"seconds":seconds,"fps":[15,1],"playing":true,
        "device":{"error":null,"finished":false},"output_queue":{"retained_bytes":0,
        "packets":0,"byte_limit":8388608,"packet_limit":32}})
    }
    #[test]
    fn independent_mode_rejects_missing_smoke_map_and_other_values() {
        assert!(validate_mode("1", true, false).is_ok());
        for (value, smoke, map) in [("2", true, false), ("1", false, false), ("1", true, true)] {
            assert!(validate_mode(value, smoke, map).is_err());
        }
    }
    #[test]
    fn nonfinal_pause_cannot_be_eof() {
        let mut value = snapshot(17, 1.2);
        value["playing"] = false.into();
        assert!(completed(&value, Duration::from_secs(240)).is_err());
    }
    #[test]
    fn final_picture_requires_audio_consumption_and_real_elapsed_time() {
        let mut value = snapshot(FRAMES - 1, DURATION);
        value["playing"] = false.into();
        value["reached"] = true.into();
        value["texture"] = true.into();
        value["decode_pending"] = Value::Null;
        assert!(completed(&value, Duration::from_secs(240)).is_err());
        value["audio_eof"] = true.into();
        value["decoder_at_end"] = true.into();
        value["batch_pcm_packets"] = 0.into();
        value["warmup"] = Value::Null;
        value["request_pending"] = false.into();
        assert!(completed(&value, Duration::from_secs(2)).is_err());
        assert!(completed(&value, Duration::from_secs(240)).unwrap());
    }
    #[test]
    fn output_limits_use_retained_capacity_and_packet_count() {
        let mut value = snapshot(0, 0.);
        assert!(healthy(&value).is_ok());
        value["output_queue"]["retained_bytes"] = 8388609u64.into();
        assert!(healthy(&value).is_err());
        value["output_queue"]["retained_bytes"] = 0.into();
        value["output_queue"]["packets"] = 33.into();
        assert!(healthy(&value).is_err());
    }
    #[test]
    fn progressing_audio_cannot_hide_stalled_pictures() {
        let start = Instant::now();
        let mut progress = Progress::new(start);
        assert!(progress.observe(&snapshot(0, 0.1), start).is_ok());
        assert!(
            progress
                .observe(&snapshot(0, 10.), start + Duration::from_secs(10))
                .is_err()
        );
    }
    #[test]
    fn sustained_clock_gap_fails_and_transient_gap_can_recover() {
        let start = Instant::now();
        let mut progress = Progress::new(start);
        assert!(progress.observe(&snapshot(15, 2.), start).is_ok());
        assert!(
            progress
                .observe(&snapshot(30, 3.), start + Duration::from_secs(9))
                .is_ok()
        );
        assert!(
            progress
                .observe(&snapshot(31, 3.1), start + Duration::from_secs(10))
                .is_err()
        );
        let mut progress = Progress::new(start);
        progress.observe(&snapshot(15, 2.), start).unwrap();
        progress
            .observe(&snapshot(30, 2.05), start + Duration::from_secs(2))
            .unwrap();
        assert!(progress.bad_gap.is_none());
    }
    #[test]
    fn terminal_clock_cannot_regress_or_skip_decoder_end() {
        let mut value = snapshot(FRAMES - 1, DURATION);
        value["playing"] = false.into();
        value["reached"] = true.into();
        value["texture"] = true.into();
        value["decode_pending"] = Value::Null;
        value["audio_eof"] = true.into();
        value["decoder_at_end"] = true.into();
        value["batch_pcm_packets"] = 0.into();
        value["warmup"] = Value::Null;
        value["request_pending"] = false.into();
        assert!(completed(&value, Duration::from_secs(240)).unwrap());
        value["seconds"] = 0.into();
        assert!(completed(&value, Duration::from_secs(240)).is_err());
        value["seconds"] = DURATION.into();
        value["decoder_at_end"] = false.into();
        assert!(completed(&value, Duration::from_secs(240)).is_err());
    }
    #[test]
    fn continuous_identity_rejects_replaced_track_generation_and_output() {
        let initial = json!({"name":MOVIE,"resolved_name":MOVIE,"source":"movmd03.mix",
            "size":[800,600],"frames":FRAMES,"fps":[15,1],"audio_tracks":1,"track":0,
            "audio_sample_rate":44100,"generation":1,"output_identity":123,"audio_eof":false});
        assert!(verify_identity(&initial, &initial).is_ok());
        for key in ["generation", "track", "output_identity"] {
            let mut changed = initial.clone();
            changed[key] = 999.into();
            assert!(verify_identity(&initial, &changed).is_err());
        }
        let mut ended = initial.clone();
        ended["output_identity"] = Value::Null;
        assert!(verify_identity(&initial, &ended).is_err());
        ended["audio_eof"] = true.into();
        assert!(verify_identity(&initial, &ended).is_ok());
    }
}

#[cfg(test)]
mod presentation_tests {
    use super::*;

    #[test]
    fn viewport_resize_gate_requires_both_dimensions() {
        let compact = egui::vec2(900., 600.);
        assert!(viewport_size_matches(compact, compact));
        assert!(viewport_size_matches(egui::vec2(899.5, 600.5), compact));
        assert!(!viewport_size_matches(egui::vec2(1280., 800.), compact));
        assert!(!viewport_size_matches(egui::vec2(900., 800.), compact));
        assert!(!viewport_size_matches(egui::vec2(f32::NAN, 600.), compact));
    }

    #[test]
    fn eof_presentation_requires_the_current_generation_final_upload() {
        let mut snapshot = json!({"texture":true,"generation":4,"transport":{
            "upload_pending":null,"uploaded_frame":FRAMES-1,"uploaded_generation":4
        }});
        assert!(final_picture_uploaded(&snapshot));
        snapshot["transport"]["upload_pending"] = (FRAMES - 1).into();
        assert!(!final_picture_uploaded(&snapshot));
        snapshot["transport"]["upload_pending"] = Value::Null;
        snapshot["transport"]["uploaded_frame"] = (FRAMES - 2).into();
        assert!(!final_picture_uploaded(&snapshot));
        snapshot["transport"]["uploaded_frame"] = (FRAMES - 1).into();
        snapshot["transport"]["uploaded_generation"] = 3.into();
        assert!(!final_picture_uploaded(&snapshot));
        snapshot["transport"]["uploaded_generation"] = 4.into();
        snapshot["texture"] = false.into();
        assert!(!final_picture_uploaded(&snapshot));
    }
}

#[cfg(test)]
mod initialization_tests {
    use super::*;

    #[test]
    fn phase_zero_records_wait_transitions_and_periodic_pending_samples() {
        let mut state = LongVideoSmoke::new(Instant::now());
        let loading = json!({"view":false,"request_pending":true,"canvas":true,"error":null});
        state.observe_initialization(&loading).unwrap();
        state.observe_initialization(&loading).unwrap();
        assert_eq!(state.report["samples"].as_array().unwrap().len(), 1);
        state.sampled = Instant::now() - Duration::from_secs(2);
        state.observe_initialization(&loading).unwrap();
        state
            .observe_initialization(&json!({"view":true,"reached":false}))
            .unwrap();
        state
            .observe_initialization(&json!({"view":true,"reached":true,"texture":false}))
            .unwrap();
        assert_eq!(state.report["initialization_wait"], "uploading");
        assert_eq!(state.report["samples"].as_array().unwrap().len(), 4);
        assert!(
            state.report["samples"]
                .as_array()
                .unwrap()
                .iter()
                .all(|sample| {
                    sample["event"] == "initializing" && sample["play_seconds"].is_null()
                })
        );
        assert_eq!(state.report["passed"], false);
        assert!(state.report["captures"].as_array().unwrap().is_empty());
        assert_eq!(state.phase, 0);
    }

    #[test]
    fn phase_zero_timeout_records_loading_before_returning_error() {
        let ctx = egui::Context::default();
        let mut browser = Browser::new(ctx.clone(), None, &Default::default()).unwrap();
        browser.smoke_mount_source(PreviewSource {
            directory: PathBuf::from("video-initialization-test-only"),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        });
        browser.smoke_open(MOVIE, 0);
        let mut state = LongVideoSmoke::new(Instant::now());
        state.since = Instant::now() - Duration::from_secs(61);
        let error = state.tick(&mut browser, &ctx).unwrap_err();
        assert!(error.to_string().contains("waiting for loading"));
        assert_eq!(state.report["initialization_wait"], "loading");
        assert_eq!(
            state.report["samples"][0]["snapshot"]["request_pending"],
            true
        );
        assert_eq!(state.report["samples"][0]["snapshot"]["view"], false);
        assert_eq!(state.report["passed"], false);
    }
}
