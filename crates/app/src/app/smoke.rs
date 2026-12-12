//! Native window acceptance stages and evidence collection.
use super::*;

pub(super) fn save_video_smoke_summary(
    output: &std::path::Path,
    key: &str,
    relative: &str,
) -> Result<()> {
    let evidence: serde_json::Value =
        serde_json::from_slice(&std::fs::read(output.join(relative))?)?;
    ensure!(
        evidence["passed"] == true,
        "Independent video gate has not passed"
    );
    let path = output.join("report.json");
    let mut report: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
    ensure!(report.is_object(), "Smoke summary must be an object");
    report["passed"] = true.into();
    report["status"] = "completed".into();
    report[key] = serde_json::json!({"passed":true,"report":relative});
    std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
    Ok(())
}

/// Opt-in native-window endurance gate; ordinary 45-stage smoke stays unchanged.
pub(super) struct PreviewSoak {
    duration: Duration,
    started: Option<Instant>,
    run_directory: Option<PathBuf>,
    round_directory: Option<PathBuf>,
    round: u64,
    completed_rounds: u64,
    captures: u64,
    switches: u64,
    exports: u64,
    evidence_png_bytes: u64,
    last_signature: Option<serde_json::Value>,
    scenes: Vec<std::sync::Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
    images: Vec<std::sync::Weak<DecodedImage>>,
    observed_scenes: u64,
    observed_images: u64,
    released_scenes: u64,
    released_images: u64,
    last_state: serde_json::Value,
}

impl PreviewSoak {
    pub(super) fn from_env(enabled: bool) -> Result<Option<Self>> {
        if !enabled {
            return Ok(None);
        }
        let Some(value) = std::env::var_os("RA2_EDITOR_PREVIEW_SOAK_SECONDS") else {
            return Ok(None);
        };
        let seconds: u64 = value
            .to_str()
            .context("RA2_EDITOR_PREVIEW_SOAK_SECONDS must be UTF-8")?
            .parse()
            .context("RA2_EDITOR_PREVIEW_SOAK_SECONDS must be a positive integer")?;
        ensure!(
            seconds > 0,
            "RA2_EDITOR_PREVIEW_SOAK_SECONDS must be greater than zero"
        );
        Ok(Some(Self {
            duration: Duration::from_secs(seconds),
            started: None,
            run_directory: None,
            round_directory: None,
            round: 0,
            completed_rounds: 0,
            captures: 0,
            switches: 0,
            exports: 0,
            evidence_png_bytes: 0,
            last_signature: None,
            scenes: Vec::new(),
            images: Vec::new(),
            observed_scenes: 0,
            observed_images: 0,
            released_scenes: 0,
            released_images: 0,
            last_state: serde_json::Value::Null,
        }))
    }

    fn observe(
        &mut self,
        browser: &crate::asset_preview::Browser,
        ctx: &egui::Context,
    ) -> Result<()> {
        let state = browser.smoke_soak_observe(ctx, &mut self.scenes, &mut self.images)?;
        self.observed_scenes += state["new_scenes"].as_u64().unwrap_or(0);
        self.observed_images += state["new_images"].as_u64().unwrap_or(0);
        self.released_scenes += state["released_scenes"].as_u64().unwrap_or(0);
        self.released_images += state["released_images"].as_u64().unwrap_or(0);
        self.last_state = state;
        Ok(())
    }

    fn record_capture(&mut self, stage: u8, probe: &serde_json::Value) {
        self.captures += 1;
        if stage == 30 {
            self.exports += 1;
        }
        // Count successful captured changes, never repaints or repeated signatures.
        let signature = serde_json::json!({
            "name": probe["name"], "frame": probe["frame"], "parts": probe["parts"],
            "style": probe["style"], "projection": probe["projection"], "eye": probe["eye"],
            "native_enabled": probe["native_enabled"],
        });
        if self
            .last_signature
            .as_ref()
            .is_some_and(|old| *old != signature)
        {
            self.switches += 1;
        }
        self.last_signature = Some(signature);
    }

    fn report(&self, passed: bool) -> serde_json::Value {
        serde_json::json!({
            "enabled": true, "passed": passed,
            "scope": "native window 29..45 repeat endurance after independent complete 45-stage baseline; no P3 completion or GPU allocator leak proof",
            "requested_seconds": self.duration.as_secs(),
            "elapsed_seconds": self.started.map_or(0., |started| started.elapsed().as_secs_f64()),
            "clock": "std::time::Instant; starts after baseline 45-stage acceptance",
            "stage_watchdog_seconds": 60, "total_grace_seconds": 180,
            "minimum_successful_switches": 100, "successful_switches": self.switches,
            "switch_counter_scope": "distinct successfully captured model/frame/part pose/visibility/camera/projection/style/native mode signatures; baseline excluded",
            "completed_rounds": self.completed_rounds, "active_round": self.round,
            "completed_window_captures": self.captures, "verified_async_png_exports": self.exports,
            "evidence_png_bytes": self.evidence_png_bytes,
            "evidence_bytes_scope": "actual file metadata lengths of successful repeat window PNGs and verified async PNG exports; excludes baseline and JSON reports",
            "window_capture_policy": "all 17 stages of every round; no unscreened round counted as pixel verified",
            "observed_scenes": self.observed_scenes, "released_scenes": self.released_scenes,
            "minimum_observed_scenes": 100, "minimum_released_scenes": 100,
            "actual_scene_open_release_gate_passed": self.observed_scenes>=100 && self.released_scenes>=100,
            "actual_scene_open_release_scope": "Distinct Scene3d instances actually opened/observed and last strong references released in the SAME Browser; baseline included with persistent Weak tracking. Not unmount/remount or in-flight cancellation coverage.",
            "lifecycle_tracking_scope": "Persistent Weak tables span all successful baseline stages and every repeat; expected missing-resource/format-notice stages do not fail observation early.",
            "total_watchdog_clock": if self.started.is_some() {"soak.started + requested duration + 180 seconds grace"} else {"app.started + 180 seconds baseline budget"},
            "observed_images": self.observed_images, "released_images": self.released_images,
            "final_state": self.last_state, "evidence_directory": self.run_directory,
            "active_round_directory": self.round_directory,
            "baseline_45stage_verified": self.started.is_some(),
            "repeat_stage_range": [29,45], "expected_stages_per_round": 17,
            "p3_complete": false,
        })
    }
}

/// Separate opt-in GLB extension. It must never change the 45-stage/soak gate.
pub(super) struct PreviewGlbSmoke {
    pub(super) include_art: bool,
    pub(super) art_slope_step: u8,
    pub(super) include_model_compare: bool,
    pub(super) model_compare: Option<preview_model_compare_smoke::ModelCompareSmoke>,
    pub(super) include_objects: bool,
    pub(super) include_audio: bool,
    pub(super) include_video: bool,
    pub(super) video: Option<preview_video_smoke::VideoSmoke>,
    pub(super) audio: Option<preview_audio_smoke::AudioSmoke>,
    pub(super) objects: Option<crate::app_preview_objects_smoke::ObjectsSmoke>,
    pub(super) directory: Option<PathBuf>,
    pub(super) base_source: Option<ra2_map_assets::preview::PreviewSource>,
    pub(super) sources: Option<[ra2_map_assets::preview::PreviewSource; 3]>,
    pub(super) configured: bool,
    pub(super) input_step: u8,
    pub(super) playback: Option<(Instant, f32)>,
    pub(super) playback_evidence: Option<serde_json::Value>,
    pub(super) scenes: Vec<std::sync::Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
    pub(super) images: Vec<std::sync::Weak<DecodedImage>>,
}

