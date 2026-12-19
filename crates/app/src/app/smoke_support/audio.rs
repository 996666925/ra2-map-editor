//! P6 native-window smoke, enabled by RA2_EDITOR_PREVIEW_GLB_SMOKE=4, 5 or 6.
use super::*;
use crate::asset_preview::Browser;
use ra2_map_assets::preview::{
    PreviewSource,
    audio::{AudioFormat, BagDirectory},
};
use serde_json::{Value, json};
use std::{path::Path, sync::Weak};

pub(super) struct AudioSmoke {
    directory: PathBuf,
    source: PreviewSource,
    standalone: String,
    standalone_source: PreviewSource,
    standalone_format: AudioFormat,
    bag: String,
    wanted_entry: Option<String>,
    entry: Option<String>,
    phase: u8,
    output_duration: f64,
    played_at: Option<Instant>,
    pcm: Vec<Weak<[f32]>>,
    directories: Vec<Weak<BagDirectory>>,
    report: Value,
}

impl AudioSmoke {
    fn new(directory: &Path, base: &PreviewSource) -> Result<Self> {
        let directory = directory.join("native-audio");
        std::fs::create_dir(&directory)?;
        let source = PreviewSource {
            directory: base.directory.clone(),
            resources: None,
            theater: base.theater.clone(),
            bundled_ice: false,
            revision: String::new(),
        };
        let filename = match std::env::var_os("RA2_EDITOR_PREVIEW_AUDIO_FILE") {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(option(
                "RA2_EDITOR_PREVIEW_AUDIO_WAV",
                "Taunts/tauam01.wav",
            )?),
        };
        let (standalone_source, standalone) = standalone_source(&source, &filename)?;
        let standalone_format = match standalone
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .as_deref()
        {
            Some("wav") => AudioFormat::Wav,
            Some("aud") => AudioFormat::Aud,
            Some("opus") => AudioFormat::Opus,
            _ => anyhow::bail!("Native standalone fixture must be WAV, AUD or Opus"),
        };
        let bag = option("RA2_EDITOR_PREVIEW_AUDIO_BAG", "audio.bag")?;
        ensure!(
            bag.to_ascii_lowercase().ends_with(".bag"),
            "Native sound bank fixture must be BAG"
        );
        let wanted_entry = std::env::var("RA2_EDITOR_PREVIEW_AUDIO_ENTRY")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let report = json!({"passed":false,"stage_range":[72,77],"completed_stages":0,
            "game_directory":source.directory,"resources_overlay":false,
            "standalone_file":standalone,"standalone_format":format!("{standalone_format:?}"),"standalone_resources":standalone_source.resources,"bag":bag,"requested_entry":wanted_entry,
            "volume":0.05,"maximum_single_play_pcm_seconds":0.8,"play_commands":1,
            "input_delivery":"Synthetic egui pointer events through production controls",
            "device_evidence":"Production output ready/error and callback PCM cursor progress",
            "human_listening_performed":false,"captures":{},"transport":{}});
        let state = Self {
            directory,
            source,
            standalone,
            standalone_source,
            standalone_format,
            bag,
            wanted_entry,
            entry: None,
            phase: 0,
            output_duration: 0.,
            played_at: None,
            pcm: Vec::new(),
            directories: Vec::new(),
            report,
        };
        state.save()?;
        Ok(state)
    }

    pub(super) fn input(
        &mut self,
        browser: &Browser,
        ctx: &egui::Context,
        input: &mut egui::RawInput,
    ) {
        browser.smoke_audio_input(ctx, input);
    }

    fn save(&self) -> Result<()> {
        std::fs::write(
            self.directory.join("audio-report.json"),
            serde_json::to_vec_pretty(&self.report)?,
        )?;
        Ok(())
    }

    fn remember(&mut self, browser: &Browser) {
        if let Some(pcm) = browser.smoke_audio_pcm()
            && !self.pcm.iter().any(|old| old.ptr_eq(&pcm))
        {
            self.pcm.push(pcm);
        }
        if let Some(directory) = browser.smoke_audio_directory()
            && !self.directories.iter().any(|old| old.ptr_eq(&directory))
        {
            self.directories.push(directory);
        }
    }

    fn released(&self) -> bool {
        self.pcm.iter().all(|weak| weak.strong_count() == 0)
            && self.directories.iter().all(|weak| weak.strong_count() == 0)
    }

