//! Opt-in P7 native-window movie acceptance after the P6 sequence.
use super::*;
use crate::asset_preview::Browser;
use ra2_map_assets::{map_resources::ResourcePath, preview::PreviewSource};
use serde_json::{Value, json};
use std::{io::Read, path::Path};

const FIRST_STAGE: u8 = 78;
const LAST_STAGE: u8 = 86;
const WEBM_NAME: &str = "editor-smoke-core-solid-sine.webm";
const WEBM_FIXTURE: &str =
    "D:/.cargo/git/checkouts/vera20k-1730dfff676ea3ac/d95a671/tests/fixtures/webm/solid_sine.webm";

pub(super) struct VideoSmoke {
    directory: PathBuf,
    source: PreviewSource,
    first_source: PreviewSource,
    first_bik: String,
    webm_source: PreviewSource,
    phase: u8,
    started_frame: u64,
    seek_frame: usize,
    seek_seconds: f64,
    generation: Option<u64>,
    playback_probe: Option<PlaybackProbe>,
    textures: Vec<egui::TextureId>,
    report: Value,
}

/// Evidence for a normal Play, never for paused, muted, or replaced resources.
/// Two live callback snapshots are required: a seek's nonzero initial cursor
/// alone does not prove that any samples reached the output callback.
pub(super) struct PlaybackProbe {
    initial: Value,
    started_at: Instant,
    generation: Option<u64>,
    cursor: Option<f64>,
    audio_required: bool,
}

impl PlaybackProbe {
    pub(super) fn new(snapshot: &Value, now: Instant) -> Result<Self> {
        let tracks = snapshot["audio_tracks"]
            .as_u64()
            .context("Normal movie playback has no audio-track metadata")?;
        let track = snapshot
            .get("track")
            .context("Normal movie playback has no track selection metadata")?;
        ensure!(
            (tracks == 0 && track.is_null()) || (tracks != 0 && track.as_u64().is_some()),
            "Normal movie playback must select audio unless the movie has no tracks"
        );
        Ok(Self {
            initial: snapshot.clone(),
            started_at: now,
            generation: None,
            cursor: None,
            audio_required: tracks != 0,
        })
    }

    pub(super) fn observe(&mut self, snapshot: &Value, now: Instant) -> Result<bool> {
        ensure!(
            snapshot["view"] == true
                && snapshot["request_pending"] == false
                && snapshot["playing"] == true,
            "Normal movie playback lost its active view"
        );
        for key in ["resolved_name", "source", "audio_tracks", "track"] {
            ensure!(
                snapshot.get(key).is_some() && snapshot[key] == self.initial[key],
                "Normal movie playback changed {key} before callback verification"
            );
        }
        if let Some(generation) = self.generation {
            ensure!(
                snapshot["generation"].as_u64() == Some(generation),
                "Normal movie playback changed decoder generation during callback verification"
            );
        }
        ensure!(
            snapshot.get("audio_error").is_some_and(Value::is_null),
            "Normal movie playback fell back after an audio error: {}",
            snapshot["audio_error"]
        );
        if !self.audio_required {
            // A genuinely trackless movie uses the wall clock and no device.
            // A selected track disappearing above is not this exception.
            return Ok(true);
        }
        let device = &snapshot["device"];
        if device.is_object() {
            ensure!(
                device.get("error").is_some_and(Value::is_null),
                "Normal movie playback device failed: {}",
                device["error"]
            );
        }
        if device["ready"] != true || device["playing"] != true || snapshot["clock"] != "audio" {
            // Opening the device and recovering a temporary underrun may take
            // time, but neither absence nor wall-clock fallback is evidence.
            // Restart the pair so a replacement output's initial cursor cannot
            // be mistaken for progress from the previous output.
            self.cursor = None;
        } else {
            // Play may first rebuild PCM discarded while paused. Bind the
            // decoder generation only once a live callback can be observed.
            self.generation = Some(
                snapshot["generation"]
                    .as_u64()
                    .context("Normal movie playback has no decoder generation")?,
            );
            let seconds = device["seconds"]
                .as_f64()
                .filter(|seconds| seconds.is_finite() && *seconds >= 0.)
                .context("Normal movie callback cursor is invalid")?;
            if let Some(previous) = self.cursor {
                ensure!(
                    seconds >= previous,
                    "Normal movie callback cursor regressed"
                );
                if seconds > previous {
                    return Ok(true);
                }
            } else {
                self.cursor = Some(seconds);
            }
        }
        ensure!(
            now.saturating_duration_since(self.started_at) < Duration::from_secs(10),
            "Normal movie playback never proved a ready audio callback advancing: {snapshot}"
        );
        Ok(false)
    }
}