impl PreviewGlbSmoke {
    pub(super) fn from_env(enabled: bool) -> Result<Option<Self>> {
        if !enabled {
            return Ok(None);
        }
        let Some(value) = std::env::var_os("RA2_EDITOR_PREVIEW_GLB_SMOKE") else {
            return Ok(None);
        };
        ensure!(
            matches!(
                value.to_str(),
                Some("0" | "1" | "2" | "3" | "4" | "5" | "6")
            ),
            "RA2_EDITOR_PREVIEW_GLB_SMOKE must be 0 (off), 1 (raw GLB), 2 (raw GLB and ART), 3 (raw GLB, ART and P5 objects), 4 (also P6 audio), 5 (also P7 video), or 6 (also the same-source map GLB comparison)"
        );
        if value == "0" {
            return Ok(None);
        }
        let level = value
            .to_str()
            .and_then(|value| value.parse::<u8>().ok())
            .context("Invalid preview smoke level")?;
        Ok(Some(Self {
            include_art: level >= 2,
            art_slope_step: 0,
            include_model_compare: level >= 6,
            model_compare: None,
            include_objects: level >= 3,
            include_audio: level >= 4,
            include_video: level >= 5,
            video: None,
            audio: None,
            objects: None,
            directory: None,
            base_source: None,
            sources: None,
            configured: false,
            input_step: 0,
            playback: None,
            playback_evidence: None,
            scenes: Vec::new(),
            images: Vec::new(),
        }))
    }
}

pub(super) struct SmokeRunner {
    pub(super) smoke_output: Option<PathBuf>,
    pub(super) smoke_source: Option<ra2_map_assets::preview::PreviewSource>,
    pub(super) smoke_baseline_scenes:
        Vec<std::sync::Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
    pub(super) smoke_baseline_images: Vec<std::sync::Weak<DecodedImage>>,
    pub(super) preview_video_long: Option<preview_video_long::LongVideoSmoke>,
    pub(super) preview_video_transport: Option<preview_video_transport::TransportSmoke>,
    pub(super) preview_soak: Option<PreviewSoak>,
    pub(super) preview_glb: Option<PreviewGlbSmoke>,
    pub(super) preview_aircraft: Option<preview_aircraft_smoke::AircraftSmoke>,
    pub(super) preview_vehicle: Option<preview_vehicle_smoke::VehicleSmoke>,
    pub(super) preview_building: Option<preview_building_smoke::BuildingSmoke>,
    pub(super) smoke_outcome: SmokeOutcome,
    pub(super) screenshot_requested: bool,
    pub(super) browser_capture: u8,
    pub(super) browser_capture_started: Instant,
    pub(super) started: Instant,
    pub(super) p2_smoke: bool,
}

impl SmokeRunner {
    pub(super) fn new(
        smoke_output: Option<PathBuf>,
        p2_smoke: bool,
        show_map: bool,
        initial_map: Option<&str>,
        smoke_outcome: SmokeOutcome,
    ) -> Result<Self> {
        let enabled = smoke_output.is_some();
        Ok(Self {
            preview_building: preview_building_smoke::BuildingSmoke::from_env(
                enabled,
                initial_map,
            )?,
            preview_vehicle: preview_vehicle_smoke::VehicleSmoke::from_env(enabled, show_map)?,
            preview_aircraft: preview_aircraft_smoke::AircraftSmoke::from_env(enabled, show_map)?,
            preview_video_long: preview_video_long::LongVideoSmoke::from_env(enabled, show_map)?,
            preview_video_transport: preview_video_transport::TransportSmoke::from_env(
                enabled, show_map,
            )?,
            preview_soak: PreviewSoak::from_env(enabled && !show_map)?,
            preview_glb: PreviewGlbSmoke::from_env(enabled && !show_map)?,
            smoke_output,
            smoke_source: None,
            smoke_baseline_scenes: Vec::new(),
            smoke_baseline_images: Vec::new(),
            smoke_outcome,
            screenshot_requested: false,
            browser_capture: 0,
            browser_capture_started: Instant::now(),
            started: Instant::now(),
            p2_smoke,
        })
    }
}

impl super::EditorApp {
    fn soak_checkpoint(&self, output: &std::path::Path, passed: bool) -> Result<()> {
        let Some(soak) = &self.smoke.preview_soak else {
            return Ok(());
        };
        let evidence = soak.report(passed);
        let path = output.join("report.json");
        let mut report: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
        report["soak"] = evidence.clone();
        report["passed"] = passed.into();
        std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
        std::fs::write(
            output.join("soak-report.json"),
            serde_json::to_vec_pretty(&evidence)?,
        )?;
        if let Some(run) = &soak.run_directory {
            std::fs::write(
                run.join("soak-report.json"),
                serde_json::to_vec_pretty(&evidence)?,
            )?;
        }
        Ok(())
    }

    // Called only after stage 45 has passed all screenshot and coverage checks.
    fn soak_next_round(&mut self, output: &std::path::Path) -> Result<bool> {
        let Some(soak) = &mut self.smoke.preview_soak else {
            return Ok(false);
        };
        if soak.started.is_none() {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let run = output.join(format!("soak-{stamp}-{}", std::process::id()));
            std::fs::create_dir(&run)?;
            let mut baseline: serde_json::Value =
                serde_json::from_slice(&std::fs::read(output.join("report.json"))?)?;
            baseline["passed"] = true.into();
            baseline["scope"] = "independent complete 45-stage baseline before soak".into();
            std::fs::write(
                run.join("baseline-report.json"),
                serde_json::to_vec_pretty(&baseline)?,
            )?;
            soak.run_directory = Some(run);
            soak.started = Some(Instant::now());
        } else {
            soak.completed_rounds += 1;
            ensure!(
                soak.captures == soak.completed_rounds * 17
                    && soak.exports == soak.completed_rounds,
                "soak 每轮必须有 17 张独立窗口截图及一次已验证异步 PNG 导出"
            );
            ensure!(
                soak.last_state["final_restored_and_drained"] == true
                    && soak.observed_scenes == soak.released_scenes
                    && soak.observed_images == soak.released_images + 1,
                "soak 轮末未恢复 gi 或仍有场景/请求/导出残留"
            );
            let passed = soak
                .started
                .is_some_and(|start| start.elapsed() >= soak.duration)
                && soak.switches >= 100
                && soak.observed_scenes >= 100
                && soak.released_scenes >= 100;
            let path = soak
                .round_directory
                .as_ref()
                .context("soak 缺少当前轮目录")?
                .join("report.json");
            let mut report: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            report["soak"] = soak.report(passed);
            std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
            if passed {
                self.soak_checkpoint(output, true)?;
                return Ok(false);
            }
        }
        soak.round += 1;
        let directory = soak
            .run_directory
            .as_ref()
            .context("soak 没有证据目录")?
            .join(format!("round-{:06}", soak.round));
        // create_dir rejects an existing round: no earlier evidence can be reused.
        std::fs::create_dir(&directory)?;
        let report = serde_json::json!({
            "passed": false, "scope": "fresh 29..45 soak round; original 1..28 are baseline only",
            "round": soak.round, "baseline_report": "../baseline-report.json",
            "fixture_manifest": output.join("browser-fixtures.json"),
            "soak": soak.report(false), "p3": {"complete": false},
        });
        std::fs::write(
            directory.join("report.json"),
            serde_json::to_vec_pretty(&report)?,
        )?;
        soak.round_directory = Some(directory.clone());
        self.smoke.browser_capture = 29;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        self.soak_checkpoint(output, false)?;
        self.browser.smoke_begin3d(29, &directory)?;
        Ok(true)
    }

    fn save_independent_video_success(&self) -> Result<()> {
        let gate = if self.smoke.preview_video_long.is_some() {
            Some((
                "native_video_long_smoke",
                "native-video-long/video-long-report.json",
            ))
        } else if self.smoke.preview_video_transport.is_some() {
            Some((
                "native_video_transport_smoke",
                "native-video-transport/video-transport-report.json",
            ))
        } else {
            None
        };
        let Some((key, relative)) = gate else {
            return Ok(());
        };
        let output = self
            .smoke
            .smoke_output
            .as_ref()
            .context("Video smoke output missing")?;
        save_video_smoke_summary(output, key, relative)
    }

