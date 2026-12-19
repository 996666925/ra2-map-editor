//! Independent bounded seek/source-switch endurance; never a substitute for full playback.
use super::preview_video_smoke::{
    PlaybackProbe, picture_clock_gap, verify_paused_seek_audio_origin,
};
use super::*;
use crate::asset_preview::Browser;
use ra2_map_assets::{map_resources::ResourcePath, preview::PreviewSource};
use serde_json::{Value, json};

const NAME: &str = "seek-switch.webm";
const FRAMES: usize = 600;
const TARGETS: [usize; 4] = [300, 60, 599, 0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Prepare,
    Load,
    Seek,
    SeekReady,
    CaptureLoad,
    CaptureSeek,
    Play,
    Playing,
    Pause,
    Paused,
    Restore,
}

struct OutputOwner {
    id: u64,
    released: Box<dyn Fn() -> bool>,
    retired: Option<Instant>,
}
struct TextureOwner {
    id: egui::TextureId,
    retired: Option<Instant>,
}

pub(super) struct TransportSmoke {
    rounds: usize,
    round: usize,
    source_index: usize,
    source_epoch: usize,
    waypoint: usize,
    phase: Phase,
    since: Instant,
    started: Instant,
    fixture_directory: PathBuf,
    directory: Option<PathBuf>,
    base: Option<PreviewSource>,
    sources: Vec<PreviewSource>,
    after_switch: bool,
    cancel_cutover: bool,
    capture_requested: bool,
    capture_generation: Option<u64>,
    seek_generation: Option<u64>,
    callback: Option<PlaybackProbe>,
    outputs: Vec<OutputOwner>,
    textures: Vec<TextureOwner>,
    observed_outputs: usize,
    released_outputs: usize,
    observed_textures: usize,
    released_textures: usize,
    verified_seeks: usize,
    source_switches: usize,
    playing_cutovers: usize,
    cancelled_seeks: usize,
    report: Value,
}

fn rounds(value: &str, smoke: bool, map: bool) -> Result<usize> {
    let rounds: usize = value
        .parse()
        .context("Video transport rounds must be an integer")?;
    ensure!(
        smoke && !map && (1..=200).contains(&rounds),
        "Video transport requires --smoke-test, no map, and 1..=200 rounds"
    );
    Ok(rounds)
}

fn verify_pixels(evidence: &Value, source: usize, frame: usize) -> Result<u8> {
    let pixels = evidence["movie_samples"]
        .as_array()
        .context("Missing native pixel grid")?;
    ensure!(
        source < 2 && frame < FRAMES && pixels.len() == 128,
        "Invalid pixel oracle input"
    );
    let mut max_error = 0;
    for (index, pixel) in pixels.iter().enumerate() {
        let row = index / 16;
        let column = index % 16;
        let expected = if row == 0 {
            if source == 0 {
                [40u8, 170, 220]
            } else {
                [220u8, 80, 40]
            }
        } else if frame & (1 << (((row - 1) * 16 + column) % 10)) != 0 {
            [224, 208, 192]
        } else {
            [24, 40, 56]
        };
        for (channel, wanted) in expected.into_iter().enumerate() {
            let actual = pixel[channel]
                .as_u64()
                .context("Invalid native pixel channel")?;
            ensure!(actual <= 255, "Pixel channel exceeds u8");
            let error = (actual as u8).abs_diff(wanted);
            max_error = max_error.max(error);
            ensure!(
                error <= 12,
                "Native source/frame oracle mismatch: source={source} frame={frame} cell={index} channel={channel} actual={actual} expected={wanted}"
            );
        }
    }
    Ok(max_error)
}

fn verify_fixture_file(path: &std::path::Path, expected: &Value) -> Result<()> {
    let length = std::fs::metadata(path)?.len();
    ensure!(
        length > 0 && length <= 8 * 1024 * 1024 && expected["bytes"] == length,
        "Transport fixture has changed size or exceeds 8 MiB"
    );
    let bytes = std::fs::read(path)?;
    let digest = vera20k_core::util::sha256::sha256_hex(&bytes);
    ensure!(
        expected["sha256"] == digest,
        "Transport fixture hash differs from its verified manifest"
    );
    Ok(())
}