/// Normal playback must track the picture clock, not only consume audio.
pub(super) fn picture_clock_gap(snapshot: &Value) -> Result<(f64, f64)> {
    let fps_num = snapshot["fps"][0]
        .as_u64()
        .filter(|fps| *fps > 0)
        .context("Missing video frame-rate numerator")?;
    let fps_den = snapshot["fps"][1]
        .as_u64()
        .filter(|fps| *fps > 0)
        .context("Missing video frame-rate denominator")?;
    let frame = snapshot["frame"]
        .as_u64()
        .context("Missing video frame index")?;
    let seconds = snapshot["seconds"]
        .as_f64()
        .filter(|seconds| seconds.is_finite())
        .context("Missing finite playback clock")?;
    let period = fps_den as f64 / fps_num as f64;
    Ok((seconds - frame as f64 * period, 2. * period))
}

pub(super) fn verify_paused_seek_audio_origin(snapshot: &Value) -> Result<()> {
    if snapshot["audio_tracks"] == 0 && snapshot["track"].is_null() {
        return Ok(());
    }
    let rate = snapshot["audio_sample_rate"]
        .as_u64()
        .filter(|rate| *rate > 0)
        .context("Missing selected audio sample rate")?;
    let target = snapshot["seconds"]
        .as_f64()
        .filter(|seconds| seconds.is_finite())
        .context("Missing paused seek clock")?;
    let origin = snapshot["device"]["seconds"]
        .as_f64()
        .filter(|seconds| seconds.is_finite())
        .context("Paused seek has no queued soundtrack")?;
    ensure!(
        snapshot["playing"] == false && snapshot["device"]["playing"] == false,
        "Seek origin must be verified before playback"
    );
    let expected = (target * rate as f64).ceil() / rate as f64;
    ensure!(
        (origin - expected).abs() <= 1e-9,
        "Seek skipped overlapping audio: queued origin {origin}, target {expected}"
    );
    Ok(())
}

