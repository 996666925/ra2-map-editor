//! Native-window acceptance for frozen map pixels, separate from orbit framing.
use super::*;
use serde_json::{Value, json};
use std::path::Path;

impl Browser {
    pub(crate) fn smoke_native_context_begin(
        &mut self,
        ctx: &egui::Context,
        stage: &str,
    ) -> Result<()> {
        self.clear_native_context();
        if stage.ends_with("studio") {
            return Ok(());
        }
        ensure!(
            self.native_context_key().is_some(),
            "Native context stage has no valid Aircraft binding"
        );
        self.native_context.enabled = true;
        self.start_native_context(ctx);
        ensure!(
            self.native_context.error.is_none(),
            "Native context request failed: {:?}",
            self.native_context.error
        );
        Ok(())
    }

    pub(crate) fn smoke_native_context_probe(
        &mut self,
        ctx: &egui::Context,
        selected: &Value,
        stage: &str,
        output: &Path,
    ) -> Result<Option<Value>> {
        let mut probe = if self.native3d.enabled {
            let Some(mut probe) = self.smoke_probe()? else {
                return Ok(None);
            };
            let aircraft = self
                .aircraft_view
                .as_ref()
                .context("VXL Aircraft identity lost")?;
            ensure!(
                Some(aircraft.id.as_str()) == selected["rules_id"].as_str(),
                "VXL context Rules identity changed"
            );
            self.smoke_placement_evidence(&mut probe, stage)?;
            if selected["no_shadow"].as_bool() == Some(true) {
                let request = self.native_aircraft_request()?.request;
                ensure!(
                    request.aircraft.is_some_and(|pose| pose.no_shadow),
                    "NoShadow Rules did not reach the production native request"
                );
                let pages = ra2_map_assets::preview::scene3d::load_aircraft_raster_pages(
                    self.source.as_ref().context("Native source missing")?,
                    &request,
                    ra2_map_assets::preview::PreviewLimits::default(),
                    &|| false,
                )?;
                ensure!(
                    !pages.body.metadata.empty
                        && pages.shadow.metadata.empty
                        && pages.shadow.canvas == [1, 1]
                        && pages
                            .shadow
                            .image
                            .rgba
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .all(|p| p[3] == 0),
                    "NoShadow native body/shadow page admission is incorrect"
                );
                probe["native_no_shadow_pages"] = json!({
                    "rules_no_shadow":true,"request_no_shadow":true,
                    "body_nonempty":true,"shadow_empty":true,"shadow_canvas":pages.shadow.canvas,
                    "scope":"production raster pages from the same committed native request; context omits its empty shadow slot"
                });
            }
            probe
        } else {
            let Some(probe) = self.smoke_aircraft_probe(selected)? else {
                return Ok(None);
            };
            probe
        };
        self.poll_native_context(ctx);
        ensure!(self.native_context.enabled, "Native context mode was lost");
        ensure!(
            self.native_context.error.is_none(),
            "Native context render failed: {:?}",
            self.native_context.error
        );
        if self.native_context.request.is_some() {
            return Ok(None);
        }
        ensure!(
            self.native_context.key == self.native_context_key(),
            "Native snapshot does not match current input"
        );
        let pixels = self
            .native_context
            .image
            .as_ref()
            .context("Native request produced no image")?
            .image
            .clone();
        let filename = format!("{stage}-context.png");
        let path = output.join(&filename);
        if !path.is_file() {
            if self.exporter.busy() {
                return Ok(None);
            }
            self.exporter.start(
                ctx,
                pixels.clone(),
                [pixels.info.width, pixels.info.height],
                [0, 0],
                path,
            )?;
            return Ok(None);
        }
        if self.exporter.busy() {
            return Ok(None);
        }
        let exported = image::open(&path)?.to_rgba8();
        ensure!(
            exported.dimensions() == (pixels.info.width, pixels.info.height)
                && exported.as_raw() == &pixels.rgba,
            "Native context PNG differs from frozen production pixels"
        );
        let rect = self
            .canvas_rect
            .context("Native context has no UI canvas")?;
        let (zoom, pan) = self.camera.view(
            rect.size(),
            egui::vec2(pixels.info.width as f32, pixels.info.height as f32),
        );
        let hash = pixels.rgba.iter().fold(0xcbf29ce484222325u64, |h, b| {
            (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        });
        let context = self.native_context.image.as_ref().unwrap();
        let sample = self
            .aircraft_placement_sample()
            .context("Missing placement")??;
        probe["framing"] = json!({"capture_state":{
            "rgba_fnv1a64":format!("{hash:016x}"), "canvas":[rect.min.x,rect.min.y,rect.max.x,rect.max.y],
            "zoom":zoom,"pan":[pan.x,pan.y],"size":[pixels.info.width,pixels.info.height],
            "world_bounds":[context.bounds.min.x,context.bounds.min.y,context.bounds.max.x,context.bounds.max.y],
            "placement":{"xyz":sample.xyz,"shadow_z":sample.shadow_z,"slope":sample.slope}
        },"native_context":true,"projection":"fixed native pixels","draw_count":context.draws,
        "production_png":filename,"export_pixels_equal":true,
        "scope":"Frozen published map with replaced Aircraft native body/shadow slots. Not live world, physical shadow receiver, or original-game pixel comparison."});
        Ok(Some(probe))
    }

    pub(crate) fn smoke_native_context_window(
        &mut self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        output: &Path,
        stage: &str,
    ) -> Result<Value> {
        let pixels = self
            .native_context
            .image
            .as_ref()
            .context("Native context has no pixels")?
            .image
            .clone();
        let rect = self.canvas_rect.context("Native context has no canvas")?;
        let size = [pixels.info.width, pixels.info.height];
        let extent = egui::vec2(size[0] as f32, size[1] as f32);
        let (zoom, pan) = self.camera.view(rect.size(), extent);
        let bounds = egui::Rect::from_center_size(rect.center() + pan, extent * zoom);
        let mut proof = super::super::smoke::smoke_nearest_opaque_window(
            &pixels.rgba,
            size.map(|v| v as usize),
            bounds,
            rect.intersect(bounds),
            ctx.pixels_per_point(),
            image,
        )?;
        let [width, height] = image.resolution();
        let ppp = ctx.pixels_per_point();
        let min = [
            (rect.min.x * ppp).floor().max(0.) as usize,
            (rect.min.y * ppp).floor().max(0.) as usize,
        ];
        let max = [
            (rect.max.x * ppp).ceil().min(width as f32) as usize,
            (rect.max.y * ppp).ceil().min(height as f32) as usize,
        ];
        ensure!(max[0] > min[0] && max[1] > min[1], "Native canvas is empty");
        let mut rgba = Vec::with_capacity((max[0] - min[0]) * (max[1] - min[1]) * 4);
        for y in min[1]..max[1] {
            for x in min[0]..max[0] {
                rgba.extend(image.pixels()[y * width + x].to_array());
            }
        }
        let file = format!("{stage}-context-canvas.png");
        image::save_buffer(
            output.join(&file),
            &rgba,
            (max[0] - min[0]) as u32,
            (max[1] - min[1]) as u32,
            image::ColorType::Rgba8,
        )?;
        proof["canvas_screenshot"] = file.into();
        proof["production_raster"] = format!("{stage}-context.png").into();
        Ok(proof)
    }
}