fn verify_seek(snapshot: &Value, frame: usize, before: Option<u64>) -> Result<()> {
    ensure!(
        snapshot["playing"] == false && snapshot["frame"] == frame,
        "Seek did not settle at its requested paused frame"
    );
    let seconds = snapshot["seconds"].as_f64().context("Seek clock missing")?;
    ensure!(
        (seconds - frame as f64 / 15.).abs() < 1e-8,
        "Seek clock differs from its frame"
    );
    let generation = snapshot["generation"]
        .as_u64()
        .context("Seek generation missing")?;
    ensure!(
        Some(generation) != before,
        "Seek reused the previous decoder generation"
    );
    ensure!(
        snapshot["audio_tracks"] == 1 && snapshot["track"] == 0,
        "Transport fixture must retain its real soundtrack"
    );
    verify_paused_seek_audio_origin(snapshot)
}

impl TransportSmoke {
    pub(super) fn from_env(smoke: bool, map: bool) -> Result<Option<Self>> {
        let Some(value) = std::env::var_os("RA2_EDITOR_PREVIEW_VIDEO_TRANSPORT_ROUNDS") else {
            return Ok(None);
        };
        let rounds = rounds(
            value.to_str().context("Transport rounds must be UTF-8")?,
            smoke,
            map,
        )?;
        let fixture_directory = PathBuf::from(
            std::env::var_os("RA2_EDITOR_PREVIEW_VIDEO_TRANSPORT_FIXTURES")
                .context("Video transport requires a pre-generated fixture directory")?,
        )
        .canonicalize()?;
        let now = Instant::now();
        Ok(Some(Self {
            rounds,
            round: 0,
            source_index: 0,
            source_epoch: 0,
            waypoint: 0,
            phase: Phase::Prepare,
            since: now,
            started: now,
            fixture_directory,
            directory: None,
            base: None,
            sources: vec![],
            after_switch: false,
            cancel_cutover: false,
            capture_requested: false,
            capture_generation: None,
            seek_generation: None,
            callback: None,
            outputs: vec![],
            textures: vec![],
            observed_outputs: 0,
            released_outputs: 0,
            observed_textures: 0,
            released_textures: 0,
            verified_seeks: 0,
            source_switches: 0,
            playing_cutovers: 0,
            cancelled_seeks: 0,
            report: json!({"schema_version":1,"mode":"independent-video-seek-source-endurance",
                "passed":false,"requested_rounds":rounds,"qualification":if rounds >= 50 {"full"} else {"quick"},"captures":[],"playback":[],
                "scope":"Two synthetic same-name AV1/Opus sources with independent frame/source pixel oracle; not retail BIK seek endurance, human listening, decoder-thread shutdown, allocator or VRAM leak proof",
                "interaction":"Play/pause through production egui pointer input; absolute seek uses production slider operation; sources mounted through production Browser",
                "human_listening_performed":false,"output_gain":0.0}),
        }))
    }
    fn phase(&mut self, phase: Phase) {
        self.phase = phase;
        self.since = Instant::now();
        self.capture_requested = false;
    }
    fn save(&mut self) -> Result<()> {
        self.report["completed_rounds"] = self.round.into();
        self.report["verified_seeks"] = self.verified_seeks.into();
        self.report["verified_source_switches"] = self.source_switches.into();
        self.report["playing_cutovers"] = self.playing_cutovers.into();
        self.report["pending_seek_cutovers"] = self.cancelled_seeks.into();
        self.report["cancelled_seeks"] = self.cancelled_seeks.into();
        self.report["source_epoch"] = self.source_epoch.into();
        self.report["observed_outputs"] = self.observed_outputs.into();
        self.report["released_outputs"] = self.released_outputs.into();
        self.report["outstanding_outputs"] = self.outputs.len().into();
        self.report["observed_textures"] = self.observed_textures.into();
        self.report["released_textures"] = self.released_textures.into();
        self.report["outstanding_textures"] = self.textures.len().into();
        self.report["elapsed_seconds"] = self.started.elapsed().as_secs_f64().into();
        if let Some(directory) = &self.directory {
            std::fs::write(
                directory.join("video-transport-report.json"),
                serde_json::to_vec_pretty(&self.report)?,
            )?;
        }
        Ok(())
    }
    fn observe(&mut self, browser: &Browser, ctx: &egui::Context, snapshot: &Value) -> Result<()> {
        let current = snapshot["output_identity"].as_u64();
        if let Some(id) = current
            && !self.outputs.iter().any(|owner| owner.id == id)
        {
            self.outputs.push(OutputOwner {
                id,
                released: browser
                    .smoke_video_output_release_probe()
                    .context("Observed output lacks an ownership probe")?,
                retired: None,
            });
            self.observed_outputs += 1;
        }
        for owner in &mut self.outputs {
            if current != Some(owner.id) {
                let since = owner.retired.get_or_insert_with(Instant::now);
                ensure!(
                    (owner.released)() || since.elapsed() < Duration::from_secs(10),
                    "Retired video output remains owned after 10 seconds"
                );
            }
        }
        self.outputs.retain(|owner| {
            if (owner.released)() {
                self.released_outputs += 1;
                false
            } else {
                true
            }
        });
        let texture = browser.smoke_video_texture();
        if let Some(id) = texture
            && !self.textures.iter().any(|owner| owner.id == id)
        {
            self.textures.push(TextureOwner { id, retired: None });
            self.observed_textures += 1;
        }
        for owner in &mut self.textures {
            if texture != Some(owner.id) {
                let since = owner.retired.get_or_insert_with(Instant::now);
                ensure!(
                    Browser::smoke_video_textures_released(ctx, &[owner.id])
                        || since.elapsed() < Duration::from_secs(10),
                    "Retired video texture remains registered after 10 seconds"
                );
            }
        }
        self.textures.retain(|owner| {
            if Browser::smoke_video_textures_released(ctx, &[owner.id]) {
                self.released_textures += 1;
                false
            } else {
                true
            }
        });
        if snapshot["view"] == true {
            super::preview_video_long::healthy(snapshot)?;
            for (field, value) in [
                (
                    "max_output_queue_bytes",
                    snapshot["output_queue"]["retained_bytes"].as_u64(),
                ),
                (
                    "max_output_queue_packets",
                    snapshot["output_queue"]["packets"].as_u64(),
                ),
                (
                    "max_batch_pcm_capacity",
                    snapshot["batch_pcm_capacity_bytes"].as_u64(),
                ),
                (
                    "max_underrun_device_frames",
                    snapshot["device"]["underruns"].as_u64(),
                ),
            ] {
                self.report[field] = self.report[field]
                    .as_u64()
                    .unwrap_or(0)
                    .max(value.unwrap_or(0))
                    .into();
            }
        } else {
            ensure!(
                snapshot["error"].is_null(),
                "Source load error: {}",
                snapshot["error"]
            );
        }
        Ok(())
    }
    fn mount(&mut self, browser: &mut Browser, active: &mut Option<PreviewSource>) -> Result<()> {
        let key = if self.source_index == 0 { "A" } else { "B" };
        let path = self
            .fixture_directory
            .join(if self.source_index == 0 {
                "source-a"
            } else {
                "source-b"
            })
            .join(NAME);
        verify_fixture_file(&path, &self.report["fixture_manifest"]["sources"][key])?;
        let source = self.sources[self.source_index].clone();
        *active = Some(source.clone());
        browser.smoke_mount_source(source);
        browser.smoke_open(NAME, 0);
        self.phase(Phase::Load);
        Ok(())
    }
    fn switch(&mut self, browser: &mut Browser, active: &mut Option<PreviewSource>) -> Result<()> {
        self.source_index ^= 1;
        self.source_epoch += 1;
        self.after_switch = true;
        self.callback = None;
        self.mount(browser, active)
    }
    fn identity(&self, snapshot: &Value) -> Result<()> {
        ensure!(
            snapshot["name"] == NAME
                && snapshot["resolved_name"] == NAME
                && snapshot["format"] == "Webm"
                && snapshot["size"] == json!([160, 80])
                && snapshot["frames"] == FRAMES
                && snapshot["fps"] == json!([15, 1])
                && snapshot["audio_tracks"] == 1
                && snapshot["track"] == 0,
            "Transport fixture metadata/source changed: {snapshot}"
        );
        Ok(())
    }
    fn tick(
        &mut self,
        browser: &mut Browser,
        ctx: &egui::Context,
        active: &mut Option<PreviewSource>,
        root: &std::path::Path,
    ) -> Result<bool> {
        ensure!(
            self.started.elapsed() < Duration::from_secs(1800),
            "Transport total watchdog expired"
        );
        ensure!(
            self.since.elapsed() < Duration::from_secs(30),
            "Transport phase {:?} timed out in round {}",
            self.phase,
            self.round
        );
        if self.phase == Phase::Prepare {
            let directory = root.join("native-video-transport");
            std::fs::create_dir(&directory)?;
            let manifest: Value = serde_json::from_slice(&std::fs::read(
                self.fixture_directory.join("manifest.json"),
            )?)?;
            ensure!(
                manifest["ready"] == true && manifest["passed"] == true,
                "Transport fixtures have not passed their independent decode checks"
            );
            self.report["fixture_manifest"] = manifest;
            self.report["fixture_directory"] = self.fixture_directory.display().to_string().into();
            let base = active.clone().context("Transport base source missing")?;
            self.base = Some(base.clone());
            for name in ["source-a", "source-b"] {
                let directory = self.fixture_directory.join(name).canonicalize()?;
                ensure!(directory.join(NAME).is_file(), "Transport fixture missing");
                let mut source = base.clone();
                source.revision.clear();
                source
                    .resources
                    .get_or_insert_with(Default::default)
                    .high_priority
                    .insert(0, ResourcePath::map(directory));
                self.sources.push(source);
            }
            self.directory = Some(directory);
            self.report["started_unix_seconds"] = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs_f64()
                .into();
            self.mount(browser, active)?;
            self.save()?;
            return Ok(false);
        }
        ensure!(
            active.as_ref() == Some(&browser.smoke_current_source()?),
            "Transport mounted source diverged from its pinned source"
        );
        let snapshot = browser.smoke_video_snapshot();
        self.observe(browser, ctx, &snapshot)?;
        match self.phase {
            Phase::Prepare => unreachable!(),
            Phase::Load => {
                if !browser.smoke_video_ready()? {
                    return Ok(false);
                }
                self.identity(&snapshot)?;
                let output = snapshot["output_identity"].as_u64();
                let texture = browser.smoke_video_texture();
                if self.after_switch
                    && (self.outputs.iter().any(|owner| Some(owner.id) != output)
                        || self.textures.iter().any(|owner| Some(owner.id) != texture))
                {
                    return Ok(false);
                }
                ensure!(
                    snapshot["frame"] == 0 && snapshot["playing"] == false,
                    "Source switch did not reset frame/playback"
                );
                browser.smoke_video_silent()?;
                self.capture_generation = snapshot["generation"].as_u64();
                self.phase(Phase::CaptureLoad);
            }
            Phase::Seek => {
                self.seek_generation = snapshot["generation"].as_u64();
                browser.smoke_video_seek(TARGETS[self.waypoint])?;
                self.phase(Phase::SeekReady);
            }
            Phase::SeekReady => {
                if !browser.smoke_video_ready()? {
                    return Ok(false);
                }
                self.identity(&snapshot)?;
                verify_seek(&snapshot, TARGETS[self.waypoint], self.seek_generation)?;
                browser.smoke_video_silent()?;
                self.capture_generation = snapshot["generation"].as_u64();
                self.phase(Phase::CaptureSeek);
            }
            Phase::CaptureLoad | Phase::CaptureSeek => {
                if !browser.smoke_video_ready()? {
                    return Ok(false);
                }
                let frame = if self.phase == Phase::CaptureLoad {
                    0
                } else {
                    TARGETS[self.waypoint]
                };
                ensure!(
                    snapshot["frame"] == frame
                        && snapshot["generation"].as_u64() == self.capture_generation,
                    "Capture lost its requested source/frame generation"
                );
                if !self.capture_requested {
                    crate::screen_capture::request(ctx);
                    self.capture_requested = true;
                    return Ok(false);
                }
                let Some(image) = crate::screen_capture::take(ctx) else {
                    return Ok(false);
                };
                let path = self.directory.as_ref().unwrap().join(format!(
                    "epoch-{:03}-{:?}-frame-{frame:03}.png",
                    self.source_epoch, self.phase
                ));
                let evidence = browser.smoke_video_window(ctx, &image, &path, false)?;
                let error = verify_pixels(&evidence, self.source_index, frame)?;
                self.report["captures"].as_array_mut().unwrap().push(json!({"round":self.round,"source_epoch":self.source_epoch,"source_index":self.source_index,"frame":frame,"generation":self.capture_generation,"seek_generation_before":self.seek_generation,"elapsed_seconds":self.started.elapsed().as_secs_f64(),"capture_kind":format!("{:?}",self.phase),"max_rgb_error":error,"native":evidence}));
                if self.phase == Phase::CaptureLoad {
                    if self.after_switch {
                        self.source_switches += 1;
                        self.round += 1;
                        self.after_switch = false;
                    }
                    if self.round == self.rounds {
                        let base = self.base.clone().unwrap();
                        *active = Some(base.clone());
                        browser.smoke_mount_source(base);
                        browser.smoke_open("gi.shp", 0);
                        self.phase(Phase::Restore);
                    } else {
                        self.waypoint = 0;
                        self.phase(Phase::Seek);
                    }
                } else {
                    self.verified_seeks += 1;
                    if self.waypoint == 2 {
                        self.waypoint += 1;
                        self.phase(Phase::Seek);
                    } else {
                        self.phase(Phase::Play);
                    }
                }
                self.save()?;
            }
            Phase::Play => {
                if browser.smoke_video_click(ctx, tr!(common.play)) {
                    self.callback = Some(PlaybackProbe::new(&snapshot, Instant::now())?);
                    self.phase(Phase::Playing);
                }
            }
            Phase::Playing => {
                ensure!(
                    self.since.elapsed() < Duration::from_secs(10),
                    "Transport playback failed to prove callback and picture progress in 10 seconds"
                );
                if Browser::smoke_video_input_pending(ctx) || snapshot["playing"] != true {
                    return Ok(false);
                }
                self.identity(&snapshot)?;
                let live = self
                    .callback
                    .as_mut()
                    .context("Playback probe missing")?
                    .observe(&snapshot, Instant::now())?;
                let (gap, tolerance) = picture_clock_gap(&snapshot)?;
                let advanced = snapshot["frame"]
                    .as_u64()
                    .is_some_and(|frame| frame >= TARGETS[self.waypoint] as u64 + 3);
                if !live || !advanced || gap.abs() > tolerance {
                    return Ok(false);
                }
                self.report["playback"].as_array_mut().unwrap().push(json!({"round":self.round,"source_epoch":self.source_epoch,"from_frame":TARGETS[self.waypoint],"elapsed_seconds":self.started.elapsed().as_secs_f64(),"snapshot":snapshot,"clock_picture_gap":gap}));
                if self.waypoint == 3 && !(self.round + 1).is_multiple_of(5) {
                    self.playing_cutovers += 1;
                    self.switch(browser, active)?;
                    self.save()?;
                } else {
                    self.cancel_cutover = self.waypoint == 3;
                    self.phase(Phase::Pause);
                }
            }
            Phase::Pause => {
                if browser.smoke_video_click(ctx, tr!(common.pause)) {
                    self.phase(Phase::Paused);
                }
            }
            Phase::Paused => {
                if Browser::smoke_video_input_pending(ctx) || !browser.smoke_video_ready()? {
                    return Ok(false);
                }
                if self.cancel_cutover {
                    browser.smoke_video_seek(300)?;
                    ensure!(
                        !browser.smoke_video_snapshot()["decode_pending"].is_null(),
                        "Cancellation did not submit a pending seek"
                    );
                    self.cancelled_seeks += 1;
                    self.switch(browser, active)?;
                } else {
                    self.waypoint += 1;
                    self.phase(Phase::Seek);
                }
                self.save()?;
            }
            Phase::Restore => {
                let Some(restored) = browser.smoke_probe()? else {
                    return Ok(false);
                };
                ensure!(
                    restored["name"] == "gi.shp" && snapshot["view"] == false,
                    "Transport restoration failed"
                );
                if !self.outputs.is_empty() || !self.textures.is_empty() {
                    return Ok(false);
                }
                ensure!(
                    self.round == self.rounds
                        && self.verified_seeks == self.rounds * 4
                        && self.source_switches == self.rounds
                        && self.cancelled_seeks == self.rounds / 5
                        && self.playing_cutovers + self.cancelled_seeks == self.rounds
                        && self.observed_outputs == self.released_outputs
                        && self.observed_textures == self.released_textures,
                    "Incomplete transport evidence counts"
                );
                self.report["restored"] = restored;
                self.report["passed"] = true.into();
                self.save()?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl EditorApp {
    pub(super) fn smoke_begin_transport_video(&mut self) -> Result<()> {
        ensure!(
            !self.selection.directory.as_os_str().is_empty(),
            "Transport video needs --game-dir"
        );
        self.smoke.smoke_source = Some(PreviewSource {
            directory: self.selection.directory.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        });
        Ok(())
    }
    pub(super) fn smoke_transport_video(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.smoke.preview_video_transport.take() else {
            return;
        };
        let result = state.tick(
            &mut self.browser,
            ctx,
            &mut self.smoke.smoke_source,
            self.smoke.smoke_output.as_ref().expect("transport output"),
        );
        self.smoke.preview_video_transport = Some(state);
        match result {
            Ok(true) => self.finish_smoke(ctx, Ok(())),
            Err(error) => self.finish_smoke(ctx, Err(error)),
            Ok(false) => ctx.request_repaint_after(Duration::from_millis(10)),
        }
    }
    pub(super) fn smoke_transport_video_failure(&mut self, error: &str) {
        if let Some(state) = &mut self.smoke.preview_video_transport {
            state.report["passed"] = false.into();
            state.report["error"] = error.into();
            state.report["failure_phase"] = format!("{:?}", state.phase).into();
            state.report["last_snapshot"] = self.browser.smoke_video_snapshot();
            let _ = state.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mode_rejects_ambiguous_or_unbounded_runs() {
        assert_eq!(rounds("50", true, false).unwrap(), 50);
        for (value, smoke, map) in [
            ("0", true, false),
            ("201", true, false),
            ("50", false, false),
            ("50", true, true),
            ("no", true, false),
        ] {
            assert!(rounds(value, smoke, map).is_err());
        }
    }
    fn evidence(source: usize, frame: usize) -> Value {
        let pixels: Vec<_> = (0..128)
            .map(|index| {
                let row = index / 16;
                let column = index % 16;
                if row == 0 {
                    if source == 0 {
                        [40, 170, 220, 255]
                    } else {
                        [220, 80, 40, 255]
                    }
                } else if frame & (1 << (((row - 1) * 16 + column) % 10)) != 0 {
                    [224, 208, 192, 255]
                } else {
                    [24, 40, 56, 255]
                }
            })
            .collect();
        json!({"movie_samples":pixels})
    }
    #[test]
    fn pixel_oracle_rejects_stale_source_and_stale_frame() {
        for source in 0..2 {
            for frame in [0, 60, 300, 599] {
                let evidence = evidence(source, frame);
                assert_eq!(verify_pixels(&evidence, source, frame).unwrap(), 0);
                assert!(verify_pixels(&evidence, source ^ 1, frame).is_err());
                assert!(verify_pixels(&evidence, source, frame ^ 1).is_err());
            }
        }
    }
    #[test]
    fn seek_evidence_rejects_reused_generation_and_skipped_pcm() {
        let mut snapshot = json!({"playing":false,"frame":60,"seconds":4.,"generation":2,"audio_tracks":1,"track":0,"audio_sample_rate":48000,"device":{"playing":false,"seconds":4.}});
        assert!(verify_seek(&snapshot, 60, Some(1)).is_ok());
        assert!(verify_seek(&snapshot, 60, Some(2)).is_err());
        snapshot["device"]["seconds"] = 4.02.into();
        assert!(verify_seek(&snapshot, 60, Some(1)).is_err());
    }
    #[test]
    fn source_hash_rejects_replaced_fixture_with_same_length() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(NAME);
        std::fs::write(&path, b"abc").unwrap();
        let expected = json!({"bytes":3,"sha256":vera20k_core::util::sha256::sha256_hex(b"abc")});
        assert!(verify_fixture_file(&path, &expected).is_ok());
        std::fs::write(&path, b"xyz").unwrap();
        assert!(verify_fixture_file(&path, &expected).is_err());
    }
}