impl VideoSmoke {
    fn new(directory: &Path, base: &PreviewSource) -> Result<Self> {
        let directory = directory.canonicalize()?.join("native-video");
        std::fs::create_dir(&directory)?;
        let mut source = base.clone();
        source.revision.clear();
        let first_source = match std::env::var_os("RA2_EDITOR_PREVIEW_VIDEO_BIK_ROOT") {
            Some(root) => PreviewSource {
                directory: PathBuf::from(root).canonicalize()?,
                resources: None,
                ..source.clone()
            },
            None => source.clone(),
        };
        let first_bik = std::env::var("RA2_EDITOR_PREVIEW_VIDEO_BIK")
            .unwrap_or_else(|_| "EA_WWLOGO.BIK".into());
        ensure!(
            first_bik.rsplit_once('.').is_some_and(
                |(name, extension)| !name.is_empty() && extension.eq_ignore_ascii_case("bik")
            ),
            "Native video fixture must have a BIK resource name"
        );
        let overlay = directory.join("core-webm-fixture");
        std::fs::create_dir(&overlay)?;
        let origin = std::env::var_os("RA2_EDITOR_PREVIEW_VIDEO_WEBM_FIXTURE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(WEBM_FIXTURE));
        // A separately mounted, explicitly labelled fixture. Never write into
        // the installation or interpret the sample as a retail WebM asset.
        let file = std::fs::File::open(&origin)
            .with_context(|| format!("Open pinned core WebM fixture {}", origin.display()))?;
        let mut bytes = Vec::new();
        file.take(1024 * 1024 + 1).read_to_end(&mut bytes)?;
        ensure!(
            !bytes.is_empty() && bytes.len() <= 1024 * 1024,
            "WebM fixture size exceeds 1 MiB"
        );
        std::fs::write(overlay.join(WEBM_NAME), &bytes)?;
        let mut webm_source = source.clone();
        webm_source
            .resources
            .get_or_insert_with(Default::default)
            .high_priority
            .insert(0, ResourcePath::map(overlay.clone()));
        let report = json!({"passed":false,"stage_range":[FIRST_STAGE,LAST_STAGE],"completed_stages":0,
            "game_directory":source.directory,"mounted_resources":source.resources,
            "bik_files":[first_bik,"RA2TS_L.BIK","RA2TS_S.BIK"],"first_bik_directory":first_source.directory,
            "webm_fixture":{"origin":origin,"overlay":overlay,"name":WEBM_NAME,"bytes":bytes.len(),
                "provenance":"Locked VERA20k ffmpeg-generated AV1/Opus test fixture",
                "retail_asset":false,"expected_rgb":[48,128,192],"size":[32,16],"frames":10},
            "output_gain":0.0,"human_listening_performed":false,
            "control_delivery":{"play_pause_frame_steps_and_mute":"Synthetic pointer events through production egui controls",
                "absolute_seek":"Production VideoView::seek used by the frame slider; stage 80 resumes from target and verifies forward frame/clock progression"},
            "release_scope":"Browser session/output ownership and observed egui movie texture metadata",
            "captures":{},"transport":{}});
        let state = Self {
            directory,
            source,
            first_source,
            first_bik,
            webm_source,
            phase: 0,
            started_frame: 0,
            seek_frame: 0,
            seek_seconds: 0.,
            generation: None,
            playback_probe: None,
            textures: Vec::new(),
            report,
        };
        state.save()?;
        Ok(state)
    }

    fn save(&self) -> Result<()> {
        std::fs::write(
            self.directory.join("video-report.json"),
            serde_json::to_vec_pretty(&self.report)?,
        )?;
        Ok(())
    }

    fn remember(&mut self, browser: &Browser) {
        if let Some(texture) = browser.smoke_video_texture()
            && !self.textures.contains(&texture)
        {
            self.textures.push(texture);
        }
    }

    fn verify_playback(&mut self, snapshot: &mut Value) -> Result<bool> {
        let probe = self
            .playback_probe
            .as_mut()
            .context("Normal movie playback probe was not started")?;
        let verified = probe.observe(snapshot, Instant::now())?;
        if verified {
            let (gap, tolerance) = picture_clock_gap(snapshot)?;
            if !(-0.000_001..=tolerance).contains(&gap) {
                ensure!(
                    probe.started_at.elapsed() < Duration::from_secs(10),
                    "Movie clock did not converge with picture: gap {gap} s, tolerance {tolerance} s"
                );
                return Ok(false);
            }
            snapshot["av_gap_seconds"] = json!(gap);
            snapshot["av_tolerance_seconds"] = json!(tolerance);
            snapshot["normal_playback_verified"] = true.into();
            snapshot["audio_callback_start_seconds"] = json!(probe.cursor);
            snapshot["audio_callback_required"] = probe.audio_required.into();
        }
        Ok(verified)
    }

    fn probe(
        &mut self,
        ctx: &egui::Context,
        stage: u8,
        browser: &mut Browser,
    ) -> Result<Option<Value>> {
        self.remember(browser);
        if stage == LAST_STAGE {
            let Some(mut raw) = browser.smoke_probe()? else {
                return Ok(None);
            };
            let snapshot = browser.smoke_video_snapshot();
            ensure!(
                snapshot["view"] == false,
                "Video view retained after raw restore"
            );
            ensure!(
                raw["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("gi.shp")),
                "P7 raw restore did not select gi.shp"
            );
            if !Browser::smoke_video_textures_released(ctx, &self.textures) {
                ctx.request_repaint_after(Duration::from_millis(20));
                return Ok(None);
            }
            raw["video_ownership_released"] = true.into();
            raw["observed_movie_textures_released"] = self.textures.len().into();
            return Ok(Some(raw));
        }
        let mut snapshot = browser.smoke_video_snapshot();
        if let Some(error) = snapshot["error"].as_str() {
            anyhow::bail!("P7 movie error: {error}");
        }
        if snapshot["view"] != true || snapshot["request_pending"] == true {
            return Ok(None);
        }
        if stage == 79 {
            match self.phase {
                0 => {
                    if !browser.smoke_video_ready()? {
                        return Ok(None);
                    }
                    browser.smoke_video_silent()?;
                    self.started_frame =
                        snapshot["frame"].as_u64().context("Movie frame missing")?;
                    if browser.smoke_video_click(ctx, tr!(common.play)) {
                        self.playback_probe = Some(PlaybackProbe::new(&snapshot, Instant::now())?);
                        self.phase = 1
                    }
                }
                1 => {
                    if !Browser::smoke_video_input_pending(ctx)
                        && snapshot["playing"] == true
                        && self.verify_playback(&mut snapshot)?
                        && snapshot["frame"]
                            .as_u64()
                            .is_some_and(|frame| frame > self.started_frame)
                    {
                        self.report["transport"]["playing"] = snapshot;
                        if browser.smoke_video_click(ctx, tr!(common.pause)) {
                            self.phase = 2
                        }
                    }
                }
                2 => {
                    if !Browser::smoke_video_input_pending(ctx) && browser.smoke_video_ready()? {
                        ensure!(
                            snapshot["frame"]
                                .as_u64()
                                .is_some_and(|frame| frame > self.started_frame),
                            "Movie play did not advance the displayed frame"
                        );
                        self.report["transport"]["paused"] = snapshot.clone();
                        return Ok(Some(snapshot));
                    }
                }
                _ => unreachable!(),
            }
            ctx.request_repaint_after(Duration::from_millis(10));
            return Ok(None);
        }
        if stage == 80 {
            match self.phase {
                0 => {
                    if !browser.smoke_video_ready()? {
                        return Ok(None);
                    }
                    let frames = snapshot["frames"]
                        .as_u64()
                        .context("Movie frame count missing")?
                        as usize;
                    ensure!(frames >= 4, "Real BIK fixture needs at least four frames");
                    self.seek_frame = frames / 2;
                    self.generation = snapshot["generation"].as_u64();
                    browser.smoke_video_seek(self.seek_frame)?;
                    self.phase = 1;
                    return Ok(None);
                }
                1 => {
                    if !browser.smoke_video_ready()? {
                        return Ok(None);
                    }
                    ensure!(
                        snapshot["frame"].as_u64() == Some(self.seek_frame as u64),
                        "Nonzero movie seek missed target"
                    );
                    ensure!(
                        snapshot["generation"].as_u64() != self.generation,
                        "Nonzero seek reused old generation"
                    );
                    verify_paused_seek_audio_origin(&snapshot)?;
                    snapshot["seek_audio_origin_verified"] = true.into();
                    self.seek_seconds = snapshot["seconds"].as_f64().unwrap_or(0.);
                    self.started_frame = self.seek_frame as u64;
                    self.report["transport"]["nonzero_seek_paused"] = snapshot.clone();
                    if browser.smoke_video_click(ctx, tr!(common.play)) {
                        self.playback_probe = Some(PlaybackProbe::new(&snapshot, Instant::now())?);
                        self.phase = 2;
                    }
                    return Ok(None);
                }
                2 => {
                    if !Browser::smoke_video_input_pending(ctx)
                        && snapshot["playing"] == true
                        && self.verify_playback(&mut snapshot)?
                        && snapshot["frame"]
                            .as_u64()
                            .is_some_and(|frame| frame > self.started_frame)
                    {
                        ensure!(
                            snapshot["seconds"].as_f64().unwrap_or(-1.) >= self.seek_seconds,
                            "Movie clock moved backward after nonzero seek"
                        );
                        self.report["transport"]["nonzero_seek_resumed"] = snapshot.clone();
                        if browser.smoke_video_click(ctx, tr!(common.pause)) {
                            self.phase = 3;
                        }
                    }
                    ctx.request_repaint_after(Duration::from_millis(10));
                    return Ok(None);
                }
                3 => {
                    if Browser::smoke_video_input_pending(ctx) || !browser.smoke_video_ready()? {
                        return Ok(None);
                    }
                    let resumed = &self.report["transport"]["nonzero_seek_resumed"];
                    ensure!(
                        resumed["frame"].as_u64().unwrap_or(0) > self.seek_frame as u64,
                        "Movie did not advance after resuming from the seek target"
                    );
                    ensure!(
                        snapshot["frame"].as_u64().unwrap_or(0)
                            >= resumed["frame"].as_u64().unwrap_or(u64::MAX),
                        "Displayed movie frame regressed after the seek-resume pause"
                    );
                    ensure!(
                        snapshot["seconds"].as_f64().unwrap_or(-1.) >= self.seek_seconds,
                        "Paused movie clock regressed behind its seek target"
                    );
                    return Ok(Some(snapshot));
                }
                _ => unreachable!(),
            }
        }
        if stage == 81 {
            if self.phase == 0 {
                if !browser.smoke_video_ready()? {
                    return Ok(None);
                }
                self.generation = snapshot["generation"].as_u64();
                browser.smoke_video_seek(0)?;
                self.phase = 1;
                return Ok(None);
            }
            if self.phase == 1 && browser.smoke_video_ready()? {
                ensure!(snapshot["frame"] == 0, "Backward seek missed frame zero");
                ensure!(
                    snapshot["generation"].as_u64() != self.generation,
                    "Backward seek reused old decoder generation"
                );
                self.report["transport"]["backward_zero"] = snapshot;
                if browser.smoke_video_click(ctx, tr!(common.next_frame)) {
                    self.phase = 2
                }
                return Ok(None);
            }
            if self.phase == 2
                && !Browser::smoke_video_input_pending(ctx)
                && browser.smoke_video_ready()?
            {
                ensure!(
                    snapshot["frame"] == 1,
                    "Production Next frame did not seek to one"
                );
                if browser.smoke_video_click(ctx, tr!(common.previous_frame)) {
                    self.phase = 3
                }
                return Ok(None);
            }
            if self.phase != 3 || Browser::smoke_video_input_pending(ctx) {
                return Ok(None);
            }
        }
        if stage == 82 && self.phase < 2 {
            if !browser.smoke_video_ready()? || Browser::smoke_video_input_pending(ctx) {
                return Ok(None);
            }
            let label = if self.phase == 0 {
                let track = snapshot["track"]
                    .as_u64()
                    .context("BIK fixture has no audio track to mute")?;
                tr!(media.audio_track_index, index = track + 1)
            } else {
                tr!(media.muted).to_string()
            };
            if browser.smoke_video_click(ctx, &label) {
                self.phase += 1;
            }
            ctx.request_repaint_after(Duration::from_millis(20));
            return Ok(None);
        }
        if stage == 82 && Browser::smoke_video_input_pending(ctx) {
            return Ok(None);
        }
        if !browser.smoke_video_ready()? {
            return Ok(None);
        }
        browser.smoke_video_silent()?;
        snapshot = browser.smoke_video_snapshot();
        ensure!(snapshot["volume"] == 0.0, "Movie smoke gain is not zero");
        ensure!(
            snapshot["batch_pcm_bytes"].as_u64().unwrap_or(u64::MAX) <= 8 * 1024 * 1024,
            "Movie UI retains more than one bounded PCM batch"
        );
        match stage {
            78 | 83 | 84 => {
                let expected = match stage {
                    78 => self.first_bik.as_str(),
                    83 => "RA2TS_L.BIK",
                    _ => "RA2TS_S.BIK",
                };
                ensure!(
                    snapshot["resolved_name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(expected)),
                    "Real BIK was replaced or another resource was selected"
                );
                ensure!(snapshot["frame"] == 0, "Movie did not load paused at zero");
                if stage != 78 {
                    ensure!(
                        snapshot["audio_tracks"] == 0,
                        "Installed RA2TS silent fixture changed"
                    );
                    ensure!(
                        snapshot["output_owner"] == false,
                        "Silent BIK retained an output owner"
                    );
                }
            }
            80 => {
                let sought = &self.report["transport"]["nonzero_seek_paused"];
                let resumed = &self.report["transport"]["nonzero_seek_resumed"];
                ensure!(
                    sought["frame"].as_u64() == Some(self.seek_frame as u64),
                    "Nonzero movie seek missed target"
                );
                ensure!(
                    sought["generation"].as_u64() != self.generation,
                    "Nonzero seek reused old generation"
                );
                ensure!(
                    resumed["normal_playback_verified"] == true,
                    "Seek-resume report must retain verified normal playback evidence"
                );
            }
            81 => ensure!(
                snapshot["frame"] == 0,
                "Previous frame did not restore zero"
            ),
            82 => {
                ensure!(
                    snapshot["track"].is_null()
                        && snapshot["output_owner"] == false
                        && snapshot["batch_pcm_bytes"] == 0,
                    "Muted movie retains PCM/output"
                );
            }
            85 => {
                ensure!(
                    snapshot["resolved_name"] == WEBM_NAME
                        && snapshot["size"] == json!([32, 16])
                        && snapshot["frames"] == 10,
                    "Core WebM fixture identity changed"
                );
            }
            _ => anyhow::bail!("Unknown P7 probe stage {stage}"),
        }
        Ok(Some(snapshot))
    }
}

impl EditorApp {
    pub(super) fn smoke_begin_video(&mut self, stage: u8, root: &Path) -> Result<()> {
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("P7 smoke disabled")?;
        ensure!(
            smoke.include_video,
            "P7 requires explicit smoke env value 5"
        );
        if stage == FIRST_STAGE {
            smoke.video = Some(VideoSmoke::new(
                smoke.directory.as_deref().context("P7 output missing")?,
                smoke.base_source.as_ref().context("P7 source missing")?,
            )?);
        }
        let state = smoke.video.as_mut().context("P7 smoke state missing")?;
        state.phase = 0;
        state.playback_probe = None;
        let open = match stage {
            78 => Some((state.first_source.clone(), state.first_bik.as_str())),
            79..=82 => None,
            83 => Some((state.source.clone(), "RA2TS_L.BIK")),
            84 => Some((state.source.clone(), "RA2TS_S.BIK")),
            85 => Some((state.webm_source.clone(), WEBM_NAME)),
            86 => Some((state.source.clone(), "gi.shp")),
            _ => anyhow::bail!("Unknown P7 stage {stage}"),
        };
        if let Some((source, name)) = open {
            self.smoke.smoke_source = Some(source.clone());
            self.browser.smoke_mount_source(source);
            self.browser.smoke_open(name, 0);
        }
        self.smoke.browser_capture = stage;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        if stage == FIRST_STAGE {
            let path = root.join("report.json");
            let mut overall: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            overall["passed"] = false.into();
            overall["native_video_smoke"] = json!({"passed":false,"completed_stages":0,
                "report":state.directory.join("video-report.json"),"human_listening_performed":false});
            overall["browser_smoke"]["expected_stages"] = LAST_STAGE.into();
            overall["browser_smoke"]["final_restore_stage"] = LAST_STAGE.into();
            std::fs::write(path, serde_json::to_vec_pretty(&overall)?)?;
        }
        Ok(())
    }

    pub(super) fn smoke_video_probe(&mut self, ctx: &egui::Context) -> Result<Option<Value>> {
        let state = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.video.as_mut())
            .context("P7 state missing")?;
        let result = state.probe(ctx, self.smoke.browser_capture, &mut self.browser);
        if let Err(error) = &result {
            self.browser.pause();
            state.report["error"] = format!("{error:#}").into();
        }
        if !matches!(result, Ok(None)) {
            state.save()?
        }
        result
    }

    pub(super) fn smoke_video_capture(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        mut probe: Value,
        root: &Path,
    ) -> Result<()> {
        let stage = self.smoke.browser_capture;
        let state = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.video.as_mut())
            .context("P7 capture state missing")?;
        state.remember(&self.browser);
        let name = Browser::smoke_stage_name(stage);
        let path = state.directory.join(format!("{name}-window.png"));
        probe["window"] = if stage == LAST_STAGE {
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
            let mut window =
                self.browser
                    .smoke_objects_window(ctx, image, 71, &state.directory, None)?;
            window["screenshot"] = json!(path);
            window
        } else {
            self.browser
                .smoke_video_window(ctx, image, &path, stage == 85)?
        };
        if matches!(stage, 80 | 81) {
            let baseline =
                &state.report["captures"][Browser::smoke_stage_name(78)]["window"]["movie_samples"];
            let current = &probe["window"]["movie_samples"];
            if stage == 80 {
                ensure!(
                    different_pixels(baseline, current)? >= 4,
                    "Nonzero seek has no observable native movie pixel change"
                );
            } else {
                ensure!(
                    different_pixels(baseline, current)? == 0,
                    "Rewound native movie differs from paused frame zero"
                );
            }
        }
        state.report["captures"][name] = probe;
        state.report["completed_stages"] = (stage - FIRST_STAGE + 1).into();
        state.report["passed"] = (stage == LAST_STAGE).into();
        state.save()?;
        let path = root.join("report.json");
        let mut overall: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        overall["native_video_smoke"] = json!({"passed":stage==LAST_STAGE,
            "completed_stages":stage-FIRST_STAGE+1,"report":state.directory.join("video-report.json"),
            "human_listening_performed":false});
        overall["browser_smoke"]["completed_stages"] = stage.into();
        overall["passed"] = (stage == LAST_STAGE).into();
        std::fs::write(path, serde_json::to_vec_pretty(&overall)?)?;
        if stage == LAST_STAGE {
            self.finish_smoke(ctx, Ok(()));
        } else {
            self.smoke_begin_video(stage + 1, root)?;
            ctx.request_repaint();
        }
        Ok(())
    }

    pub(super) fn smoke_video_failure(&mut self, error: &str) {
        if let Some(state) = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.video.as_mut())
        {
            self.browser.pause();
            state.report["passed"] = false.into();
            state.report["error"] = error.into();
            state.report["failed_stage"] = self.smoke.browser_capture.into();
            state.report["last_state"] = self.browser.smoke_video_snapshot();
            if let Err(failure) = state.save() {
                log::error!("Video smoke diagnostics failed: {failure:#}");
            }
        }
    }
}

