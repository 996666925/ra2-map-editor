//! Optional native acceptance of mounted ART declarations and Game lighting.
use super::*;
use crate::asset_preview::Browser;
use serde_json::{Value, json};
use std::path::Path;

impl EditorApp {
    pub(super) fn smoke_begin_art(&mut self, stage: u8) -> Result<()> {
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("ART smoke is disabled")?;
        ensure!(smoke.include_art, "ART smoke is disabled");
        let directory = smoke
            .directory
            .as_deref()
            .context("ART smoke has no output")?;
        match stage {
            62 => {
                let base = smoke
                    .base_source
                    .clone()
                    .context("ART smoke has no mounted base")?;
                let source = Browser::smoke_art_mount(base, directory)?;
                if smoke.include_model_compare {
                    smoke.model_compare =
                        Some(super::preview_model_compare_smoke::ModelCompareSmoke::new(
                            directory, &source,
                        )?);
                }
                self.smoke.smoke_source = Some(source.clone());
                self.browser
                    .smoke_glb_mount(source, "art-drone.glb", true)?;
                smoke.configured = false;
            }
            63..=65 => {
                self.browser.smoke_art_configure(stage)?;
                smoke.configured = true;
            }
            66 => {
                let base = smoke
                    .base_source
                    .clone()
                    .context("ART smoke has no mounted base")?;
                self.smoke.smoke_source = Some(base.clone());
                self.browser.smoke_glb_mount(base, "gi.shp", true)?;
            }
            _ => anyhow::bail!("Unknown ART smoke stage {stage}"),
        }
        self.smoke.browser_capture = stage;
        self.smoke.browser_capture_started = Instant::now();
        self.smoke.screenshot_requested = false;
        Ok(())
    }

    pub(super) fn smoke_art_probe(&mut self, ctx: &egui::Context) -> Result<Option<Value>> {
        let smoke = self
            .smoke
            .preview_glb
            .as_mut()
            .context("ART smoke is disabled")?;
        let stage = self.smoke.browser_capture;
        if stage == 66 {
            let state =
                self.browser
                    .smoke_soak_observe(ctx, &mut smoke.scenes, &mut smoke.images)?;
            if state["final_restored_and_drained"] != true {
                return Ok(None);
            }
            let mut probe = self
                .browser
                .smoke_probe()?
                .context("Restored gi probe missing")?;
            ensure!(
                probe["name"]
                    .as_str()
                    .is_some_and(|name| name.eq_ignore_ascii_case("gi.shp")),
                "Failed to restore gi.shp after ART smoke"
            );
            probe["final_state"] = state;
            return Ok(Some(probe));
        }
        let Some(mut probe) = self.browser.smoke_art_probe(stage)? else {
            return Ok(None);
        };
        if !smoke.configured {
            self.browser.smoke_art_configure(stage)?;
            smoke.configured = true;
            return Ok(None);
        }
        let state = self
            .browser
            .smoke_soak_observe(ctx, &mut smoke.scenes, &mut smoke.images)?;
        probe["lifecycle"] = state;
        Ok(Some(probe))
    }

    pub(super) fn smoke_art_capture(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        mut probe: Value,
        root: &Path,
    ) -> Result<()> {
        let stage = self.smoke.browser_capture;
        let directory = self
            .smoke
            .preview_glb
            .as_ref()
            .and_then(|s| s.directory.clone())
            .context("ART smoke has no output")?;
        let slope_step = self
            .smoke
            .preview_glb
            .as_ref()
            .context("ART smoke is disabled")?
            .art_slope_step;
        let sample = if stage == 64 && slope_step > 0 {
            let sample = directory.join(format!("slope-{slope_step}"));
            std::fs::create_dir(&sample)?;
            sample
        } else {
            directory.clone()
        };
        let name = Browser::smoke_stage_name(stage);
        let screenshot = format!("{name}-window.png");
        let rgba: Vec<_> = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        let [width, height] = image.resolution();
        image::save_buffer(
            sample.join(&screenshot),
            &rgba,
            width as u32,
            height as u32,
            image::ColorType::Rgba8,
        )?;
        probe["window_screenshot"] = screenshot.into();
        if stage == 64 && slope_step > 0 {
            let previous = if slope_step == 1 {
                directory.clone()
            } else {
                directory.join(format!("slope-{}", slope_step - 1))
            };
            probe["gpu_window"] = self
                .browser
                .smoke_art_slope_window(ctx, image, stage, &previous, &sample)?;
        } else if stage < 66 {
            probe["gpu_window"] = self
                .browser
                .smoke_art_window(ctx, image, stage, &directory)?;
        }
        let path = directory.join("art-report.json");
        let mut report: Value = if stage == 62 {
            json!({"scope":"mounted declaration, native Game lighting, real model data with authored ART and node names", "stage_range":[62,66], "captures":{}})
        } else {
            serde_json::from_slice(&std::fs::read(&path)?)?
        };
        if stage == 64 && slope_step > 0 {
            ensure!(
                probe["camera"] == report["captures"][name]["camera"],
                "ART camera moved during slope comparison"
            );
            report["slope_samples"][format!("slope-{slope_step}")] = probe;
        } else {
            report["captures"][name] = probe;
        }
        if stage == 66 {
            ensure!(
                report["slope_samples"]
                    .as_object()
                    .is_some_and(|samples| samples.len() == 4),
                "Missing ART slope transition or settled samples"
            );
            for stage in 62..66 {
                let capture = &report["captures"][Browser::smoke_stage_name(stage)];
                ensure!(
                    capture["gpu_window"]["observed_nonempty_gpu_screenshots"] == 1,
                    "Missing ART viewport evidence for stage {stage}"
                );
            }
        }
        report["completed_stages"] = (stage - 61).into();
        report["passed"] = (stage == 66).into();
        std::fs::write(&path, serde_json::to_vec_pretty(&report)?)?;

        let overall_path = root.join("report.json");
        let mut overall: Value = serde_json::from_slice(&std::fs::read(&overall_path)?)?;
        overall["native_art_smoke"] =
            json!({"passed":stage==66,"completed_stages":stage-61,"report":path});
        overall["browser_smoke"]["completed_stages"] = stage.into();
        let include_objects = self
            .smoke
            .preview_glb
            .as_ref()
            .is_some_and(|smoke| smoke.include_objects);
        let include_model_compare = self
            .smoke
            .preview_glb
            .as_ref()
            .is_some_and(|smoke| smoke.include_model_compare);
        overall["passed"] = (stage == 66 && !include_model_compare && !include_objects).into();
        std::fs::write(overall_path, serde_json::to_vec_pretty(&overall)?)?;
        if stage == 64 && slope_step < 4 {
            self.browser.smoke_art_slope_sample(slope_step + 1)?;
            self.smoke
                .preview_glb
                .as_mut()
                .context("ART smoke is disabled")?
                .art_slope_step += 1;
            self.smoke.browser_capture_started = Instant::now();
            self.smoke.screenshot_requested = false;
            ctx.request_repaint();
        } else if stage == 66 && include_model_compare {
            self.smoke_begin_model_compare(90, root)?;
            ctx.request_repaint();
        } else if stage == 66 && include_objects {
            self.smoke_begin_objects(67)?;
            ctx.request_repaint();
        } else if stage == 66 {
            self.finish_smoke(ctx, Ok(()));
        } else {
            self.smoke_begin_art(stage + 1)?;
            ctx.request_repaint();
        }
        Ok(())
    }
}