    pub(super) fn finish_smoke(&mut self, ctx: &egui::Context, result: Result<()>) {
        let outcome = result
            .and_then(|()| self.save_independent_video_success())
            .map_err(|e| format!("{e:#}"));
        if let Err(error) = &outcome {
            self.smoke_audio_failure(error);
            self.smoke_video_failure(error);
            self.smoke_long_video_failure(error);
            self.smoke_transport_video_failure(error);
            log::error!("Editor smoke failed: {error}");
            if let Some(output) = &self.smoke.smoke_output {
                if let Some(soak) = &mut self.smoke.preview_soak {
                    let _ = soak.observe(&self.browser, &self.ctx);
                }
                let _ = self.soak_checkpoint(output, false);
                if let Some(soak) = &self.smoke.preview_soak
                    && let Some(directory) = &soak.round_directory
                {
                    let path = directory.join("report.json");
                    let mut report: serde_json::Value = std::fs::read(&path)
                        .ok()
                        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                        .unwrap_or_else(|| serde_json::json!({}));
                    report["passed"] = false.into();
                    report["error"] = error.clone().into();
                    report["failed_browser_stage"] = self.smoke.browser_capture.into();
                    report["soak"] = soak.report(false);
                    let _ = std::fs::write(path, report.to_string());
                }
                // Keep successful stage evidence when a later fixture fails.
                let path = output.join("report.json");
                let mut report: serde_json::Value = std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .filter(serde_json::Value::is_object)
                    .unwrap_or_else(|| serde_json::json!({}));
                report["passed"] = false.into();
                report["error"] = error.clone().into();
                report["failed_browser_stage"] = self.smoke.browser_capture.into();
                let _ = std::fs::write(path, report.to_string());
            }
        }
        *self.smoke.smoke_outcome.lock().expect("smoke outcome") = Some(outcome);
        self.map.close_smoke(ctx);
    }

