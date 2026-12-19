//! Independent opt-in native-window gate for published GAPOWR activity snapshots.
use super::*;
use crate::asset_preview::Browser;
use serde_json::{Value, json};
use std::sync::Weak;

const TICKS: [u32; 6] = [0, 15, 30, 60, 100, 0];
const FIXTURE: &str = "target/building-activity-installed-20261212-050923/building-activity.map";

pub(super) struct BuildingSmoke {
    phase: u8,
    stage: usize,
    requested: bool,
    exported: bool,
    capture: bool,
    since: Instant,
    output: Option<PathBuf>,
    frozen: Option<Value>,
    images: Vec<Weak<DecodedImage>>,
    report: Value,
}
impl BuildingSmoke {
    pub(super) fn from_env(smoke: bool, map: Option<&str>) -> Result<Option<Self>> {
        let enabled = std::env::var("RA2_EDITOR_PREVIEW_BUILDING_SMOKE").unwrap_or_default();
        if enabled.is_empty() || enabled == "0" {
            return Ok(None);
        }
        ensure!(
            enabled == "1" && smoke && map.is_some() && cfg!(windows),
            "Building smoke requires value 1, Windows, --smoke-test and --map"
        );
        let fixture = std::env::var("RA2_EDITOR_PREVIEW_BUILDING_SMOKE_MAP")
            .unwrap_or_else(|_| FIXTURE.to_owned());
        ensure!(
            std::fs::canonicalize(map.context("Building map missing")?)?
                == std::fs::canonicalize(&fixture)?,
            "Building smoke requires the existing installed building-activity.map fixture"
        );
        Ok(Some(Self {
            phase: 0,
            stage: 0,
            requested: false,
            exported: false,
            capture: false,
            since: Instant::now(),
            output: None,
            frozen: None,
            images: vec![],
            report: json!({"passed":false,"stages":[],"fixture":fixture,
                "coverage":"Published GAPOWR fresh snapshots, isolated production child, compositor, PNG and native eframe window",
                "scope":"Fresh snapshots only; not construction, production, garrison or original-game lifecycle parity",
                "interaction":"Production egui RawInput pointer clicks, not OS-level mouse automation",
                "health":"Authored map health; no health or power variants in this gate"}),
        }))
    }
    fn save(&self) -> Result<()> {
        if let Some(out) = &self.output {
            std::fs::write(
                out.join("building-report.json"),
                serde_json::to_vec_pretty(&self.report)?,
            )?;
        }
        Ok(())
    }
}

