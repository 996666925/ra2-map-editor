//! Native-window acceptance through published-map infantry and placed workers.
use super::*;
use serde_json::{Value, json};
use std::path::Path;

impl Browser {
    pub(crate) fn smoke_objects_follow(&mut self, source: &PreviewSource) -> Result<bool> {
        self.preferences.map_source = true;
        if self.source.as_ref() != Some(source) {
            self.smoke_mount_source(source.clone());
            return Ok(false);
        }
        if let Some(error) = &self.error {
            anyhow::bail!("P5 source failed: {error}");
        }
        Ok(self.request_id.is_none()
            && self.catalog.is_some()
            && self.applied_objects.is_some()
            && self.applied_scene.is_some())
    }

    pub(crate) fn smoke_objects_configure(
        &mut self,
        ctx: &egui::Context,
        stage: u8,
    ) -> Result<Value> {
        match stage {
            67 | 68 => {
                self.smoke_infantry_request(stage == 68)?;
                Ok(Value::Null)
            }
            69 => self.smoke_placed_start(ctx),
            70 => {
                self.smoke_placed_options(false, true)?;
                Ok(Value::Null)
            }
            71 => {
                self.smoke_open("gi.shp", 0);
                self.camera.reset_fit();
                Ok(Value::Null)
            }
            _ => anyhow::bail!("Unknown P5 stage {stage}"),
        }
    }

    pub(crate) fn smoke_objects_options(&mut self, lighting: bool, remap: bool) -> Result<()> {
        self.smoke_placed_options(lighting, remap)
    }

    pub(crate) fn smoke_objects_blackout(&mut self, house_blackout: bool) -> Result<()> {
        self.smoke_placed_blackout(house_blackout)
    }

    pub(crate) fn smoke_objects_snapshot(
        &self,
        stage: u8,
    ) -> Result<Option<(Value, Arc<DecodedImage>)>> {
        if stage == 87 {
            return self.smoke_placed_probe_min_draws(1);
        }
        if stage == 69 || stage == 70 {
            return self.smoke_placed_probe();
        }
        let probe = if stage == 67 || stage == 68 {
            self.smoke_infantry_probe()?
        } else {
            self.smoke_probe()?
        };
        let Some(probe) = probe else {
            return Ok(None);
        };
        let displayed = self
            .displayed
            .as_ref()
            .context("P5 production pixels disappeared")?;
        if stage == 71 {
            ensure!(
                displayed.metadata.name.eq_ignore_ascii_case("gi.shp")
                    && displayed.metadata.index == 0,
                "P5 failed to restore raw gi.shp frame zero"
            );
            ensure!(
                self.object_view.is_none() && self.placed_view.is_none(),
                "P5 retained an object mode"
            );
        }
        Ok(Some((probe, displayed.image.clone())))
    }

    pub(crate) fn smoke_objects_window(
        &mut self,
        ctx: &egui::Context,
        screenshot: &egui::ColorImage,
        stage: u8,
        directory: &Path,
        baseline: Option<&DecodedImage>,
    ) -> Result<Value> {
        self.smoke_objects_window_with_damage(ctx, screenshot, stage, directory, baseline, &[])
    }