    pub(super) fn smoke(&mut self, ctx: &egui::Context) {
        let Some(output) = self.smoke.smoke_output.clone() else {
            return;
        };
        if self
            .smoke
            .smoke_outcome
            .lock()
            .expect("smoke outcome")
            .is_some()
        {
            return;
        }
        if self.smoke.preview_video_transport.is_some() {
            self.smoke_transport_video(ctx);
            return;
        }
        if self.smoke.preview_video_long.is_some() {
            self.smoke_long_video(ctx);
            return;
        }
        let (watchdog_started, total_limit, watchdog_scope) = match self.smoke.preview_soak.as_ref()
        {
            Some(soak) if soak.started.is_some() => (
                soak.started.expect("active soak clock"),
                soak.duration.saturating_add(Duration::from_secs(180)),
                "soak.started (baseline excluded)",
            ),
            _ if self.smoke.preview_aircraft.is_some()
                || self.smoke.preview_vehicle.is_some()
                || self.smoke.preview_building.is_some() =>
            {
                (
                    self.smoke.started,
                    Duration::from_secs(300),
                    "app.started (independent aircraft smoke)",
                )
            }
            _ => (
                self.smoke.started,
                Duration::from_secs(
                    if self
                        .smoke
                        .preview_glb
                        .as_ref()
                        .is_some_and(|smoke| smoke.include_video)
                    {
                        600
                    } else if self.smoke.preview_glb.is_some() {
                        300
                    } else {
                        180
                    },
                ),
                "app.started (baseline/ordinary smoke)",
            ),
        };
        if watchdog_started.elapsed() > total_limit {
            self.finish_smoke(
                ctx,
                Err(anyhow::anyhow!(
                    "烟测总看门狗超过 {} 秒（含 grace）；clock={watchdog_scope}",
                    total_limit.as_secs()
                )),
            );
            return;
        }
        if self.smoke.browser_capture > 0 {
            self.smoke_browser(ctx, &output);
            return;
        }
        if let Some(error) = &self.error {
            self.finish_smoke(ctx, Err(anyhow::anyhow!(error.clone())));
            return;
        }
        if let Some(loaded) = &self.loaded {
            let result = (|| -> Result<()> {
                std::fs::create_dir_all(&output)?;
                let tile_check = self.renderer.verify_and_save(
                    &self.gpu.device,
                    &self.gpu.queue,
                    &loaded.tile,
                    &loaded.assets.tile,
                    &output.join("tmp.png"),
                )?;
                let sprite_check = self.renderer.verify_and_save(
                    &self.gpu.device,
                    &self.gpu.queue,
                    &loaded.sprite,
                    &loaded.assets.sprite,
                    &output.join("shp.png"),
                )?;
                let info = self.gpu.adapter.get_info();
                let report = serde_json::json!({
                    "gpu_readback_scope": "offscreen TMP/SHP upload verification; native workbench captures are recorded by browser stages",
                    "game_directory": self.selection.directory,
                    "theater": "TEMPERATE", "wgpu_version": "31.0.1",
                    "gpu": { "name": info.name, "backend": format!("{:?}", info.backend), "target": format!("{:?}", self.gpu.target_format) },
                    "device_owner": "eframe", "additional_device_created": false,
                    "tile": { "asset": loaded.assets.tile.info, "gpu_readback": tile_check },
                    "sprite": { "asset": loaded.assets.sprite.info, "gpu_readback": sprite_check },
                    "archives": loaded.assets.archive_count, "tileset_slots": loaded.assets.tileset_slots,
                });
                std::fs::write(
                    output.join("report.json"),
                    serde_json::to_vec_pretty(&report)?,
                )?;
                Ok(())
            })();
            if let Err(error) = result {
                self.finish_smoke(ctx, Err(error));
                return;
            }
            // The deleted dual-image page is not needed to verify uploads.
            // Start native-window acceptance in the real workbench directly.
            self.smoke.browser_capture = 1;
            self.smoke.browser_capture_started = Instant::now();
            self.smoke.screenshot_requested = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(900., 600.)));
        }
        ctx.request_repaint_after(Duration::from_millis(16));
    }

    pub(super) fn smoke_browser(&mut self, ctx: &egui::Context, output: &std::path::Path) {
        let root_output = output;
        let round_output = self
            .smoke
            .preview_soak
            .as_ref()
            .and_then(|soak| soak.round_directory.clone());
        let repeating = round_output.is_some();
        let output = round_output.as_deref().unwrap_or(root_output);
        if self.smoke.browser_capture_started.elapsed() > Duration::from_secs(60) {
            self.finish_smoke(
                ctx,
                Err(anyhow::anyhow!(
                    "browser stage {} 超过逐阶段 60 秒看门狗；round {:?}",
                    self.smoke.browser_capture,
                    round_output
                )),
            );
            return;
        }
        // Keep the same Weak registry throughout baseline and repeat. Stage 3
        // intentionally decodes a missing resource and stage 9 shows a notice:
        // their own probes must accept/reject those outcomes, not observe().
        if self.smoke.browser_capture <= 45 && !matches!(self.smoke.browser_capture, 3 | 9) {
            let result = if let Some(soak) = &mut self.smoke.preview_soak {
                soak.observe(&self.browser, ctx)
            } else {
                self.browser
                    .smoke_soak_observe(
                        ctx,
                        &mut self.smoke.smoke_baseline_scenes,
                        &mut self.smoke.smoke_baseline_images,
                    )
                    .map(|_| ())
            };
            if let Err(error) = result {
                self.finish_smoke(ctx, Err(error));
                return;
            }
        }
        let mut probe = match if (90..=92).contains(&self.smoke.browser_capture) {
            self.smoke_model_compare_probe(ctx)
        } else if (78..=86).contains(&self.smoke.browser_capture) {
            self.smoke_video_probe(ctx)
        } else if (72..=77).contains(&self.smoke.browser_capture) {
            self.smoke_audio_probe(ctx)
        } else if (67..=71).contains(&self.smoke.browser_capture) {
            self.smoke_objects_probe(ctx)
        } else if (62..=66).contains(&self.smoke.browser_capture) {
            self.smoke_art_probe(ctx)
        } else if (46..=61).contains(&self.smoke.browser_capture) {
            self.smoke_glb_probe(ctx)
        } else if self.smoke.browser_capture == 3 {
            self.browser.smoke_expected_error()
        } else if self.smoke.browser_capture == 9 {
            self.browser.smoke_expected_notice()
        } else if (11..=27).contains(&self.smoke.browser_capture) {
            self.browser.smoke_fixture_probe(self.smoke.browser_capture)
        } else if (29..=44).contains(&self.smoke.browser_capture) {
            self.browser.smoke3d_probe(ctx, self.smoke.browser_capture)
        } else {
            self.browser.smoke_probe()
        } {
            Ok(Some(probe)) => probe,
            Ok(None) => {
                ctx.request_repaint_after(Duration::from_millis(20));
                return;
            }
            Err(error) => {
                self.finish_smoke(ctx, Err(error));
                return;
            }
        };
        if self.smoke.browser_capture == 6 {
            let count = self
                .loaded
                .as_ref()
                .map_or(1, |loaded| loaded.assets.sprite.info.count);
            let starting_frame = 17.min(count.saturating_sub(1));
            if count > 1 && probe["frame"].as_u64() == Some(starting_frame as u64) {
                ctx.request_repaint_after(Duration::from_millis(20));
                return;
            }
            self.browser.pause();
        }
        if self.smoke.browser_capture == 7 {
            match self
                .browser
                .smoke_verify_export(&output.join("browser-export.png"))
            {
                Ok(true) => {}
                Ok(false) => {
                    ctx.request_repaint_after(Duration::from_millis(20));
                    return;
                }
                Err(error) => {
                    self.finish_smoke(ctx, Err(error));
                    return;
                }
            }
        }
        if self.smoke.browser_capture == 30 {
            match self
                .browser
                .smoke3d_export_ready(&output.join("browser-3d-snapshot.png"))
            {
                Ok(true) => {}
                Ok(false) => {
                    ctx.request_repaint_after(Duration::from_millis(20));
                    return;
                }
                Err(error) => {
                    self.finish_smoke(ctx, Err(error));
                    return;
                }
            }
        }
        if self.smoke.browser_capture == 45 {
            let state = if let Some(soak) = &self.smoke.preview_soak {
                Ok(soak.last_state.clone())
            } else {
                self.browser.smoke_soak_observe(
                    ctx,
                    &mut self.smoke.smoke_baseline_scenes,
                    &mut self.smoke.smoke_baseline_images,
                )
            };
            match state {
                Ok(state) if state["final_restored_and_drained"] == true => {
                    probe["final_state"] = state;
                }
                Ok(_) => {
                    ctx.request_repaint_after(Duration::from_millis(20));
                    return;
                }
                Err(error) => {
                    self.finish_smoke(ctx, Err(error));
                    return;
                }
            }
        }
        if self.smoke.browser_capture_started.elapsed() < Duration::from_millis(500) {
            ctx.request_repaint_after(Duration::from_millis(50));
            return;
        }
        if !self.smoke.screenshot_requested {
            self.smoke.screenshot_requested = true;
            crate::screen_capture::request(ctx);
            return;
        }
        let Some(image) = crate::screen_capture::take(ctx) else {
            ctx.request_repaint_after(Duration::from_millis(20));
            return;
        };
        let name = match self.smoke.browser_capture {
            1 => "browser-compact",
            2 => "browser",
            3 => "browser-error",
            4 => "browser-tmp",
            5 => "browser-frame17",
            6 => "browser-playback",
            7 => "browser-export",
            8 => "browser-sha",
            9 => "browser-format-notice",
            10 => "browser-restored",
            stage => crate::asset_preview::Browser::smoke_stage_name(stage),
        };
        if (90..=92).contains(&self.smoke.browser_capture) {
            if let Err(error) = self.smoke_model_compare_capture(ctx, &image, probe, output) {
                self.finish_smoke(ctx, Err(error));
            }
            return;
        }
        if (78..=86).contains(&self.smoke.browser_capture) {
            if let Err(error) = self.smoke_video_capture(ctx, &image, probe, output) {
                self.finish_smoke(ctx, Err(error));
            }
            return;
        }
        if (72..=77).contains(&self.smoke.browser_capture) {
            if let Err(error) = self.smoke_audio_capture(ctx, &image, probe, output) {
                self.finish_smoke(ctx, Err(error));
            }
            return;
        }
        if (67..=71).contains(&self.smoke.browser_capture) {
            if let Err(error) = self.smoke_objects_capture(ctx, &image, probe, output) {
                self.finish_smoke(ctx, Err(error));
            }
            return;
        }
        if (62..=66).contains(&self.smoke.browser_capture) {
            if let Err(error) = self.smoke_art_capture(ctx, &image, probe, output) {
                self.finish_smoke(ctx, Err(error));
            }
            return;
        }
        if (46..=61).contains(&self.smoke.browser_capture) {
            if let Err(error) = self.smoke_glb_capture(ctx, &image, probe, output) {
                self.finish_smoke(ctx, Err(error));
            }
            return;
        }
        let result = (|| -> Result<()> {
            let synthetic = (11..=27).contains(&self.smoke.browser_capture);
            let real3d = (29..=40).contains(&self.smoke.browser_capture);
            let synthetic3d = (41..=44).contains(&self.smoke.browser_capture);
            probe["coverage"] = if real3d {
                "real3d"
            } else if synthetic3d {
                "synthetic3d"
            } else if synthetic {
                "synthetic-fixture"
            } else if matches!(self.smoke.browser_capture, 3 | 9) {
                "error-or-format-notice"
            } else {
                "real-game-resource"
            }
            .into();
            probe["screenshot"] = format!("{name}-window.png").into();
            probe["manual_window_review"] = "pending".into();
            let rgba: Vec<u8> = image
                .pixels()
                .iter()
                .flat_map(|pixel| pixel.to_array())
                .collect();
            image::save_buffer(
                output.join(format!("{name}-window.png")),
                &rgba,
                image.resolution()[0] as u32,
                image.resolution()[1] as u32,
                image::ColorType::Rgba8,
            )?;
            // Persist the captured window even if pixel sampling below fails.
            if synthetic {
                let samples = self.browser.smoke_fixture_window(ctx, &image)?;
                probe["window_opaque_pixel_samples"] = samples.into();
            }
            if (real3d && self.smoke.browser_capture != 39) || synthetic3d {
                probe["gpu_window"] =
                    self.browser
                        .smoke3d_window(ctx, &image, self.smoke.browser_capture, output)?;
            }
            if self.smoke.browser_capture == 39 {
                probe["fixednative_window"] =
                    self.browser.smoke_fixednative_window(ctx, &image, output)?;
            }
            if self.smoke.browser_capture == 29 {
                let size = self
                    .browser
                    .smoke_request3d_export(ctx, output.join("browser-3d-snapshot.png"))?;
                probe["export_snapshot_size"] = serde_json::json!(size);
            }
            if self.smoke.browser_capture == 30 {
                probe["async_png_export"] = self.browser.smoke_verify3d_export(output)?;
            }
            let path = output.join("report.json");
            let mut report: serde_json::Value = serde_json::from_slice(&std::fs::read(&path)?)?;
            if matches!(self.smoke.browser_capture, 39 | 40) {
                let previous = &report[crate::asset_preview::Browser::smoke_stage_name(38)];
                // Persist both serialized contracts before a cross-stage assertion
                // can abort report insertion. Never weaken the restoration gate.
                let diagnostic = serde_json::json!({"stage":self.smoke.browser_capture,
                    "current":&probe,"stage38":previous});
                std::fs::write(
                    output.join(format!("{name}-stage-probe.json")),
                    serde_json::to_vec_pretty(&diagnostic)?,
                )?;
                std::fs::write(
                    output.join("stage-probe.json"),
                    serde_json::to_vec_pretty(&diagnostic)?,
                )?;
                ensure!(
                    probe["scene_identity"] == previous["scene_identity"]
                        && probe["frame"] == 1
                        && probe["retained_view3d"] == true,
                    "fixednative 往返没有保留真实 shad 场景和非零帧"
                );
                if self.smoke.browser_capture == 40 {
                    ensure!(
                        probe["native_enabled"] == false
                            && crate::asset_preview::Browser::smoke_restored_view_f32_eq(
                                &probe, previous
                            )
                            && probe["style"] == previous["style"],
                        "fixednative 关闭后未恢复相同自由三维姿态、相机和样式"
                    );
                    probe["free3d_restore_float_contract"] = "pose/bounds/fit_bounds/eye: exact f32 bits; other part metadata and stage fields: strict JSON".into();
                    probe["free3d_restored_verified"] = true.into();
                }
            }
            // Make the current, fully checked screenshot visible to coverage accounting.
            report[name] = probe.clone();
            let group = if real3d {
                "real3d"
            } else if synthetic3d {
                "synthetic3d"
            } else if synthetic {
                "synthetic_fixtures"
            } else if matches!(self.smoke.browser_capture, 3 | 9) {
                "error_and_notice"
            } else {
                "real_game_resources"
            };
            report["coverage"][group]["stages"][name] = true.into();
            report["coverage"]["real_game_resources"]["passed"] =
                (!repeating && self.smoke.browser_capture >= 10).into();
            report["coverage"]["real_game_resources"]["note"] =
                "Installation assets exercised by the original stages, not generated fixtures."
                    .into();
            report["coverage"]["synthetic_fixtures"]["passed"] =
                (!repeating && self.smoke.browser_capture >= 27).into();
            report["coverage"]["synthetic_fixtures"]["note"] = "Procedurally authored fixtures only; these do not establish real-game PCX/APNG/WebP/mask/TMP coverage.".into();
            report["coverage"]["synthetic_fixtures"]["manifest"] = "browser-fixtures.json".into();
            // Stage proofs, not blanket P3 completion. Never fold authored 3D
            // animation into installation assets or the existing 2D fixtures.
            for (group, first, last, note) in [
                (
                    "real3d",
                    29u8,
                    40u8,
                    "Installation VXL: Studio/orbit/orthographic/Game-VPL/visibility/turret/three distinct models, real shad HVA frame0/frame1, production fixednative UI and retained free 3D restoration; screenshot pixels required.",
                ),
                (
                    "synthetic3d",
                    41,
                    44,
                    "Hand-authored two-part VXL and two-frame HVA; frame0/frame1, Normals and Unlit. Not real-game HVA animation coverage.",
                ),
            ] {
                let completed = (first..=last)
                    .filter(|stage| {
                        report["coverage"][group]["stages"]
                            [crate::asset_preview::Browser::smoke_stage_name(*stage)]
                        .as_bool()
                            == Some(true)
                    })
                    .count();
                report["coverage"][group]["completed_stages"] = completed.into();
                report["coverage"][group]["expected_stages"] = (last - first + 1).into();
                report["coverage"][group]["passed"] =
                    (completed == usize::from(last - first + 1)).into();
                report["coverage"][group]["note"] = note.into();
            }
            report["coverage"]["synthetic3d"]["manifest"] = "browser-fixtures.json".into();
            let real_hva_verified = report[crate::asset_preview::Browser::smoke_stage_name(37)]["real_hva_pose_change_verified"]
                == true
                && report[crate::asset_preview::Browser::smoke_stage_name(38)]["gpu_window"]["comparison"]
                    ["real_multiframe_hva"]
                    == true;
            report["coverage"]["real3d"]["real_multiframe_hva_verified"] = real_hva_verified.into();
            report["coverage"]["real3d"]["real_hva_model"] = "shad.vxl".into();
            report["coverage"]["real3d"]["real_hva_frames"] = serde_json::json!([0, 1]);
            let fixednative_verified = report[crate::asset_preview::Browser::smoke_stage_name(39)]
                ["production_vxl_raster_verified"]
                == true
                && report[crate::asset_preview::Browser::smoke_stage_name(39)]["fixednative_window"]
                    ["matches_production_rgba"]
                    == true
                && report[crate::asset_preview::Browser::smoke_stage_name(40)]["free3d_restored_verified"]
                    == true;
            report["coverage"]["real3d"]["fixednative_ui_verified"] = fixednative_verified.into();
            for (group, stages) in [
                ("real_hva_animation", [37, 38]),
                ("fixednative_ui", [39, 40]),
            ] {
                let completed = stages
                    .into_iter()
                    .filter(|stage| {
                        report["coverage"]["real3d"]["stages"]
                            [crate::asset_preview::Browser::smoke_stage_name(*stage)]
                            == true
                    })
                    .count();
                report["coverage"]["real3d"][group] = serde_json::json!({
                    "range": stages, "completed_stages": completed, "expected_stages": 2,
                    "passed": if group == "real_hva_animation" { real_hva_verified } else { fixednative_verified },
                });
            }
            let gpu_stages = (29..=40).filter(|stage| *stage != 39)
                .filter(|stage| report[crate::asset_preview::Browser::smoke_stage_name(*stage)]
                    ["gpu_window"]["observed_nonempty_gpu_screenshots"] == 1).count();
            report["coverage"]["real3d"]["completed_gpu_stages"] = gpu_stages.into();
            report["coverage"]["real3d"]["expected_gpu_stages"] = 11.into();
            let final_stage = self.smoke.preview_glb.as_ref().map_or(45, |glb| {
                if glb.include_video {
                    86
                } else if glb.include_audio {
                    77
                } else if glb.include_objects {
                    71
                } else if glb.include_art {
                    66
                } else {
                    61
                }
            });
            report["browser_smoke"] = serde_json::json!({
                "completed_stages": if repeating { self.smoke.browser_capture - 28 } else { self.smoke.browser_capture },
                "expected_stages": if repeating { 17 } else { final_stage },
                "first_stage": if repeating {29} else {1},
                "real3d_range": [29,40], "synthetic3d_range": [41,44],
                "final_restore_stage": final_stage,
                "p3_restore_stage": 45,
            });
            let real_models: Vec<_> = [29, 35, 36]
                .into_iter()
                .filter_map(|stage| {
                    if stage == self.smoke.browser_capture {
                        probe["name"].as_str()
                    } else {
                        report[crate::asset_preview::Browser::smoke_stage_name(stage)]["name"]
                            .as_str()
                    }
                    .map(str::to_owned)
                })
                .collect();
            let distinct_models = real_models
                .iter()
                .map(|name| name.to_ascii_lowercase())
                .collect::<std::collections::BTreeSet<_>>()
                .len();
            report["coverage"]["real3d"]["model_names"] = serde_json::json!(real_models);
            report["coverage"]["real3d"]["distinct_model_count"] = distinct_models.into();
            report["coverage"]["real3d"]["expected_distinct_model_count"] = 3.into();
            report["coverage"]["real3d"]["third_model_diversity_verified"] =
                (self.smoke.browser_capture >= 36 && distinct_models == 3).into();
            report["coverage"]["real3d"]["async_png_snapshot_verified"] =
                (self.smoke.browser_capture >= 30).into();
            let mut not_covered = vec!["full P3 acceptance", "native voxel-raster pixel parity"];
            if !real_hva_verified {
                not_covered.push("real-game multi-frame HVA animation");
            }
            if !fixednative_verified {
                not_covered.push("production fixednative UI round trip");
            }
            report["p3"] = serde_json::json!({"complete": false,
                "scope": "native viewport, real HVA pose changes, fixednative UI round trip and async PNG snapshot smoke stage evidence only",
                "not_covered": not_covered});
            report["manual_window_review"] = "pending".into();
            if self.smoke.browser_capture == 45 {
                ensure!(
                    probe["name"]
                        .as_str()
                        .is_some_and(|name| name.eq_ignore_ascii_case("gi.shp")),
                    "三维烟测结束没有恢复 gi.shp"
                );
                ensure!(
                    report["coverage"]["real3d"]["passed"] == true
                        && report["coverage"]["synthetic3d"]["passed"] == true
                        && report["coverage"]["real3d"]["third_model_diversity_verified"] == true
                        && real_hva_verified
                        && fixednative_verified
                        && gpu_stages == 11,
                    "三维验收阶段未全部完成，不能宣布 smoke passed"
                );
            }
            if repeating {
                let soak = self.smoke.preview_soak.as_mut().expect("active soak");
                let mut evidence_bytes =
                    std::fs::metadata(output.join(format!("{name}-window.png")))?.len();
                if self.smoke.browser_capture == 30 {
                    evidence_bytes +=
                        std::fs::metadata(output.join("browser-3d-snapshot.png"))?.len();
                }
                soak.evidence_png_bytes += evidence_bytes;
                soak.record_capture(self.smoke.browser_capture, &probe);
                probe["soak_round"] = soak.round.into();
                probe["soak_elapsed_seconds"] = soak
                    .started
                    .expect("soak clock")
                    .elapsed()
                    .as_secs_f64()
                    .into();
                probe["lifecycle"] = soak.last_state.clone();
                report["soak"] = soak.report(false);
                report["coverage"]["real_game_resources"]["note"] = "Only final gi restoration in this round; original 2D acceptance belongs to baseline-report.json".into();
                let manifest = serde_json::json!(root_output.join("browser-fixtures.json"));
                report["coverage"]["synthetic_fixtures"]["manifest"] = manifest.clone();
                report["coverage"]["synthetic3d"]["manifest"] = manifest;
            }
            if !repeating && let Some(soak) = &self.smoke.preview_soak {
                probe["lifecycle"] = soak.last_state.clone();
                report["soak"] = soak.report(false);
            }
            report[name] = probe;
            // Root is the overall run; each round report has only its own acceptance.
            report["passed"] = (self.smoke.browser_capture == 45
                && self.smoke.preview_glb.is_none()
                && (repeating || self.smoke.preview_soak.is_none()))
            .into();
            std::fs::write(path, serde_json::to_vec_pretty(&report)?)?;
            Ok(())
        })();
        if let Err(error) = result {
            self.finish_smoke(ctx, Err(error));
            return;
        }
        if repeating && let Err(error) = self.soak_checkpoint(root_output, false) {
            self.finish_smoke(ctx, Err(error));
            return;
        }
        if self.smoke.browser_capture == 45 && self.smoke.preview_soak.is_some() {
            match self.soak_next_round(root_output) {
                Ok(true) => {
                    ctx.request_repaint();
                    return;
                }
                Ok(false) => {
                    println!("Native preview soak passed: {}", root_output.display());
                    self.finish_smoke(ctx, Ok(()));
                    return;
                }
                Err(error) => {
                    self.finish_smoke(ctx, Err(error));
                    return;
                }
            }
        }
        self.smoke.browser_capture += 1;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        match self.smoke.browser_capture {
            2 => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1280., 800.))),
            3 => self
                .browser
                .smoke_open("__editor_missing_asset_smoke__.shp", 0),
            4 => self
                .browser
                .smoke_open(&self.selection.tmp_name, self.selection.sub_tile),
            5 => {
                let count = self
                    .loaded
                    .as_ref()
                    .map_or(1, |loaded| loaded.assets.sprite.info.count);
                self.browser
                    .smoke_open(&self.selection.shp_name, 17.min(count.saturating_sub(1)));
            }
            6 => self.browser.smoke_play(),
            7 => {
                if let Err(error) = self
                    .browser
                    .smoke_export(ctx, output.join("browser-export.png"))
                {
                    self.finish_smoke(ctx, Err(error));
                }
            }
            8 => self.browser.smoke_open("mouse.sha", 0),
            9 => self.browser.smoke_open("__editor_unknown_format__.ogg", 0),
            10 => self.browser.smoke_open(&self.selection.shp_name, 0),
            11 => {
                let result = (|| -> Result<()> {
                    let base = self.browser.smoke_current_source()?;
                    let source = crate::asset_preview::Browser::smoke_source(base, output)?;
                    self.browser.smoke_mount_source(source.clone());
                    self.smoke.smoke_source = Some(source);
                    self.browser.smoke_begin_fixture(11)
                })();
                if let Err(error) = result {
                    self.finish_smoke(ctx, Err(error));
                }
            }
            stage @ 12..=27 => {
                if let Err(error) = self.browser.smoke_begin_fixture(stage) {
                    self.finish_smoke(ctx, Err(error));
                }
            }
            28 => {
                self.browser.smoke_reset_options();
                self.browser.smoke_open(&self.selection.shp_name, 0);
            }
            46 if self.smoke.preview_glb.is_some() => {
                if let Err(error) = self.smoke_begin_glb(46, output) {
                    self.finish_smoke(ctx, Err(error));
                }
            }
            stage @ 29..=44 => {
                if let Err(error) = self.browser.smoke_begin3d(stage, output) {
                    self.finish_smoke(ctx, Err(error));
                }
            }
            45 => {
                self.browser.smoke_reset_options();
                self.browser.smoke_open("gi.shp", 0);
            }
            _ => {
                println!(
                    "Resource workbench + offscreen GPU smoke passed: {}",
                    output.display()
                );
                self.finish_smoke(ctx, Ok(()));
            }
        }
    }
}