impl EditorApp {
    pub(super) fn smoke_building(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.smoke.preview_building.take() else {
            return;
        };
        match self.poll_building_smoke(ctx, &mut state) {
            Ok(true) => self.finish_smoke(ctx, Ok(())),
            Ok(false) => {
                self.smoke.preview_building = Some(state);
                ctx.request_repaint_after(Duration::from_millis(25));
            }
            Err(error) => {
                self.browser.smoke_building_restore(ctx);
                state.report["error"] = format!("{error:#}").into();
                let _ = state.save();
                self.finish_smoke(ctx, Err(error));
            }
        }
    }
    fn poll_building_smoke(
        &mut self,
        ctx: &egui::Context,
        state: &mut BuildingSmoke,
    ) -> Result<bool> {
        ensure!(
            state.since.elapsed() < Duration::from_secs(100),
            "Building phase/stage {}/{} timed out",
            state.phase,
            state.stage
        );
        if state.output.is_none() {
            let root = self
                .smoke
                .smoke_output
                .as_ref()
                .context("Building smoke output missing")?;
            std::fs::create_dir_all(root)?;
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos();
            let output = root.join(format!("building-{stamp}"));
            std::fs::create_dir(&output)?; // A fresh directory cannot accept stale PNGs.
            state.output = Some(output);
            state.save()?;
        }
        ensure!(
            self.map.error.is_none(),
            "Building map load failed: {:?}",
            self.map.error
        );
        if self.map.loading {
            return Ok(false);
        }
        let Some(source) = self.map.asset_preview_source() else {
            return Ok(false);
        };
        if state.phase == 0 {
            ensure!(
                std::fs::canonicalize(&source.directory)? == std::fs::canonicalize("D:/rc2/yl")?,
                "Building smoke must use the real D:/rc2/yl installation"
            );
            let gpu = self.gpu.adapter.get_info();
            state.report["gpu"] = json!({"backend":format!("{:?}",gpu.backend),"name":gpu.name});
            state.report["source"] = json!({"directory":source.directory,"revision":source.revision,"resources":source.resources});
            self.show_map = false;
            self.smoke.browser_capture = 1;
            state.phase = 1;
            state.since = Instant::now();
            state.save()?;
            return Ok(false);
        }
        if !self.browser.smoke_objects_follow(&source)? {
            return Ok(false);
        }
        if state.phase == 1 {
            self.browser.smoke_building_start(ctx)?;
            state.phase = 2;
            return Ok(false);
        }
        if state.phase == 2 {
            if Browser::smoke_building_input_pending(ctx) {
                return Ok(false);
            }
            if Browser::smoke_building_has_target(
                ctx,
                tr!(object_preview.enable_building_animation),
            ) {
                if state.report.get("ui_section_already_open").is_none() {
                    state.report["ui_section_already_open"] = true.into();
                }
                state.phase = 3;
            } else if !state.requested
                && self
                    .browser
                    .smoke_building_click(ctx, tr!(object_preview.building_animation_logic_frames))
            {
                // A reused output root can restore an already-open section.
                // Never blindly toggle it closed, and never click twice while animating.
                state.requested = true;
                state.report["ui_section_already_open"] = false.into();
            }
            return Ok(false);
        }
        if state.phase == 3 {
            if self
                .browser
                .smoke_building_click(ctx, tr!(object_preview.enable_building_animation))
            {
                state.report["ui_enable_click"] = true.into();
                state.phase = 4;
                state.requested = true;
            }
            return Ok(false);
        }
        if state.phase == 5 {
            if self.browser.smoke_objects_snapshot(71)?.is_none() {
                return Ok(false);
            }
            let cleanup = self.browser.smoke_objects_released(ctx, &state.images);
            let released = cleanup["released"] == true;
            state.report["cleanup"] = cleanup;
            state.report["cleanup_scope"] = "Restored GI, observed image/egui texture release and worker reset requested; not an OS process-exit/VRAM guarantee".into();
            if !released {
                state.save()?;
                return Ok(false);
            }
            state.report["passed"] = true.into();
            state.save()?;
            return Ok(true);
        }
        if state.phase == 6 {
            if Browser::smoke_building_input_pending(ctx) {
                return Ok(false);
            }
            let (playing, accepted) = self.browser.smoke_building_transport()?;
            if playing
                && accepted.is_some_and(|tick| tick > 100)
                && self.browser.smoke_building_click(ctx, tr!(common.pause))
            {
                state.phase = 7;
            }
            return Ok(false);
        }
        if state.phase == 7 {
            if Browser::smoke_building_input_pending(ctx) {
                return Ok(false);
            }
            let (playing, accepted) = self.browser.smoke_building_transport()?;
            if !playing && let Some(tick) = accepted {
                ensure!(
                    tick > 100,
                    "Building playback never accepted a new logic frame"
                );
                state.report["ui_play_pause"] = json!({"verified":true, "paused_tick":tick,
                    "input":"production egui RawInput clicks", "accepted_after_start_tick":100});
                state.phase = 4;
            }
            return Ok(false);
        }
        if !state.requested
            && state.stage == TICKS.len() - 1
            && state.report.get("ui_play_pause").is_none()
        {
            if self.browser.smoke_building_click(ctx, tr!(common.play)) {
                state.phase = 6;
            }
            return Ok(false);
        }
        if !state.requested {
            if state.stage == TICKS.len() - 1 {
                if !self.browser.smoke_building_click(ctx, "0") {
                    return Ok(false);
                }
                state.report["ui_rewind_click"] = true.into();
            } else {
                self.browser.smoke_building_seek(TICKS[state.stage])?;
            }
            state.requested = true;
            return Ok(false);
        }
        if Browser::smoke_building_input_pending(ctx) {
            return Ok(false);
        }
        let Some((probe, image)) = self.browser.smoke_building_probe(TICKS[state.stage])? else {
            return Ok(false);
        };
        let name = format!("building-{:02}-tick-{:04}", state.stage, TICKS[state.stage]);
        let out = state.output.as_ref().context("Building output missing")?;
        let png = out.join(format!("{name}.png"));
        if !state.exported {
            if state.stage > 0 {
                let first = &state.report["stages"][0]["probe"];
                for key in [
                    "owner",
                    "published_revision",
                    "source",
                    "reference",
                    "canvas",
                    "camera",
                ] {
                    ensure!(
                        first[key] == probe[key],
                        "Building {key} changed at tick {}",
                        TICKS[state.stage]
                    );
                }
            }
            if state.stage == TICKS.len() - 1 {
                let first = &state.report["stages"][0]["probe"];
                for key in ["rgba_fnv1a64", "bounds", "size", "body_frame", "slots"] {
                    ensure!(
                        first[key] == probe[key],
                        "Building rewind failed to reproduce {key}"
                    );
                }
            }
            state.images.push(image);
            state.frozen = Some(probe.clone());
            self.browser.smoke_building_export(ctx, &png)?;
            state.exported = true;
            return Ok(false);
        }
        ensure!(
            state.frozen.as_ref() == Some(&probe),
            "Building changed during PNG export/window capture"
        );
        if !self.browser.smoke_building_png_ready(&png)? {
            return Ok(false);
        }
        if !state.capture {
            crate::screen_capture::request(ctx);
            state.capture = true;
            return Ok(false);
        }
        let Some(screenshot) = crate::screen_capture::take(ctx) else {
            return Ok(false);
        };
        let window = format!("{name}-window.png");
        let bytes: Vec<_> = screenshot
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        image::save_buffer(
            out.join(&window),
            &bytes,
            screenshot.resolution()[0] as u32,
            screenshot.resolution()[1] as u32,
            image::ColorType::Rgba8,
        )?;
        let window_proof = self.browser.smoke_building_window(ctx, &screenshot)?;
        state.report["stages"]
            .as_array_mut()
            .context("Building stages missing")?
            .push(
                json!({"tick":TICKS[state.stage],"probe":probe,"window_proof":window_proof,
                "png":format!("{name}.png"),"window":window,"visual_review":"pending"}),
            );
        state.stage += 1;
        state.requested = false;
        state.exported = false;
        state.capture = false;
        state.frozen = None;
        state.since = Instant::now();
        if state.stage == TICKS.len() {
            let stages = state.report["stages"]
                .as_array()
                .context("Building stages missing")?;
            ensure!(
                stages[1..TICKS.len() - 1]
                    .iter()
                    .any(|stage| stage["probe"]["rgba_fnv1a64"]
                        != stages[0]["probe"]["rgba_fnv1a64"]),
                "Building tick controls never changed the rendered pixels"
            );
            // Hashes are diagnostic; the rewind acceptance itself is byte-for-byte.
            let first = image::open(out.join("building-00-tick-0000.png"))?.to_rgba8();
            let last = image::open(&png)?.to_rgba8();
            ensure!(
                first == last,
                "Rewound building PNG is not exactly tick zero"
            );
            self.browser.smoke_building_restore(ctx);
            state.phase = 5;
        }
        state.save()?;
        Ok(false)
    }
}
