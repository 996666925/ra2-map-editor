//! Bounded native-window Vehicle Rules acceptance through production requests.
use super::*;
use ra2_map_assets::preview::model3d::ModelPart;
use ra2_map_render::asset_preview3d::Style3d;
use serde_json::{Value, json};
use std::path::Path;

impl Browser {
    pub(crate) fn smoke_vehicle_start(&mut self, ctx: &egui::Context, stage: usize) -> Result<()> {
        match stage {
            0 => self.select_vehicle("VPREVSMALL"),
            1 | 2 => {
                let view = self.view3d.as_mut().context("Vehicle model missing")?;
                let model = view.scene.model.as_ref().context("Vehicle GLB missing")?;
                let game = model.game.as_ref().context("Vehicle ART missing")?;
                let part = if stage == 1 {
                    ModelPart::Body
                } else {
                    ModelPart::Turret(0)
                };
                let index = game
                    .parts
                    .iter()
                    .position(|p| p.part == part && p.frame_count >= 2)
                    .context("Fixture needs independent multiframe body and turret clips")?;
                let frame = game.parts[index].frame_count - 1;
                // Freeze the stage-zero fit before the next UI frame can react
                // to changed posed bounds. The comparison checks this camera too.
                view.auto_fit = false;
                view.game.as_mut().context("Vehicle state missing")?.frames[index] = Some(frame);
            }
            3 => self.select_vehicle("VPREVLARGE"),
            4 => self.set_game_model_mode(false),
            5 => self.set_game_model_mode(true),
            6 => {
                let owner = self
                    .vehicle_map_records("VPREVLARGE")
                    .first()
                    .context("Published Vehicle map record missing")?
                    .0;
                self.open_vehicle_map_record(ctx, owner)?;
            }
            7 => self.smoke_objects_options(false, true)?,
            8 => self.smoke_objects_options(true, false)?,
            9 => self.smoke_objects_options(true, true)?,
            10 => self.return_vehicle_model()?,
            _ => anyhow::bail!("Unknown Vehicle stage"),
        }
        Ok(())
    }
    pub(crate) fn smoke_vehicle_probe(
        &mut self,
        stage: usize,
        configured: &mut bool,
    ) -> Result<Option<Value>> {
        ensure!(self.error.is_none(), "Vehicle failed: {:?}", self.error);
        if (6..=9).contains(&stage) {
            let Some((mut probe, image)) = self.smoke_objects_snapshot(87)? else {
                return Ok(None);
            };
            ensure!(
                probe["type"] == "VPREVLARGE" && probe["section"] == "Units",
                "Wrong Vehicle map identity"
            );
            ensure!(
                self.view3d.is_none() && self.vehicle_view.is_none(),
                "Map retained Vehicle geometry"
            );
            ensure!(
                probe["lighting"] == (stage != 7) && probe["remap"] == (stage != 8),
                "Vehicle map preview did not apply the selected property state"
            );
            let rect = self.canvas_rect.context("Vehicle map canvas missing")?;
            if !*configured {
                if stage == 6 {
                    // Keep the whole object visible while proving a nonzero manual pan.
                    self.camera.view(
                        rect.size(),
                        egui::vec2(image.info.width as f32, image.info.height as f32),
                    );
                    self.camera.zoom_at(0.8, egui::Vec2::ZERO);
                    self.camera.pan(egui::vec2(9., -5.));
                }
                *configured = true;
                return Ok(None);
            }
            let (zoom, pan) = self.camera.view(
                rect.size(),
                egui::vec2(image.info.width as f32, image.info.height as f32),
            );
            probe["camera"] = json!({"zoom":zoom,"pan":[pan.x,pan.y]});
            probe["canvas"] = json!([rect.min.x, rect.min.y, rect.width(), rect.height()]);
            return Ok(Some(probe));
        }
        if self.request_id.is_some() {
            return Ok(None);
        }
        let identity = if stage <= 2 {
            "VPREVSMALL"
        } else {
            "VPREVLARGE"
        };
        ensure!(
            self.vehicle_view.as_ref().is_some_and(|v| v.id == identity),
            "Vehicle identity lost"
        );
        let shadows = self.vehicle_model_shadows();
        ensure!(
            shadows == (stage <= 2 || stage == 4),
            "Vehicle Rules NoShadow was not applied"
        );
        let view = self.view3d.as_mut().context("Vehicle viewport missing")?;
        let model = view
            .scene
            .model
            .as_ref()
            .context("Vehicle GLB payload missing")?;
        let metadata = model
            .game
            .as_ref()
            .context("Vehicle ART metadata missing")?;
        let expected_size = if stage <= 2 { 96 } else { 192 };
        let expected_art = if stage <= 2 {
            "VPREVARTSMALL"
        } else {
            "VPREVARTLARGE"
        };
        ensure!(
            metadata.declaration.size == expected_size && metadata.art_section == expected_art,
            "Wrong ART declaration under shared GLB"
        );
        ensure!(
            view.scene.name == "vehicle-preview.glb",
            "Unexpected shared model file"
        );
        let matrix = metadata.gltf_to_voxels;
        let raw_length = metadata.body_rest_bounds.max[2] - metadata.body_rest_bounds.min[2];
        let forward_length = f64::from(raw_length)
            * (8..11)
                .map(|index| f64::from(matrix[index]).powi(2))
                .sum::<f64>()
                .sqrt();
        let expected_length = f64::from(expected_size)
            * f64::from_bits(vera20k_core::util::lepton::MODEL_UNITS_PER_LEPTON_BITS);
        ensure!(
            (forward_length - expected_length).abs() < expected_length * 1.0e-5,
            "Vehicle ModelSize did not scale the actual forward transform"
        );
        ensure!(
            metadata.turret_offset == [if stage <= 2 { 4 } else { 12 }, 0, 0],
            "Vehicle did not reload the selected ART turret mount"
        );

        let raw = stage == 4;
        ensure!(
            view.game.as_ref().is_some_and(|g| g.active != raw),
            "Raw/Rules activation mismatch"
        );
        if stage <= 2 {
            for part in [ModelPart::Body, ModelPart::Turret(0)] {
                ensure!(
                    metadata
                        .parts
                        .iter()
                        .any(|p| p.part == part && p.frame_count >= 2),
                    "Vehicle fixture needs a multiframe {part:?} clip"
                );
            }
        }
        let expected_frames: Vec<_> = metadata
            .parts
            .iter()
            .map(|part| match (stage, part.part) {
                (0..=2, ModelPart::Body) => Some(if stage >= 1 { part.frame_count - 1 } else { 0 }),
                (0..=2, ModelPart::Turret(0)) => {
                    Some(if stage >= 2 { part.frame_count - 1 } else { 0 })
                }
                _ => None,
            })
            .collect();
        ensure!(
            view.game.as_ref().unwrap().frames.len() == expected_frames.len(),
            "Vehicle frame array does not match its named parts"
        );
        if !*configured {
            // Establish a sampled frame-zero baseline, not the rest-pose None.
            if stage == 0 {
                view.game
                    .as_mut()
                    .unwrap()
                    .frames
                    .clone_from(&expected_frames);
            }
            view.grid = false;
            view.axes = false;
            view.remap_enabled = false;
            view.background = [0.055, 0.065, 0.08, 1.];
            view.style = if raw { Style3d::Studio } else { Style3d::Game };
            self.playing = false;
            // Animation evidence must not be explained by a newly fitted camera.
            if !matches!(stage, 1 | 2) {
                view.reset_model_fit();
            }
            *configured = true;
            return Ok(None);
        }
        let state = view.game.as_ref().unwrap();
        ensure!(
            state.frames == expected_frames,
            "Vehicle stage {stage} has unexpected part frames: actual={:?}, expected={expected_frames:?}",
            state.frames
        );
        let rect = self.canvas_rect.context("Vehicle canvas missing")?;
        ensure!(
            rect.width() > 100. && rect.height() > 100.,
            "Vehicle canvas clipped"
        );
        ensure!(
            !self.playing && !self.native3d.enabled && self.displayed.is_none(),
            "Vehicle viewport retains wrong display mode"
        );
        if let Some(renderer) = &self.renderer3d {
            ensure!(
                renderer.last_error().is_none(),
                "Vehicle GPU failed: {:?}",
                renderer.last_error()
            );
        }
        Ok(Some(
            json!({"rules_id":identity,"model":view.scene.name,"art":metadata.art_section,"model_size":metadata.declaration.size,"forward_length_voxels":forward_length,"expected_forward_length_voxels":expected_length,"gltf_to_voxels":matrix,"turret_offset":metadata.turret_offset,"shadows":shadows,
   "raw":raw,"frames":state.frames,"expected_frames":expected_frames,"frame_selection_verified":true,"parts":metadata.parts.iter().map(|p|json!({"name":format!("{:?}",p.part),"frames":p.frame_count})).collect::<Vec<_>>(),
   "ground_enabled":state.ground_enabled,"ground_facing":state.ground_pose.body_facing,
   "camera":{"eye":view.camera.position(),"target":view.camera.target,"distance":view.camera.distance},
   "canvas":[rect.min.x,rect.min.y,rect.width(),rect.height()],"dependencies":view.scene.dependencies.iter().map(|d|json!({"name":d.name,"source":d.source,"bytes":d.bytes})).collect::<Vec<_>>()}),
        ))
    }
    pub(crate) fn smoke_vehicle_placed_image(
        &self,
    ) -> Result<Option<std::sync::Weak<DecodedImage>>> {
        Ok(self
            .smoke_objects_snapshot(87)?
            .map(|(_, image)| Arc::downgrade(&image)))
    }