impl EditorApp {
    pub(super) fn smoke_begin_glb(&mut self, stage: u8, output: &std::path::Path) -> Result<()> {
        use crate::asset_preview::Browser;
        if stage == 46 {
            let base = self.browser.smoke_current_source()?;
            let (directory, sources) = Browser::smoke_glb_sources(base.clone(), output)?;
            let glb = self
                .smoke
                .preview_glb
                .as_mut()
                .context("GLB extension disabled")?;
            glb.directory = Some(directory);
            glb.base_source = Some(base);
            glb.sources = Some(sources);
        }
        let glb = self
            .smoke
            .preview_glb
            .as_mut()
            .context("GLB extension disabled")?;
        glb.configured = false;
        glb.input_step = 0;
        glb.playback = None;
        glb.playback_evidence = None;
        match stage {
            46 | 50 | 51 | 52 | 58 | 59 => {
                let index = if matches!(stage, 50 | 51) {
                    2
                } else if stage == 58 {
                    1
                } else {
                    0
                };
                let source =
                    glb.sources.as_ref().context("GLB sources not prepared")?[index].clone();
                let name = if matches!(stage, 52 | 59) {
                    "drone.glb"
                } else {
                    "cube.glb"
                };
                // The production UI follows EditorApp's map source every frame.
                // Keep that authoritative source consistent with this mount.
                self.smoke.smoke_source = Some(source.clone());
                self.browser.smoke_glb_mount(source, name, stage != 51)?;
            }
            60 | 61 => {
                let source = glb
                    .base_source
                    .clone()
                    .context("Original source not retained")?;
                self.smoke.smoke_source = Some(source.clone());
                self.browser.smoke_glb_mount(
                    source,
                    if stage == 60 { "shad.vxl" } else { "gi.shp" },
                    true,
                )?;
            }
            _ => {}
        }
        Ok(())
    }