fn different_pixels(baseline: &Value, current: &Value) -> Result<usize> {
    let baseline = baseline
        .as_array()
        .context("Baseline movie samples missing")?;
    let current = current
        .as_array()
        .context("Current movie samples missing")?;
    ensure!(
        baseline.len() == 128 && current.len() == 128,
        "Movie sample count changed"
    );
    let rgb = |pixel: &Value| -> Result<[u64; 3]> {
        Ok([
            pixel[0].as_u64().context("Missing movie sample red")?,
            pixel[1].as_u64().context("Missing movie sample green")?,
            pixel[2].as_u64().context("Missing movie sample blue")?,
        ])
    };
    let mut different = 0;
    for (before, after) in baseline.iter().zip(current) {
        if rgb(before)?
            .into_iter()
            .zip(rgb(after)?)
            .any(|(a, b)| a.abs_diff(b) > 8)
        {
            different += 1;
        }
    }
    Ok(different)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing_snapshot(seconds: f64) -> Value {
        json!({
            "view": true,
            "request_pending": false,
            "playing": true,
            "resolved_name": "movie.bik",
            "source": "movies.mix",
            "generation": 3,
            "audio_tracks": 1,
            "track": 0,
            "audio_error": null,
            "clock": "audio",
            "device": {
                "ready": true,
                "playing": true,
                "seconds": seconds,
                "error": null
            }
        })
    }

    #[test]
    fn normal_audio_requires_two_callback_snapshots_not_a_nonzero_seek_cursor() {
        let now = Instant::now();
        let mut snapshot = playing_snapshot(120.);
        let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
        assert!(!probe.observe(&snapshot, now).unwrap());
        assert!(!probe.observe(&snapshot, now).unwrap());
        snapshot["device"]["seconds"] = json!(120.01);
        assert!(probe.observe(&snapshot, now).unwrap());
    }

    #[test]
    fn play_can_rebuild_paused_pcm_before_the_first_callback_observation() {
        let now = Instant::now();
        let mut snapshot = playing_snapshot(10.);
        let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
        snapshot["generation"] = json!(4);
        assert!(!probe.observe(&snapshot, now).unwrap());
        snapshot["device"]["seconds"] = json!(10.01);
        assert!(probe.observe(&snapshot, now).unwrap());
    }

    #[test]
    fn absent_unready_or_paused_device_cannot_verify_normal_audio() {
        let now = Instant::now();
        for device in [
            Value::Null,
            json!({"ready": false, "playing": true, "seconds": 1., "error": null}),
            json!({"ready": true, "playing": false, "seconds": 1., "error": null}),
        ] {
            let mut snapshot = playing_snapshot(0.);
            let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
            snapshot["device"] = device;
            assert!(!probe.observe(&snapshot, now).unwrap());
            assert!(
                probe
                    .observe(&snapshot, now + Duration::from_secs(10))
                    .is_err()
            );
        }
    }

    #[test]
    fn audio_and_device_errors_fail_instead_of_accepting_silent_fallback() {
        let now = Instant::now();
        for device_error in [false, true] {
            let mut snapshot = playing_snapshot(0.);
            let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
            if device_error {
                snapshot["device"]["error"] = json!("device disconnected");
            } else {
                snapshot["audio_error"] = json!("device disconnected");
                snapshot["device"] = Value::Null;
                snapshot["clock"] = json!("wall");
            }
            assert!(probe.observe(&snapshot, now).is_err());
        }
    }

    #[test]
    fn wall_or_waiting_clock_cannot_verify_audio_even_with_an_advancing_device() {
        let now = Instant::now();
        for clock in ["wall", "waiting"] {
            let mut snapshot = playing_snapshot(0.);
            let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
            assert!(!probe.observe(&snapshot, now).unwrap());
            snapshot["clock"] = json!(clock);
            snapshot["device"]["seconds"] = json!(1.);
            assert!(!probe.observe(&snapshot, now).unwrap());
            snapshot["clock"] = json!("audio");
            // Recovery needs a fresh pair, not the pre-underrun cursor.
            assert!(!probe.observe(&snapshot, now).unwrap());
            snapshot["device"]["seconds"] = json!(1.01);
            assert!(probe.observe(&snapshot, now).unwrap());
            snapshot["clock"] = json!(clock);
            assert!(
                probe
                    .observe(&snapshot, now + Duration::from_secs(10))
                    .is_err()
            );
        }
    }

    #[test]
    fn stalled_and_regressing_callback_cursors_cannot_verify_audio() {
        let now = Instant::now();
        let mut snapshot = playing_snapshot(1.);
        let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
        assert!(!probe.observe(&snapshot, now).unwrap());
        assert!(
            probe
                .observe(&snapshot, now + Duration::from_secs(10))
                .is_err()
        );
        snapshot["device"]["seconds"] = json!(0.5);
        assert!(probe.observe(&snapshot, now).is_err());
    }

    #[test]
    fn invalid_callback_cursor_cannot_verify_audio() {
        let now = Instant::now();
        for seconds in [Value::Null, json!(-1.), json!("1.0")] {
            let mut snapshot = playing_snapshot(0.);
            let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
            snapshot["device"]["seconds"] = seconds;
            assert!(probe.observe(&snapshot, now).is_err());
        }
    }

    #[test]
    fn trackless_playback_needs_no_audio_device_or_audio_clock() {
        let now = Instant::now();
        let mut snapshot = playing_snapshot(0.);
        snapshot["audio_tracks"] = json!(0);
        snapshot["track"] = Value::Null;
        snapshot["device"] = Value::Null;
        snapshot["clock"] = json!("wall");
        let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
        assert!(probe.observe(&snapshot, now).unwrap());
        assert!(!probe.audio_required);
        assert!(probe.cursor.is_none());
    }

    #[test]
    fn trackless_exception_requires_explicit_empty_tracks_and_no_selection() {
        let now = Instant::now();
        let mut snapshot = playing_snapshot(0.);
        snapshot["track"] = Value::Null;
        assert!(PlaybackProbe::new(&snapshot, now).is_err());
        snapshot = playing_snapshot(0.);
        snapshot["audio_tracks"] = json!(0);
        assert!(PlaybackProbe::new(&snapshot, now).is_err());
        snapshot["track"] = Value::Null;
        snapshot.as_object_mut().unwrap().remove("track");
        assert!(PlaybackProbe::new(&snapshot, now).is_err());
        snapshot = playing_snapshot(0.);
        snapshot.as_object_mut().unwrap().remove("audio_tracks");
        assert!(PlaybackProbe::new(&snapshot, now).is_err());
    }

    #[test]
    fn muting_or_replacing_resource_cannot_reuse_audio_playback_evidence() {
        let now = Instant::now();
        for (field, value) in [
            ("track", Value::Null),
            ("audio_tracks", json!(0)),
            ("resolved_name", json!("other.bik")),
            ("source", json!("other.mix")),
            ("generation", json!(4)),
        ] {
            let mut snapshot = playing_snapshot(0.);
            let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
            assert!(!probe.observe(&snapshot, now).unwrap());
            snapshot[field] = value;
            snapshot["device"]["seconds"] = json!(1.);
            assert!(probe.observe(&snapshot, now).is_err());
        }
        let mut muted = playing_snapshot(0.);
        muted["track"] = Value::Null;
        assert!(PlaybackProbe::new(&muted, now).is_err());
    }

    #[test]
    fn paused_or_reloading_snapshot_cannot_supply_playback_evidence() {
        let now = Instant::now();
        for (field, value) in [
            ("playing", json!(false)),
            ("view", json!(false)),
            ("request_pending", json!(true)),
        ] {
            let mut snapshot = playing_snapshot(0.);
            let mut probe = PlaybackProbe::new(&snapshot, now).unwrap();
            snapshot[field] = value;
            assert!(probe.observe(&snapshot, now).is_err());
        }
    }

    #[test]
    fn movie_temporal_pixel_comparison_requires_complete_samples() {
        let baseline = json!(vec![[0u8, 0, 0, 255]; 128]);
        let mut current = baseline.clone();
        assert_eq!(different_pixels(&baseline, &current).unwrap(), 0);
        current[6] = json!([48, 128, 192, 255]);
        assert_eq!(different_pixels(&baseline, &current).unwrap(), 1);
        assert!(different_pixels(&json!([]), &current).is_err());
    }

    #[test]
    fn seek_audio_origin_rejects_video_packet_based_audio_skip() {
        let mut snapshot = json!({"audio_tracks":1,"track":0,"audio_sample_rate":44100,
            "seconds":95./15.,"playing":false,"device":{"playing":false,"seconds":95./15.}});
        verify_paused_seek_audio_origin(&snapshot).unwrap();
        snapshot["device"]["seconds"] = json!(7.053061224489796);
        assert!(verify_paused_seek_audio_origin(&snapshot).is_err());
        snapshot["device"] = Value::Null;
        assert!(verify_paused_seek_audio_origin(&snapshot).is_err());
        snapshot["audio_tracks"] = json!(0);
        snapshot["track"] = Value::Null;
        verify_paused_seek_audio_origin(&snapshot).unwrap();
    }

    #[test]
    fn clock_gap_exposes_audio_consumption_running_ahead_of_the_picture() {
        let mut snapshot = json!({"fps":[15,1],"frame":97,"seconds":7.100385487528345});
        let (gap, tolerance) = picture_clock_gap(&snapshot).unwrap();
        assert!(gap > tolerance);
        snapshot["seconds"] = json!(97. / 15. + 0.01);
        let (gap, tolerance) = picture_clock_gap(&snapshot).unwrap();
        assert!((0.0..=tolerance).contains(&gap));
        snapshot["fps"][0] = json!(0);
        assert!(picture_clock_gap(&snapshot).is_err());
    }
}