    pub(crate) fn smoke_vehicle_export(
        &mut self,
        ctx: &egui::Context,
        stage: usize,
        path: &Path,
    ) -> Result<()> {
        if (6..=9).contains(&stage) {
            let (_, pixels) = self
                .smoke_objects_snapshot(87)?
                .context("Vehicle map pixels missing")?;
            self.exporter.start(
                ctx,
                pixels.clone(),
                [pixels.info.width, pixels.info.height],
                [0, 0],
                path.to_owned(),
            )?;
        } else {
            self.smoke_request3d_export(ctx, path.to_owned())?;
        }
        Ok(())
    }
    pub(crate) fn smoke_vehicle_export_ready(&self, stage: usize, path: &Path) -> Result<bool> {
        if (6..=9).contains(&stage) {
            return Ok(!self.exporter.busy() && path.is_file());
        }
        self.smoke3d_export_ready(path)
    }
    pub(crate) fn smoke_vehicle_window(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        stage: usize,
        name: &str,
        out: &Path,
    ) -> Result<Value> {
        let png = image::open(out.join(format!("{name}.png")))?.to_rgba8();
        if (6..=9).contains(&stage) {
            let (_, pixels) = self
                .smoke_objects_snapshot(87)?
                .context("Map pixels lost")?;
            ensure!(
                png.as_raw() == &pixels.rgba
                    && png.dimensions() == (pixels.info.width, pixels.info.height),
                "Vehicle map PNG differs from frozen production pixels"
            );
            let mut evidence = self.smoke_objects_window(ctx, image, 87, out, None)?;
            let old = evidence["production_raster"]
                .as_str()
                .context("Map raster filename missing")?;
            let raster = format!("{name}-raster.png");
            std::fs::rename(out.join(old), out.join(&raster))?;
            evidence["production_raster"] = raster.into();
            evidence["production_png_equal"] = true.into();
            if stage == 7 || stage == 9 {
                let baseline = image::open(out.join("vehicle-map-record.png"))?.to_rgba8();
                ensure!(
                    baseline.dimensions() == png.dimensions(),
                    "Map property changed raster geometry"
                );
                let changed = baseline
                    .pixels()
                    .zip(png.pixels())
                    .filter(|(a, b)| a != b)
                    .count();
                ensure!(
                    if stage == 7 {
                        changed > 4
                    } else {
                        changed == 0
                    },
                    "Vehicle map lighting change or restoration did not affect the expected pixels"
                );
                evidence["changed_pixels_against_original"] = changed.into();
            }
            return Ok(evidence);
        }
        let mut proof = self.smoke_aircraft_window(ctx, image, out, name)?;
        ensure!(
            png.pixels().all(|p| p[3] == 255),
            "Vehicle export alpha invalid"
        );
        let vp = proof["viewport_physical"]
            .as_array()
            .context("Vehicle viewport pixels")?;
        let size = [
            vp[2].as_u64().context("width")? as u32,
            vp[3].as_u64().context("height")? as u32,
        ];
        let expected = super::smoke::smoke_glb_composite_snapshot(&png, size)?;
        let actual =
            image::open(out.join(proof["canvas_screenshot"].as_str().context("canvas file")?))?
                .to_rgba8();
        ensure!(
            actual.dimensions() == expected.dimensions(),
            "Vehicle PNG/window mapping differs"
        );
        let (_, error) = super::smoke::smoke_glb_image_difference(&actual, &expected)?;
        ensure!(error < 12., "Vehicle PNG/window foreground error {error}");
        proof["export_foreground_rgb_mae"] = error.into();
        proof["production_export"] = true.into();
        if let Some(baseline) = match stage {
            1 => Some("vehicle-small"),
            2 => Some("vehicle-body-frame"),
            _ => None,
        } {
            let old_export = image::open(out.join(format!("{baseline}.png")))?.to_rgba8();
            let old_window = image::open(out.join(format!("{baseline}-canvas.png")))?.to_rgba8();
            let export = vehicle_smoke_frame_difference(&old_export, &png)?;
            let window = vehicle_smoke_frame_difference(&old_window, &actual)?;
            proof["frame_change"] = json!({
                "baseline":baseline,
                "changed_part":if stage == 1 { "Body" } else { "Turret(0)" },
                "export":export,
                "window":window,
                "scope":"Adjacent sampled part frames with identical camera and viewport; not original-game parity"
            });
        }
        Ok(proof)
    }
}