    pub(super) fn smoke_glb_probe(
        &mut self,
        ctx: &egui::Context,
    ) -> Result<Option<serde_json::Value>> {
        let stage = self.smoke.browser_capture;
        ensure!(
            self.smoke.smoke_source.as_ref() == Some(&self.browser.smoke_current_source()?),
            "GLB Browser mount and EditorApp map source diverged"
        );
        let Some(_) = self.browser.smoke_glb_probe(stage)? else {
            return Ok(None);
        };
        let glb = self
            .smoke
            .preview_glb
            .as_mut()
            .context("GLB extension disabled")?;
        if !glb.configured {
            if stage == 57
                && !self.browser.smoke_glb_export_submitted(
                    &glb.directory
                        .as_ref()
                        .context("GLB directory missing")?
                        .join("drone-snapshot.png"),
                )
            {
                ctx.request_repaint();
                return Ok(None);
            }
            if stage == 60 {
                // Reuse the proven real-shad setup, including grid/axes off.
                let Some(_) = self.browser.smoke3d_probe(ctx, 38)? else {
                    return Ok(None);
                };
            }
            if stage <= 59 {
                self.browser.smoke_glb_configure(stage)?;
            }
            glb.configured = true;
            if stage == 55 {
                glb.playback = Some((
                    Instant::now(),
                    self.browser.smoke_glb_playback_state(false)?,
                ));
            }
            // Let the production UI actually draw the configured pose before
            // accepting probes or injecting camera input into that canvas.
            ctx.request_repaint();
            return Ok(None);
        }
        self.browser
            .smoke_soak_observe(ctx, &mut glb.scenes, &mut glb.images)?;
        if matches!(stage, 47 | 48) && glb.input_step < if stage == 47 { 4 } else { 5 } {
            ctx.request_repaint();
            return Ok(None);
        }
        if stage == 55 && glb.playback_evidence.is_none() {
            let (started, initial) = glb.playback.context("GLB playback clock missing")?;
            if started.elapsed() < Duration::from_millis(180) {
                return Ok(None);
            }
            let elapsed = started.elapsed().as_secs_f32();
            let seconds = self.browser.smoke_glb_playback_state(true)?;
            let delta = seconds - initial;
            ensure!(
                delta > 0.005 && (delta - elapsed * 0.1).abs() < 0.025,
                "GLB playback did not follow actual seconds: delta={delta}, elapsed={elapsed}"
            );
            glb.playback_evidence = Some(serde_json::json!({"clock":"std::time::Instant",
                "elapsed_seconds":elapsed,"initial_seconds":initial,"paused_seconds":seconds,
                "speed":0.1,"advance_matches_elapsed":true}));
            return Ok(None);
        }
        if stage == 57
            && !self.browser.smoke3d_export_ready(
                &glb.directory
                    .as_ref()
                    .context("GLB directory missing")?
                    .join("drone-snapshot.png"),
            )?
        {
            return Ok(None);
        }
        if stage == 61 {
            let state = self
                .browser
                .smoke_soak_observe(ctx, &mut glb.scenes, &mut glb.images)?;
            if state["final_restored_and_drained"] != true {
                return Ok(None);
            }
            let mut probe = self
                .browser
                .smoke_glb_probe(stage)?
                .context("Restored gi probe missing")?;
            probe["final_state"] = state;
            return Ok(Some(probe));
        }
        let mut probe = self
            .browser
            .smoke_glb_probe(stage)?
            .context("GLB scene disappeared")?;
        if let Some(playback) = &glb.playback_evidence {
            probe["wall_clock_playback"] = playback.clone();
        }
        if matches!(stage, 47 | 48) {
            probe["input_evidence"] = serde_json::json!({"events_submitted":glb.input_step,
                "path":"synthetic egui RawInput -> production viewport response handler; not OS event delivery"});
        }
        Ok(Some(probe))
    }