    fn probe(
        &mut self,
        ctx: &egui::Context,
        stage: u8,
        browser: &mut Browser,
    ) -> Result<Option<Value>> {
        let mut snapshot = browser.smoke_audio_snapshot();
        self.report["last_stage"] = stage.into();
        self.report["last_state"] = snapshot.clone();
        if let Some(error) = snapshot["browser_error"].as_str() {
            anyhow::bail!("Native audio browser failed at stage {stage}: {error}");
        }
        if let Some(error) = snapshot["device"]["error"].as_str() {
            anyhow::bail!("Native audio device failed at stage {stage}: {error}");
        }
        if snapshot["pending"] == true {
            return Ok(None);
        }
        if stage == 77 {
            let Some(raw) = browser.smoke_probe()? else {
                return Ok(None);
            };
            ensure!(
                raw["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("gi.shp"))
                    && raw["frame"] == 0,
                "Audio smoke failed to restore raw GI frame zero"
            );
            ensure!(
                snapshot["name"].is_null() && snapshot["device"]["playing"] != true,
                "Raw GI retained an audio view or active playback"
            );
            if !self.released() {
                return Ok(None);
            }
            snapshot["raw_restore"] = raw;
            snapshot["released_pcm_allocations"] = self.pcm.len().into();
            snapshot["released_idx_directories"] = self.directories.len().into();
            snapshot["all_observed_audio_released"] = true.into();
            return Ok(Some(snapshot));
        }
        if snapshot["name"].is_null() {
            return Ok(None);
        }
        match stage {
            72 | 76 => {
                ensure!(
                    snapshot["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(&self.standalone)),
                    "Standalone audio identity mismatch"
                );
                require_clip(&snapshot)?;
                let codec = snapshot["clip"]["codec"]
                    .as_str()
                    .context("Missing audio codec")?;
                let expected = match self.standalone_format {
                    AudioFormat::Wav => matches!(codec, "Pcm8" | "Pcm16" | "ImaAdpcm"),
                    AudioFormat::Aud => matches!(codec, "ImaAdpcm" | "Westwood"),
                    AudioFormat::Opus => codec == "Opus",
                };
                ensure!(expected, "Unexpected standalone audio codec {codec}");
                ensure!(
                    snapshot["entry_index"].is_null() && snapshot["index_name"].is_null(),
                    "Standalone audio unexpectedly resolved as a sound bank"
                );
                ensure!(
                    snapshot["device"]["playing"] != true,
                    "Standalone audio selection autoplayed"
                );
                if stage == 76 && !self.released() {
                    return Ok(None);
                }
                if stage == 76 {
                    snapshot["previous_source_audio_released"] = true.into();
                }
            }
            73 => return self.transport(ctx, browser, snapshot),
            74 => {
                ensure!(
                    snapshot["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case(&self.bag)),
                    "BAG identity mismatch"
                );
                ensure!(
                    snapshot["directory_entries"].as_u64().unwrap_or(0) > 0
                        && snapshot["index_source"]
                            .as_str()
                            .is_some_and(|source| !source.is_empty())
                        && snapshot["index_name"]
                            .as_str()
                            .is_some_and(|name| name.to_ascii_lowercase().ends_with(".idx")),
                    "Production BAG has no retained companion IDX provenance"
                );
                ensure!(
                    snapshot["clip"].is_null() && snapshot["entry_index"].is_null(),
                    "Opening BAG decoded or autoplayed a default entry"
                );
                if !self.released() {
                    return Ok(None);
                }
                snapshot["standalone_pcm_released"] = true.into();
            }
            75 => {
                if self.phase == 0 {
                    let label = self
                        .entry
                        .as_deref()
                        .context("BAG entry filter is missing")?;
                    if browser.smoke_audio_click(ctx, label) {
                        self.phase = 1;
                    }
                    return Ok(None);
                }
                if Browser::smoke_audio_input_pending(ctx) || snapshot["clip"].is_null() {
                    return Ok(None);
                }
                require_clip(&snapshot)?;
                ensure!(
                    snapshot["entry"]["name"].as_str() == self.entry.as_deref(),
                    "BAG production UI selected a different entry"
                );
                ensure!(
                    snapshot["device"]["playing"] != true,
                    "Selecting BAG entry autoplayed"
                );
                snapshot["entry_selected_via_production_ui"] = true.into();
            }
            _ => anyhow::bail!("Unknown audio smoke stage {stage}"),
        }
        Ok(Some(snapshot))
    }

    fn transport(
        &mut self,
        ctx: &egui::Context,
        browser: &mut Browser,
        mut snapshot: Value,
    ) -> Result<Option<Value>> {
        require_clip(&snapshot)?;
        match self.phase {
            0 => {
                // Install once. A stalled Play target must never reset a playing track.
                if self.output_duration == 0. {
                    let samples = browser.smoke_audio_limit()?;
                    self.pcm.push(Arc::downgrade(&samples));
                    let rate = snapshot["clip"]["sample_rate"]
                        .as_f64()
                        .context("Missing sample rate")?;
                    let channels = snapshot["clip"]["channels"]
                        .as_f64()
                        .context("Missing channels")?;
                    self.output_duration = samples.len() as f64 / channels / rate;
                    self.report["transport"]["bounded_output"] = json!({
                        "samples":samples.len(),"duration_seconds":self.output_duration,
                        "limit":"Callback-owned complete-frame PCM prefix; EOF emits zero",
                        "original_resource_and_waveform_retained":true,
                    });
                }
                if browser.smoke_audio_click(ctx, tr!(common.play)) {
                    self.phase = 1;
                    self.played_at = Some(Instant::now());
                }
            }
            1 => {
                if Browser::smoke_audio_input_pending(ctx) {
                    return Ok(None);
                }
                let seconds = snapshot["device"]["seconds"].as_f64().unwrap_or(0.);
                if snapshot["device"]["ready"] == true && seconds > 0.005 {
                    ensure!(
                        snapshot["device"]["playing"] == true,
                        "Standalone audio ended before a native Pause could be tested"
                    );
                    self.report["transport"]["playing"] = snapshot.clone();
                    if browser.smoke_audio_click(ctx, tr!(common.pause)) {
                        self.phase = 2;
                    }
                } else if self
                    .played_at
                    .is_some_and(|start| start.elapsed() > Duration::from_secs(10))
                {
                    anyhow::bail!("Audio device never became ready with callback cursor progress");
                }
            }
            2 => {
                if Browser::smoke_audio_input_pending(ctx) {
                    return Ok(None);
                }
                ensure!(
                    snapshot["device"]["playing"] == false,
                    "Native Pause did not stop transport"
                );
                ensure!(
                    snapshot["device"]["seconds"]
                        .as_f64()
                        .is_some_and(|seconds| seconds < self.output_duration),
                    "Audio reached EOF before native Pause completed"
                );
                self.report["transport"]["paused"] = snapshot;
                self.phase = 3;
            }
            3 => {
                let duration = snapshot["clip"]["duration_seconds"]
                    .as_f64()
                    .context("Missing audio duration")?;
                if browser.smoke_audio_seek_click(ctx, self.output_duration * 0.37 / duration)? {
                    self.phase = 4;
                }
            }
            4 => {
                if Browser::smoke_audio_input_pending(ctx) {
                    return Ok(None);
                }
                let duration = snapshot["clip"]["duration_seconds"]
                    .as_f64()
                    .context("Missing audio duration")?;
                let rate = snapshot["clip"]["sample_rate"]
                    .as_f64()
                    .context("Missing audio rate")?;
                let seconds = snapshot["device"]["seconds"]
                    .as_f64()
                    .context("Missing device cursor")?;
                ensure!(
                    (seconds - self.output_duration * 0.37).abs() <= duration * 0.002 + 2. / rate,
                    "Native waveform seek mismatch {seconds} for duration {duration}"
                );
                ensure!(
                    snapshot["device"]["playing"] == false,
                    "Waveform seek resumed paused audio"
                );
                snapshot["seek_requested_seconds"] = (self.output_duration * 0.37).into();
                snapshot["seek_output_limit_seconds"] = self.output_duration.into();
                self.report["transport"]["seek"] = snapshot.clone();
                self.phase = 5;
            }
            5 => {
                ensure!(
                    snapshot["device"]["playing"] == false,
                    "Audio resumed while waiting for screenshot"
                );
                let paused = self.report["transport"]["seek"]["device"]["seconds"]
                    .as_f64()
                    .unwrap_or(0.);
                ensure!(
                    snapshot["device"]["seconds"].as_f64() == Some(paused),
                    "Paused callback advanced its cursor"
                );
                snapshot["transport"] = self.report["transport"].clone();
                snapshot["play_pause_waveform_seek_verified"] = true.into();
                ensure!(
                    snapshot["volume"]
                        .as_f64()
                        .is_some_and(|volume| (volume - 0.05).abs() < 1e-7),
                    "Native smoke volume exceeded 0.05"
                );
                return Ok(Some(snapshot));
            }
            _ => unreachable!(),
        }
        ctx.request_repaint_after(Duration::from_millis(10));
        Ok(None)
    }
}

fn require_clip(snapshot: &Value) -> Result<()> {
    ensure!(
        snapshot["clip"]["samples"].as_u64().unwrap_or(0) > 0
            && snapshot["clip"]["decoded_frames"].as_u64().unwrap_or(0) > 0
            && snapshot["waveform_bins"].as_u64().unwrap_or(0) > 0,
        "Production audio has no decoded PCM and waveform"
    );
    Ok(())
}

fn standalone_source(base: &PreviewSource, path: &Path) -> Result<(PreviewSource, String)> {
    // The locked VFS indexes only loose files immediately below its mount root.
    let path = if path.is_absolute() {
        path.canonicalize()
            .context("Find standalone audio fixture")?
    } else {
        ensure!(
            path.components()
                .all(|part| matches!(part, std::path::Component::Normal(_))),
            "Relative standalone audio fixture must be inside the game directory"
        );
        base.directory
            .join(path)
            .canonicalize()
            .context("Find game audio fixture")?
    };
    ensure!(path.is_file(), "Standalone audio fixture must be a file");
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("Audio fixture name missing")?;
    let parent = path.parent().context("Audio fixture directory missing")?;
    let mut source = base.clone();
    if parent != base.directory.canonicalize()? {
        source.resources = Some(ra2_map_assets::map_resources::MapResources {
            high_priority: vec![ra2_map_assets::map_resources::ResourcePath::map(parent)],
            ..Default::default()
        });
    }
    source.revision.clear();
    Ok((source, name.to_owned()))
}

fn option(name: &str, default: &str) -> Result<String> {
    let value = std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let value = value.trim();
    ensure!(!value.is_empty(), "{name} cannot be empty");
    Ok(value.to_owned())
}

impl EditorApp {
    pub(super) fn smoke_begin_audio(&mut self, stage: u8, root: &Path) -> Result<()> {
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("P6 smoke is disabled")?;
        ensure!(
            smoke.include_audio,
            "P6 smoke requires explicit env value 4, 5 or 6"
        );
        if stage == 72 {
            smoke.audio = Some(AudioSmoke::new(
                smoke.directory.as_deref().context("P6 output missing")?,
                smoke
                    .base_source
                    .as_ref()
                    .context("P6 base source missing")?,
            )?);
        }
        let state = smoke.audio.as_mut().context("P6 smoke state is missing")?;
        state.phase = 0;
        match stage {
            72 => {
                self.smoke.smoke_source = Some(state.standalone_source.clone());
                self.browser
                    .smoke_mount_source(state.standalone_source.clone());
                self.browser.smoke_open(&state.standalone, 0);
            }
            73 => {}
            74 => {
                self.smoke.smoke_source = Some(state.source.clone());
                self.browser.smoke_mount_source(state.source.clone());
                self.browser.smoke_open(&state.bag, 0);
            }
            75 => {
                state.entry = Some(
                    self.browser
                        .smoke_audio_entry_filter(state.wanted_entry.as_deref())?,
                )
            }
            76 => {
                let source = state.standalone_source.clone();
                self.smoke.smoke_source = Some(source.clone());
                self.browser.smoke_mount_source(source);
                self.browser.smoke_open(&state.standalone, 0);
            }
            77 => {
                self.smoke.smoke_source = Some(state.source.clone());
                self.browser.smoke_mount_source(state.source.clone());
                self.browser.smoke_open("gi.shp", 0);
            }
            _ => anyhow::bail!("Unknown P6 stage {stage}"),
        }
        self.smoke.browser_capture = stage;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        if stage == 72 {
            let path = root.join("report.json");
            let mut overall: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            overall["passed"] = false.into();
            overall["native_audio_smoke"] = json!({"passed":false,"completed_stages":0,
                "report":state.directory.join("audio-report.json")});
            let final_stage = if smoke.include_video { 86 } else { 77 };
            overall["browser_smoke"]["expected_stages"] = final_stage.into();
            overall["browser_smoke"]["final_restore_stage"] = final_stage.into();
            std::fs::write(path, serde_json::to_vec_pretty(&overall)?)?;
        }
        Ok(())
    }

    pub(super) fn smoke_audio_probe(&mut self, ctx: &egui::Context) -> Result<Option<Value>> {
        let state = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.audio.as_mut())
            .context("P6 smoke state missing")?;
        let result = state.probe(ctx, self.smoke.browser_capture, &mut self.browser);
        if let Err(error) = &result {
            self.browser.pause();
            state.report["error"] = format!("{error:#}").into();
        }
        if !matches!(result, Ok(None)) {
            state.save()?;
        }
        result
    }

    pub(super) fn smoke_audio_capture(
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
            .and_then(|smoke| smoke.audio.as_mut())
            .context("P6 capture state missing")?;
        let name = Browser::smoke_stage_name(stage);
        let path = state.directory.join(format!("{name}-window.png"));
        probe["window"] = if stage == 77 {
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
                .smoke_audio_window(ctx, image, &path, stage != 74)?
        };
        // Probes can run repeatedly while a screenshot is pending. Track the
        // new allocation only after acceptance so a release gate checks the
        // previous stage's owners on every probe.
        if stage < 77 {
            state.remember(&self.browser);
        }
        state.report["captures"][name] = probe;
        state.report["completed_stages"] = (stage - 71).into();
        state.report["passed"] = (stage == 77).into();
        state.save()?;
        let path = root.join("report.json");
        let mut overall: Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        overall["native_audio_smoke"] = json!({"passed":stage==77,"completed_stages":stage-71,
            "report":state.directory.join("audio-report.json"),"human_listening_performed":false});
        overall["browser_smoke"]["completed_stages"] = stage.into();
        let continue_video = self
            .smoke
            .preview_glb
            .as_ref()
            .is_some_and(|smoke| smoke.include_video);
        overall["passed"] = (stage == 77 && !continue_video).into();
        std::fs::write(path, serde_json::to_vec_pretty(&overall)?)?;
        if stage == 77 && continue_video {
            self.smoke_begin_video(78, root)?;
            ctx.request_repaint();
        } else if stage == 77 {
            self.finish_smoke(ctx, Ok(()));
        } else {
            self.smoke_begin_audio(stage + 1, root)?;
            ctx.request_repaint();
        }
        Ok(())
    }

    pub(super) fn smoke_audio_failure(&mut self, error: &str) {
        if self.smoke.browser_capture > 77 {
            return;
        }
        if let Some(state) = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.audio.as_mut())
        {
            self.browser.pause();
            state.report["passed"] = false.into();
            state.report["error"] = error.into();
            state.report["failed_stage"] = self.smoke.browser_capture.into();
            state.report["last_state"] = self.browser.smoke_audio_snapshot();
            if let Err(failure) = state.save() {
                log::error!("Audio smoke diagnostics failed: {failure:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn standalone_fixture_mounts_real_parent_on_top_of_installation() {
        let fixture = ra2_map_assets::test_support::Fixture::new();
        let parent = fixture.0.join("Taunts");
        std::fs::create_dir(&parent).unwrap();
        let file = parent.join("tauam01.wav");
        std::fs::write(&file, b"path selection fixture").unwrap();
        let source = PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: "previous".into(),
        };
        let (relative, name) = standalone_source(&source, Path::new("Taunts/tauam01.wav")).unwrap();
        let (absolute, absolute_name) =
            standalone_source(&source, &file.canonicalize().unwrap()).unwrap();
        assert_eq!(relative, absolute);
        assert_eq!(name, absolute_name);
        assert_eq!(
            relative.resources.unwrap().high_priority,
            [ra2_map_assets::map_resources::ResourcePath::map(
                parent.canonicalize().unwrap()
            )]
        );
        assert_eq!(relative.directory, source.directory);
        assert!(relative.revision.is_empty());
        assert_eq!(name, "tauam01.wav");
        assert!(standalone_source(&source, Path::new("../escape.wav")).is_err());
        assert!(standalone_source(&source, &fixture.0.join("missing.wav")).is_err());
    }
    #[test]
    fn release_oracle_waits_for_all_pcm_owners() {
        let pcm: Arc<[f32]> = Arc::from([0., 0.5]);
        let weak = Arc::downgrade(&pcm);
        assert_eq!(weak.strong_count(), 1);
        drop(pcm);
        assert_eq!(weak.strong_count(), 0);
    }
}
