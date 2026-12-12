//! Opt-in Vehicle GLB Rules native-window acceptance; caller supplies a published fixture map.
use super::*;
use serde_json::{Value, json};
use std::sync::Weak;
const STAGES: [&str; 11] = [
    "vehicle-small",
    "vehicle-body-frame",
    "vehicle-turret-frame",
    "vehicle-large",
    "vehicle-raw",
    "vehicle-rules-return",
    "vehicle-map-record",
    "vehicle-map-unlit",
    "vehicle-map-no-remap",
    "vehicle-map-restored",
    "vehicle-model-return",
];
pub(super) struct VehicleSmoke {
    phase: u8,
    stage: usize,
    configured: bool,
    started: bool,
    exported: bool,
    capture: bool,
    since: Instant,
    probe: Option<Value>,
    report: Value,
    scenes: Vec<Weak<ra2_map_assets::preview::scene3d::Scene3d>>,
    images: Vec<Weak<DecodedImage>>,
    placed_image: Option<Weak<DecodedImage>>,
}
impl VehicleSmoke {
    pub(super) fn from_env(smoke: bool, map: bool) -> Result<Option<Self>> {
        let enabled = std::env::var("RA2_EDITOR_PREVIEW_VEHICLE_SMOKE").unwrap_or_default();
        if enabled.is_empty() || enabled == "0" {
            return Ok(None);
        }
        ensure!(
            enabled == "1" && smoke && map,
            "Vehicle smoke requires value1, --smoke-test and --map"
        );
        Ok(Some(Self {
            phase: 0,
            stage: 0,
            configured: false,
            started: false,
            exported: false,
            capture: false,
            since: Instant::now(),
            probe: None,
            report: json!({"passed":false,"stages":[],"coverage":"Published Rules Vehicle GLB identities with distinct ART/ModelSize, independent part frames, raw/Rules return, map record preview and GI cleanup","interaction_scope":"Production picker methods and eframe GPU native window, not OS clicks or original-game parity","fixture":"Caller-supplied authored model, never asserted retail"}),
            scenes: vec![],
            images: vec![],
            placed_image: None,
        }))
    }
    fn save(&self, out: &std::path::Path) -> Result<()> {
        std::fs::create_dir_all(out)?;
        std::fs::write(
            out.join("vehicle-report.json"),
            serde_json::to_vec_pretty(&self.report)?,
        )?;
        Ok(())
    }
}
impl EditorApp {
    pub(super) fn smoke_vehicle(&mut self, ctx: &egui::Context) {
        let Some(mut state) = self.smoke.preview_vehicle.take() else {
            return;
        };
        match self.poll_vehicle_smoke(ctx, &mut state) {
            Ok(true) => self.finish_smoke(ctx, Ok(())),
            Ok(false) => {
                self.smoke.preview_vehicle = Some(state);
                ctx.request_repaint_after(Duration::from_millis(25));
            }
            Err(e) => {
                state.report["error"] = format!("{e:#}").into();
                if let Some(out) = &self.smoke.smoke_output {
                    let _ = state.save(out);
                }
                self.finish_smoke(ctx, Err(e));
            }
        }
    }
    fn poll_vehicle_smoke(
        &mut self,
        ctx: &egui::Context,
        state: &mut VehicleSmoke,
    ) -> Result<bool> {
        ensure!(
            state.since.elapsed() < Duration::from_secs(100),
            "Vehicle phase/stage {}/{} timed out",
            state.phase,
            state.stage
        );
        let out = self
            .smoke
            .smoke_output
            .clone()
            .context("Vehicle output missing")?;
        ensure!(
            self.map.error.is_none(),
            "Vehicle map failed: {:?}",
            self.map.error
        );
        if self.map.loading {
            return Ok(false);
        }
        let Some(source) = self.map.asset_preview_source() else {
            return Ok(false);
        };
        if state.phase == 0 {
            let info = self.gpu.adapter.get_info();
            state.report["gpu"] = json!({"backend":format!("{:?}",info.backend),"name":info.name,"device_owner":"eframe"});
            state.report["source"] = json!({"directory":source.directory,"revision":source.revision,"resources":source.resources});
            self.show_map = false;
            self.smoke.browser_capture = 1;
            state.phase = 1;
            state.since = Instant::now();
            state.save(&out)?;
            return Ok(false);
        }
        if !self.browser.smoke_objects_follow(&source)? {
            return Ok(false);
        }
        if state.phase == 2 {
            let mut cleanup =
                self.browser
                    .smoke_soak_observe(ctx, &mut state.scenes, &mut state.images)?;
            let placed = state
                .placed_image
                .as_ref()
                .context("Vehicle map image was never observed")?;
            let placed_live = placed.strong_count();
            cleanup["placed_image_observed"] = true.into();
            cleanup["placed_image_live_strong_references"] = placed_live.into();
            cleanup["placed_image_released"] = (placed_live == 0).into();
            cleanup["placed_image_release_scope"] =
                "The exact stage-6 published DecodedImage lost all strong owners; not driver VRAM or the retained map scene".into();
            let drained = cleanup["final_restored_and_drained"] == true && placed_live == 0;
            state.report["cleanup"] = cleanup;
            if !drained {
                state.save(&out)?;
                return Ok(false);
            }
            state.report["passed"] = true.into();
            state.save(&out)?;
            return Ok(true);
        }
        if !state.started {
            self.browser.smoke_vehicle_start(ctx, state.stage)?;
            state.started = true;
            return Ok(false);
        }
        let Some(probe) = self
            .browser
            .smoke_vehicle_probe(state.stage, &mut state.configured)?
        else {
            return Ok(false);
        };
        if state.stage == 6 && state.placed_image.is_none() {
            let image = self
                .browser
                .smoke_vehicle_placed_image()?
                .context("Vehicle map probe has no published image")?;
            ensure!(
                image.strong_count() > 0,
                "Vehicle map image already lost its owner"
            );
            state.images.push(image.clone());
            state.placed_image = Some(image);
        }
        self.browser
            .smoke_soak_observe(ctx, &mut state.scenes, &mut state.images)?;
        let name = STAGES[state.stage];
        let png = out.join(format!("{name}.png"));
        if !state.exported {
            if matches!(state.stage, 1 | 2 | 7..=9) {
                let previous = &state.report["stages"][state.stage - 1]["probe"];
                ensure!(
                    previous["camera"] == probe["camera"] && previous["canvas"] == probe["canvas"],
                    "Vehicle property change altered camera or viewport"
                );
            }
            // Freeze before requesting export, not only before the later screenshot.
            state.probe = Some(probe.clone());
            self.browser.smoke_vehicle_export(ctx, state.stage, &png)?;
            state.exported = true;
            return Ok(false);
        }
        ensure!(
            state.probe.as_ref() == Some(&probe),
            "Vehicle viewport changed while exporting or capturing"
        );
        if !self.browser.smoke_vehicle_export_ready(state.stage, &png)? {
            return Ok(false);
        }
        if !state.capture {
            crate::screen_capture::request(ctx);
            state.capture = true;
            return Ok(false);
        }
        let Some(image) = crate::screen_capture::take(ctx) else {
            return Ok(false);
        };
        let window = format!("{name}-window.png");
        let rgba: Vec<_> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
        image::save_buffer(
            out.join(&window),
            &rgba,
            image.resolution()[0] as u32,
            image.resolution()[1] as u32,
            image::ColorType::Rgba8,
        )?;
        let gpu = self
            .browser
            .smoke_vehicle_window(ctx, &image, state.stage, name, &out)?;
        state.report["stages"].as_array_mut().context("Vehicle report stages")?.push(json!({"stage":name,"probe":probe,"gpu_window":gpu,"window":window,"png":format!("{name}.png"),"manual_review":"pending"}));
        state.stage += 1;
        state.started = false;
        state.configured = false;
        state.capture = false;
        state.exported = false;
        state.probe = None;
        state.since = Instant::now();
        if state.stage == STAGES.len() {
            self.browser.smoke_open("gi.shp", 0);
            state.phase = 2;
        }
        state.save(&out)?;
        Ok(false)
    }
}