    pub(super) fn smoke_glb_capture(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        mut probe: serde_json::Value,
        root: &std::path::Path,
    ) -> Result<()> {
        use crate::asset_preview::Browser;
        let stage = self.smoke.browser_capture;
        let directory = self
            .smoke
            .preview_glb
            .as_ref()
            .and_then(|g| g.directory.clone())
            .context("GLB output missing")?;
        let name = Browser::smoke_stage_name(stage);
        let rgba: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
        let window = directory.join(format!("{name}-window.png"));
        image::save_buffer(
            &window,
            &rgba,
            image.resolution()[0] as u32,
            image.resolution()[1] as u32,
            image::ColorType::Rgba8,
        )?;
        // Save the raw contract even when a pixel or provenance assertion fails.
        std::fs::write(
            directory.join(format!("{name}-stage-probe.json")),
            serde_json::to_vec_pretty(&probe)?,
        )?;
        if stage < 61 {
            probe["gpu_window"] = self
                .browser
                .smoke_glb_window(ctx, image, stage, &directory)?;
        }
        if stage == 56 {
            let size = self
                .browser
                .smoke_request3d_export(ctx, directory.join("drone-snapshot.png"))?;
            probe["export_snapshot_size"] = serde_json::json!(size);
        }
        if stage == 57 {
            probe["async_png_export"] = self.browser.smoke_glb_verify_export(&directory)?;
        }
        let path = directory.join("report.json");
        let mut report: serde_json::Value = if path.exists() {
            serde_json::from_slice(&std::fs::read(&path)?)?
        } else {
            serde_json::json!({"passed":false,"scope":"opt-in native GLB extension after independent 45-stage baseline",
                "manifest":"manifest.json","p4":{"complete":false},"manual_window_review":"pending",
                "not_covered":["OS input delivery","real sidecar samples","WebP sidecar fallback","all GLB material effects","full P4 acceptance"]})
        };
        // Compare persisted JSON contracts, not an in-memory f32 conversion against a parsed number.
        probe = serde_json::from_slice(&serde_json::to_vec(&probe)?)?;
        if matches!(stage, 47..=49) {
            let previous = &report[Browser::smoke_stage_name(stage - 1)]["camera"];
            let current = &probe["camera"];
            ensure!(
                current != previous,
                "GLB camera input/projection did not change camera"
            );
            if stage == 47 {
                ensure!(
                    current["yaw"] != previous["yaw"] && current["pitch"] != previous["pitch"],
                    "Orbit did not traverse production input"
                );
            }
            if stage == 48 {
                ensure!(
                    current["target"] != previous["target"]
                        && current["distance"] != previous["distance"],
                    "Pan or zoom input had no effect"
                );
            }
            if stage == 49 {
                ensure!(
                    current["projection"] == "Orthographic",
                    "GLB projection did not change"
                );
            }
        }
        if matches!(stage, 53..=55) {
            ensure!(
                probe["selected_clip_auto_fit"] == true,
                "Real GLB animation did not retain the selected-clip envelope fit"
            );
            ensure!(
                probe["selected_fit_extent_ratio"]
                    .as_f64()
                    .is_some_and(|ratio| ratio.is_finite() && ratio < 1.6),
                "Real drone animation envelope remains excessively inflated"
            );
        }
        if stage == 54 {
            let previous = &report[Browser::smoke_stage_name(53)];
            ensure!(
                probe["frame"] == previous["frame"]
                    && probe["seconds"] != previous["seconds"]
                    && probe["camera"] == previous["camera"],
                "Seconds comparison must retain same key interval/camera"
            );
            let old = previous["world_matrices"]
                .as_array()
                .context("Missing drone matrices")?;
            let new = probe["world_matrices"]
                .as_array()
                .context("Missing drone matrices")?;
            ensure!(
                old.len() == 5 && new.len() == 5,
                "Real drone instance count changed"
            );
            ensure!(
                probe["instance_nodes"] == previous["instance_nodes"]
                    && probe["animated_instance_indices"] == previous["animated_instance_indices"],
                "Real drone instance/channel identity changed"
            );
            let animated = probe["animated_instance_indices"]
                .as_array()
                .context("Missing real clip instance targets")?
                .iter()
                .map(|index| {
                    index
                        .as_u64()
                        .map(|index| index as usize)
                        .context("Invalid animated instance index")
                })
                .collect::<Result<Vec<_>>>()?;
            let changed: Vec<_> = old
                .iter()
                .zip(new)
                .enumerate()
                .filter(|(_, (a, b))| Browser::smoke_glb_pose_changed(a, b))
                .map(|(index, _)| index)
                .collect();
            ensure!(
                animated.len() == 4 && changed == animated,
                "Seconds must change the four real clip rotor targets, not the body: changed={changed:?}, targets={animated:?}"
            );
            probe["verified_changed_instance_indices"] = serde_json::json!(changed);
            probe["same_key_interval_seconds_pose_verified"] = true.into();
        }
        if stage == 61 {
            ensure!(
                probe["name"]
                    .as_str()
                    .is_some_and(|n| n.eq_ignore_ascii_case("gi.shp"))
                    && probe["final_state"]["final_restored_and_drained"] == true,
                "Final GLB restoration not drained"
            );
        }
        let group = if matches!(stage, 50 | 51) {
            "synthetic_glb_sidecars"
        } else if stage <= 59 {
            "real_glb"
        } else {
            "source_cleanup"
        };
        probe["coverage"] = group.into();
        probe["screenshot"] = window
            .file_name()
            .context("Missing screenshot name")?
            .to_string_lossy()
            .as_ref()
            .into();
        probe["manual_window_review"] = "pending".into();
        let mut bytes = std::fs::metadata(&window)?.len();
        if stage < 61 {
            bytes += std::fs::metadata(directory.join(format!("{name}-canvas.png")))?.len();
        }
        if stage == 57 {
            bytes += std::fs::metadata(directory.join("drone-snapshot.png"))?.len();
        }
        probe["evidence_png_bytes"] = bytes.into();
        report[name] = probe;
        for (group, stages) in [
            (
                "real_glb",
                vec![46, 47, 48, 49, 52, 53, 54, 55, 56, 57, 58, 59],
            ),
            ("synthetic_glb_sidecars", vec![50, 51]),
            ("source_cleanup", vec![60, 61]),
        ] {
            let complete = stages
                .iter()
                .filter(|&&s| !report[Browser::smoke_stage_name(s)].is_null())
                .count();
            report["coverage"][group] = serde_json::json!({"stage_numbers":stages,"completed_stages":complete,
                "expected_stages":stages.len(),"passed":complete==stages.len()});
        }
        report["coverage"]["synthetic_glb_sidecars"]["note"]="Real cube geometry with explicitly authored texture/normals/mask PNGs; NOT real sidecar sample coverage or independent per-channel pixel parity".into();
        report["completed_stages"] = (stage - 45).into();
        report["expected_stages"] = 16.into();
        report["window_screenshots"] = (stage - 45).into();
        report["verified_nonempty_gpu_captures"] = (46..=stage)
            .filter(|&s|report[Browser::smoke_stage_name(s)]["gpu_window"]["observed_nonempty_gpu_screenshots"]==1).count().into();
        report["expected_nonempty_gpu_captures"] = 15.into();
        report["verified_async_png_exports"] = usize::from(stage >= 57).into();
        report["evidence_png_bytes"] = (46..=stage)
            .filter_map(|s| report[Browser::smoke_stage_name(s)]["evidence_png_bytes"].as_u64())
            .sum::<u64>()
            .into();
        report["passed"] = (stage == 61).into();
        if stage == 61 {
            ensure!(
                report["verified_nonempty_gpu_captures"] == 15
                    && report["verified_async_png_exports"] == 1,
                "GLB GPU/export evidence count incomplete"
            );
            for group in ["real_glb", "synthetic_glb_sidecars", "source_cleanup"] {
                ensure!(
                    report["coverage"][group]["passed"] == true,
                    "GLB group incomplete: {group}"
                );
            }
        }
        std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;
        let root_path = root.join("report.json");
        let mut overall: serde_json::Value = serde_json::from_slice(&std::fs::read(&root_path)?)?;
        overall["glb_native_smoke"] = serde_json::json!({"enabled":true,"passed":stage==61,"directory":directory,
            "report":path,"stage_range":[46,61],"completed_stages":stage-45,"expected_stages":16,
            "real_glb_stages":12,"synthetic_sidecar_stages":2,"cleanup_stages":2,"p4_complete":false});
        overall["glb_native_smoke"]["verified_nonempty_gpu_captures"] =
            report["verified_nonempty_gpu_captures"].clone();
        overall["glb_native_smoke"]["evidence_png_bytes"] = report["evidence_png_bytes"].clone();
        overall["browser_smoke"]["completed_stages"] = stage.into();
        let include_art = self
            .smoke
            .preview_glb
            .as_ref()
            .is_some_and(|glb| glb.include_art);
        overall["passed"] = (stage == 61 && !include_art).into();
        std::fs::write(root_path, serde_json::to_vec_pretty(&overall)?)?;
        if stage == 61 && include_art {
            self.smoke_begin_art(62)?;
            ctx.request_repaint();
        } else if stage == 61 {
            println!(
                "Native GLB smoke passed (bounded evidence, not P4 complete): {}",
                directory.display()
            );
            self.finish_smoke(ctx, Ok(()));
        } else {
            self.smoke.browser_capture += 1;
            self.smoke.browser_capture_started = Instant::now();
            self.smoke.screenshot_requested = false;
            self.smoke_begin_glb(self.smoke.browser_capture, root)?;
            ctx.request_repaint();
        }
        Ok(())
    }
}