fn vehicle_smoke_frame_difference(
    before: &image::RgbaImage,
    after: &image::RgbaImage,
) -> Result<Value> {
    ensure!(
        before.dimensions() == after.dimensions(),
        "Vehicle frame comparison dimensions changed"
    );
    let (changed, mae) = super::smoke::smoke_glb_image_difference(before, after)?;
    ensure!(
        changed >= 32 && mae > 0.08,
        "Vehicle selected frame has no significant foreground change: changed={changed}, MAE={mae}"
    );
    Ok(
        json!({"changed_foreground_pixels":changed,"foreground_rgb_mae":mae,
        "minimum_changed_pixels":32,"minimum_foreground_rgb_mae":0.08,
        "changed_rgb_tolerance":3,"normalized_comparison_size":[256,256],
        "pixel_change_verified":true}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> image::RgbaImage {
        image::RgbaImage::from_fn(256, 256, |x, y| {
            if (64..192).contains(&x) && (64..192).contains(&y) {
                image::Rgba([100 + (x % 2) as u8 * 20, 150, 180, 255])
            } else {
                image::Rgba([14, 17, 20, 255])
            }
        })
    }

    #[test]
    fn vehicle_frame_evidence_rejects_identical_exports_and_changed_dimensions() {
        let before = image();
        assert!(vehicle_smoke_frame_difference(&before, &before).is_err());
        let resized =
            image::imageops::resize(&before, 255, 256, image::imageops::FilterType::Nearest);
        assert!(vehicle_smoke_frame_difference(&before, &resized).is_err());
    }

    #[test]
    fn vehicle_frame_evidence_accepts_measurable_foreground_change() {
        let before = image();
        let mut after = before.clone();
        for y in 80..96 {
            for x in 80..96 {
                after.put_pixel(x, y, image::Rgba([200, 90, 50, 255]));
            }
        }
        let evidence = vehicle_smoke_frame_difference(&before, &after).unwrap();
        assert_eq!(evidence["changed_foreground_pixels"], 256);
        assert_eq!(evidence["pixel_change_verified"], true);
    }
}