    pub(crate) fn smoke_objects_window_with_damage(
        &mut self,
        ctx: &egui::Context,
        screenshot: &egui::ColorImage,
        stage: u8,
        directory: &Path,
        baseline: Option<&DecodedImage>,
        health_pixels: &[usize],
    ) -> Result<Value> {
        let (_, raster) = self
            .smoke_objects_snapshot(stage)?
            .context("P5 screenshot has no production raster")?;
        let size = [raster.info.width as usize, raster.info.height as usize];
        let (canvas, offset) = if matches!(stage, 69 | 70 | 87) {
            ([raster.info.width, raster.info.height], [0, 0])
        } else {
            let displayed = self
                .displayed
                .as_ref()
                .context("P5 screenshot lost displayed image")?;
            (displayed.canvas, displayed.metadata.offset)
        };
        let rect = self
            .canvas_rect
            .context("P5 screenshot has no visible viewport")?;
        let canvas_size = egui::vec2(canvas[0] as f32, canvas[1] as f32);
        let (zoom, pan) = self.camera.view(rect.size(), canvas_size);
        let canvas_bounds = egui::Rect::from_center_size(rect.center() + pan, canvas_size * zoom);
        let bounds = egui::Rect::from_min_size(
            canvas_bounds.min + egui::vec2(offset[0] as f32, offset[1] as f32) * zoom,
            egui::vec2(size[0] as f32, size[1] as f32) * zoom,
        );
        let name = format!("{}-raster.png", Self::smoke_stage_name(stage));
        image::save_buffer(
            directory.join(&name),
            &raster.rgba,
            raster.info.width,
            raster.info.height,
            image::ColorType::Rgba8,
        )?;
        let mut proof = super::smoke_nearest_opaque_window(
            &raster.rgba,
            size,
            bounds,
            rect.intersect(canvas_bounds),
            ctx.pixels_per_point(),
            screenshot,
        )?;
        // Placed rasters have an opaque game background. Require visible
        // source object samples too, and a visible changed texel at stage 70.
        let background = raster.rgba.get(..4).context("P5 empty source raster")?;
        let clip = rect.intersect(canvas_bounds);
        let mut foreground_samples = 0usize;
        let mut changed_samples = 0usize;
        let mut health_samples = 0usize;
        let mut health_examples = Vec::new();
        if let Some(baseline) = baseline {
            ensure!(
                baseline.rgba.len() == raster.rgba.len(),
                "P5 window baseline geometry changed"
            );
        }
        for (index, pixel) in raster.rgba.as_chunks::<4>().0.iter().enumerate() {
            if pixel[3] != 255 {
                continue;
            }
            let source = [index % size[0], index / size[0]];
            let Some([x, y]) = super::smoke_nearest_window_pixel(
                source,
                size,
                bounds,
                clip,
                ctx.pixels_per_point(),
                screenshot.resolution(),
            ) else {
                continue;
            };
            if pixel.as_slice() != background {
                foreground_samples += 1;
            }
            if baseline.is_some_and(|old| old.rgba[index * 4..index * 4 + 3] != pixel[..3]) {
                changed_samples += 1;
            }
            if pixel.as_slice() != background && health_pixels.binary_search(&index).is_ok() {
                health_samples += 1;
                if health_examples.len() < 8 {
                    let width = screenshot.resolution()[0];
                    let actual = screenshot.pixels()[y * width + x].to_array();
                    health_examples.push(json!({"source":source,"window_physical":[x,y],
                        "expected_healthy_rgba":pixel,"actual_rgba":actual}));
                }
            }
        }
        if !health_pixels.is_empty() {
            ensure!(
                health_samples >= 4,
                "P5 native window did not verify enough health-dependent GAPOWR foreground texels"
            );
            proof["window_health_pixel_samples"] = health_samples.into();
            proof["window_health_examples"] = json!(health_examples);
        }
        ensure!(
            foreground_samples >= 4,
            "P5 window has too few actual object texel samples"
        );
        if baseline.is_some() {
            ensure!(
                changed_samples > 0,
                "P5 control has no visible changed texel in the native window"
            );
        }
        proof["window_foreground_pixel_samples"] = foreground_samples.into();
        proof["window_control_changed_pixel_samples"] = changed_samples.into();
        proof["production_raster"] = name.into();
        proof["canvas"] = json!(canvas);
        proof["offset"] = json!(offset);
        proof["observed_nonempty_gpu_screenshots"] = 1.into();
        proof["window_scope"] =
            "Actual eframe native screenshot samples of the production worker raster".into();
        Ok(proof)
    }

    pub(crate) fn smoke_objects_released(
        &self,
        ctx: &egui::Context,
        images: &[std::sync::Weak<DecodedImage>],
    ) -> Value {
        let live = images
            .iter()
            .filter(|image| image.strong_count() > 0)
            .count();
        let textures = ctx
            .tex_manager()
            .read()
            .allocated()
            .filter(|(_, meta)| meta.name == "asset-preview-placed")
            .count();
        json!({"observed_object_images":images.len(),"live_object_images":live,
            "placed_texture_allocations":textures,"placed_mode":self.placed_view.is_some(),
            "infantry_mode":self.object_view.is_some(),
            "released":live == 0 && textures == 0 && self.placed_view.is_none() && self.object_view.is_none(),
            "scope":"Observed image Arc release and egui named texture allocation release; map remains published; worker cancellation is cooperative"})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_placed_clears_its_status_and_canvas_but_inactive_clear_preserves_raw_error() {
        let ctx = egui::Context::default();
        let mut browser = Browser::new(ctx, None, &AssetSelection::default()).unwrap();
        browser.error = Some("raw decode error".into());
        browser.clear_placed();
        assert_eq!(browser.error.as_deref(), Some("raw decode error"));
        browser.placed_view = Some(crate::asset_preview::placed_objects::PlacedView::default());
        browser.notice = Some("placed notice".into());
        browser.export_status = Some("placed export".into());
        browser.canvas_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(40., 40.),
        ));
        browser.clear_placed();
        assert!(browser.placed_view.is_none());
        assert!(browser.error.is_none());
        assert!(browser.notice.is_none());
        assert!(browser.export_status.is_none());
        assert!(browser.canvas_rect.is_none());
    }
}