impl EditorApp {
    pub(super) fn smoke_begin_objects(&mut self, stage: u8) -> Result<()> {
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("P5 smoke is disabled")?;
        ensure!(smoke.include_objects, "P5 smoke is disabled");
        if stage == 67 {
            let root = smoke
                .directory
                .as_deref()
                .context("P5 smoke has no output directory")?;
            let base = smoke
                .base_source
                .clone()
                .context("P5 smoke has no base resource source")?;
            self.smoke.smoke_source = None;
            smoke.objects = Some(crate::app_preview_objects_smoke::ObjectsSmoke::new(
                root,
                base,
                &mut self.map,
            )?);
        }
        ensure!(smoke.objects.is_some(), "P5 smoke state is missing");
        self.smoke.browser_capture = stage;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        Ok(())
    }

    pub(super) fn smoke_objects_probe(
        &mut self,
        ctx: &egui::Context,
    ) -> Result<Option<serde_json::Value>> {
        let state = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.objects.as_mut())
            .context("P5 smoke state is missing")?;
        state.probe(
            ctx,
            self.smoke.browser_capture,
            &self.map,
            &mut self.browser,
        )
    }

    pub(super) fn smoke_objects_capture(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        probe: serde_json::Value,
        root: &std::path::Path,
    ) -> Result<()> {
        let stage = self.smoke.browser_capture;
        let state = self
            .smoke
            .preview_glb
            .as_mut()
            .and_then(|smoke| smoke.objects.as_mut())
            .context("P5 smoke state is missing")?;
        if !state.capture(ctx, stage, &mut self.browser, image, probe, root)? {
            self.smoke.browser_capture_started = Instant::now();
            self.smoke.screenshot_requested = false;
            ctx.request_repaint();
            return Ok(());
        }
        if stage == 71 {
            if self
                .smoke
                .preview_glb
                .as_ref()
                .is_some_and(|smoke| smoke.include_audio)
            {
                self.smoke_begin_audio(72, root)?;
                ctx.request_repaint();
            } else {
                self.finish_smoke(ctx, Ok(()));
            }
        } else {
            self.smoke_begin_objects(stage + 1)?;
            ctx.request_repaint();
        }
        Ok(())
    }
}
