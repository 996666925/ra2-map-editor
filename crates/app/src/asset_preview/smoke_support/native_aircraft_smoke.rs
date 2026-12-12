//! Mode 6 observes production Rules-bound native pages in the real window.
//! This is native CPU raster -> egui texture acceptance, not map composition.
use super::*;
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, Default)]
struct Stage {
    rocket: bool,
    raw: bool,
    shadow: bool,
    primary: u16,
    secondary: u16,
    pitch: f32,
    roll: f32,
    slope: u8,
    frame: usize,
}

fn stage_input(name: &str) -> Result<Stage> {
    let mut input = Stage {
        primary: 0x1000,
        secondary: 0xa000,
        rocket: name.starts_with("rocket-"),
        ..Default::default()
    };
    match name {
        "fly-body" | "fly-return" | "rocket-body" => {}
        "fly-primary" | "rocket-primary" => input.primary = 0x7000,
        "fly-secondary" | "rocket-secondary" => input.secondary = 0x2000,
        "fly-tilt" => {
            input.pitch = 20.;
            input.roll = -15.;
        }
        "rocket-pitch" => input.pitch = 25.,
        "fly-frame-other" => input.frame = 1,
        "fly-body-slope17" => input.slope = 17,
        "fly-shadow" | "rocket-shadow" => input.shadow = true,
        "fly-shadow-tilt" => {
            input.shadow = true;
            input.pitch = 20.;
            input.roll = -15.;
        }
        "fly-shadow-frame-other" => {
            input.shadow = true;
            input.frame = 1;
        }
        "fly-shadow-slope17" => {
            input.shadow = true;
            input.slope = 17;
        }
        "fly-raw" => input.raw = true,
        _ => anyhow::bail!("Unknown native Aircraft smoke stage {name}"),
    }
    Ok(input)
}

impl Browser {
    pub(crate) fn smoke_voxel_context_configure(
        &mut self,
        ctx: &egui::Context,
        selected: &Value,
        stage: &str,
    ) -> Result<bool> {
        ensure!(
            self.error.is_none(),
            "VXL context load failed: {:?}",
            self.error
        );
        if self.request_id.is_some() || self.selection3d.is_none() {
            return Ok(false);
        }
        ensure!(
            self.native_aircraft_available(),
            "VXL context requires a published native Aircraft"
        );
        let (placement, studio) = self.smoke_placement_input(stage)?;
        ensure!(!studio, "VXL context stages do not use studio projection");
        ensure!(
            Some(
                self.aircraft_view
                    .as_ref()
                    .context("Aircraft missing")?
                    .id
                    .as_str()
            ) == selected["rules_id"].as_str(),
            "VXL context selection changed"
        );
        self.clear_native_context();
        if !self.native3d.enabled {
            self.switch_native3d(true);
        }
        let aircraft = self.aircraft_view.as_mut().unwrap();
        aircraft.placement = Some(placement);
        aircraft.pose.pitch_degrees = 15.;
        aircraft.pose.roll_degrees = -8.;
        self.native3d.aircraft = true;
        self.native3d.shadow = false;
        self.native3d.frame = 0;
        self.native3d.remap_enabled = false;
        self.preferences.checkerboard = false;
        self.camera.reset_fit();
        self.request_native3d();
        ensure!(
            self.error.is_none(),
            "VXL context page request failed: {:?}",
            self.error
        );
        ctx.request_repaint();
        Ok(true)
    }

    /// Select an actual published Rules identity through the production picker.
    /// Fly must support a positive shadow test; Rocket keeps its real NoShadow.
    pub(crate) fn smoke_native_aircraft_choose(&mut self, rocket: bool) -> Result<Value> {
        let catalog = self
            .current_objects()
            .context("Native Aircraft smoke has no published Catalog")?
            .catalog
            .clone();
        let kind = if rocket {
            LocomotorKind::Rocket
        } else {
            LocomotorKind::Fly
        };
        let ids = catalog
            .object_types
            .get("Aircraft")
            .context("No AircraftTypes")?;
        let id = ids
            .iter()
            .filter(|id| {
                catalog.aircraft_appearance(id).is_some_and(|a| {
                    a.model_source == AircraftModelSource::Voxel
                        && a.locomotor == kind
                        && a.model_file.is_some()
                        && a.bound_voxels.is_some()
                        && (rocket || (!a.no_shadow && a.shadow_index >= 0))
                })
            })
            .min_by_key(|id| {
                // Prefer real multiframe SPYP, then ORCA, without creating resources.
                let preferred = if rocket { "V3ROCKET" } else { "SPYP" };
                if id.eq_ignore_ascii_case(preferred) {
                    0
                } else if !rocket && id.eq_ignore_ascii_case("ORCA") {
                    1
                } else {
                    2
                }
            })
            .cloned()
            .with_context(|| format!("No eligible published VXL {kind:?} Aircraft"))?;
        let a = catalog
            .aircraft_appearance(&id)
            .context("Aircraft identity disappeared")?;
        let evidence = json!({
            "rules_id":id,"model_file":a.model_file,"image":a.image,
            "art_section":a.art_section,"locomotor":format!("{kind:?}"),
            "use_buffer":a.use_buffer,"shadow_index":a.shadow_index,
            "considered_aircraft":a.considered_aircraft,"no_shadow":a.no_shadow,
            "bound_voxels":format!("{:?}",a.bound_voxels),
            "selection_scope":"Production enter_aircraft_mode/select_aircraft; published Catalog/VFS; no generated overlay, no OS click claim"
        });
        self.enter_aircraft_mode();
        self.select_aircraft(&id);
        ensure!(
            self.error.is_none(),
            "Native Aircraft picker failed: {:?}",
            self.error
        );
        Ok(evidence)
    }

    /// One-shot mutation. Polling probes never resubmit or repair parameters.
    /// false is only an explicitly unavailable second primary HVA frame.
    pub(crate) fn smoke_native_aircraft_configure(
        &mut self,
        ctx: &egui::Context,
        selected: &Value,
        stage: &str,
    ) -> Result<Option<bool>> {
        let input = stage_input(stage)?;
        ensure!(
            self.error.is_none(),
            "Native Aircraft load failed: {:?}",
            self.error
        );
        if self.request_id.is_some() || self.view3d.is_none() {
            return Ok(None);
        }
        let view = self.view3d.as_ref().unwrap();
        ensure!(
            selected["model_file"]
                .as_str()
                .is_some_and(|name| view.scene.name.eq_ignore_ascii_case(name)),
            "Native Aircraft scene differs from the selected Catalog model"
        );
        if input.frame > 0 && super::super::primary_frame_count(view) <= input.frame {
            return Ok(Some(false));
        }
        ensure!(
            self.native_aircraft_available(),
            "Selected Aircraft has no native Rules pose"
        );
        if !self.native3d.enabled {
            self.switch_native3d(true);
        }
        let aircraft = self
            .aircraft_view
            .as_mut()
            .context("Aircraft picker identity lost")?;
        aircraft.placement = None; // Exercise distinct primary/secondary, not a bound map facing.
        aircraft.pose.primary_facing = input.primary;
        aircraft.pose.secondary_facing = input.secondary;
        aircraft.pose.pitch_degrees = input.pitch;
        aircraft.pose.roll_degrees = input.roll;
        aircraft.pose.ground_slope = input.slope;
        self.native3d.aircraft = !input.raw;
        self.native3d.shadow = input.shadow;
        self.native3d.frame = input.frame;
        self.native3d.facing = 64;
        self.native3d.buffered = false;
        self.native3d.remap_enabled = false;
        self.preferences.checkerboard = false;
        self.camera.reset_fit();
        self.request_native3d();
        ensure!(
            self.error.is_none() && self.request_id.is_some(),
            "Native Aircraft stage did not submit a production request: {:?}",
            self.error
        );
        ctx.request_repaint();
        Ok(Some(true))
    }

    pub(crate) fn smoke_native_aircraft_probe(
        &mut self,
        ctx: &egui::Context,
        selected: &Value,
        stage: &str,
    ) -> Result<Option<Value>> {
        let Some(mut probe) = self.smoke_probe()? else {
            return Ok(None);
        };
        let input = stage_input(stage)?;
        ensure!(
            self.native3d.enabled
                && self.native3d.aircraft != input.raw
                && self.native3d.shadow == input.shadow
                && self.native3d.frame == input.frame,
            "Native Aircraft controls changed during {stage}"
        );
        let aircraft = self
            .aircraft_view
            .as_ref()
            .context("Native Aircraft identity lost")?;
        ensure!(
            Some(aircraft.id.as_str()) == selected["rules_id"].as_str()
                && aircraft.placement.is_none(),
            "Native Aircraft identity/placement changed"
        );
        ensure!(
            aircraft.pose.primary_facing == input.primary
                && aircraft.pose.secondary_facing == input.secondary
                && aircraft.pose.pitch_degrees == input.pitch
                && aircraft.pose.roll_degrees == input.roll
                && aircraft.pose.ground_slope == input.slope,
            "Native Aircraft manual pose changed during {stage}"
        );
        let key = self.native_aircraft_request()?;
        let pose = key
            .request
            .aircraft
            .context("Native Aircraft request lost its pose")?;
        ensure!(
            pose.kind
                == if input.rocket {
                    AircraftRasterKind3d::Rocket
                } else {
                    AircraftRasterKind3d::Fly
                },
            "Native Aircraft locomotor differs from stage"
        );
        ensure!(
            key.request.remap.is_none() && !key.request.selection.attach_companions,
            "Native Aircraft stage unexpectedly enables remap or companions"
        );
        let request = if input.raw {
            ensure!(
                self.native3d.aircraft_key.is_none()
                    && self.native3d.facing == 64
                    && !self.native3d.buffered
                    && !self.native3d.remap_enabled,
                "Raw VXL return retained Rules parameters"
            );
            let mut request = key.request.clone();
            request.aircraft = None;
            request.facing = self.native3d.facing;
            request.use_buffer = self.native3d.buffered;
            request
        } else {
            ensure!(
                self.native3d.aircraft_key.as_ref() == Some(&key),
                "Native Aircraft displayed request does not match current Rules/pose"
            );
            ensure!(
                Some(key.request.use_buffer) == selected["use_buffer"].as_bool(),
                "Native Aircraft UseBuffer differs from its own Rules identity"
            );
            key.request.clone()
        };
        let displayed = self
            .displayed
            .as_ref()
            .context("Native Aircraft response missing")?;
        let view = self
            .view3d
            .as_ref()
            .context("Native Aircraft lost the retained scene")?;
        ensure!(
            displayed.metadata.kind == AssetKind::Vxl
                && selected["model_file"]
                    .as_str()
                    .is_some_and(|name| displayed.metadata.name.eq_ignore_ascii_case(name))
                && displayed.metadata.index == input.frame
                && displayed.metadata.actual_size == displayed.canvas
                && displayed.metadata.canvas_size == displayed.canvas,
            "Native Aircraft production metadata differs from requested frame/model"
        );
        ensure!(
            !displayed.metadata.source.is_empty() && !displayed.metadata.palette.is_empty(),
            "Native Aircraft response lacks source/palette provenance"
        );
        let empty = input.shadow && (input.slope >= 17 || pose.no_shadow);
        ensure!(
            displayed.metadata.empty == empty,
            "Unexpected native Aircraft empty result in {stage}"
        );
        if empty {
            ensure!(
                displayed.image.rgba.iter().all(|&b| b == 0)
                    && displayed.image.indices.iter().all(|&b| b == 0),
                "Rejected native shadow retained stencil pixels"
            );
        } else {
            ensure!(
                displayed
                    .image
                    .rgba
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .filter(|p| p[3] == 255)
                    .count()
                    >= 4,
                "Native Aircraft page has insufficient opaque pixels"
            );
        }
        if input.raw {
            ensure!(
                displayed
                    .metadata
                    .view_note
                    .contains("fixed native CPU rawprimary=")
                    && !displayed
                        .metadata
                        .view_note
                        .contains("aircraft static pose"),
                "Raw VXL stage still displays the Aircraft raster"
            );
        } else {
            let owner = if input.rocket {
                input.primary
            } else {
                input.secondary
            };
            let facing = ra2_map_voxel::vxl_raster::voxel_facing_step_u16(owner) * 8;
            let note = &displayed.metadata.view_note;
            ensure!(
                note.contains("aircraft static pose")
                    && note.contains(&format!("canonical facing={facing} "))
                    && note.contains("body slope=0")
                    && note.contains(&format!(
                        "requested body frame={} rendered frame={}",
                        input.frame,
                        if input.shadow { 0 } else { input.frame }
                    )),
                "Native Aircraft production raster parameters do not match {stage}"
            );
            if stage == "fly-shadow-slope17" {
                ensure!(
                    note.contains("unsupported shadow slope"),
                    "Slope 17 did not reject the shadow"
                );
            }
            if input.shadow && pose.no_shadow {
                ensure!(
                    note.contains("shadow=none (NoShadow)"),
                    "NoShadow was not respected"
                );
            }
        }
        let rect = self.canvas_rect.context("Native Aircraft has no canvas")?;
        let extent = egui::vec2(displayed.canvas[0] as f32, displayed.canvas[1] as f32);
        let (zoom, pan) = self.camera.view(rect.size(), extent);
        let hash = displayed
            .image
            .rgba
            .iter()
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
            });
        probe["stage"] = stage.into();
        probe["capture_state"] = json!({
            "key":format!("{key:?}"),"request":format!("{request:?}"),
            "native_enabled":self.native3d.enabled,"rules_pose":self.native3d.aircraft,
            "shadow":self.native3d.shadow,"empty":displayed.metadata.empty,
            "scene_identity":format!("{:p}",Arc::as_ptr(&view.scene)),
            "image_identity":format!("{:p}",Arc::as_ptr(&displayed.image)),
            "texture":format!("{:?}",displayed.texture.id()),
            "rgba_fnv1a64":format!("{hash:016x}"),"size":displayed.canvas,
            "native_offset":displayed.metadata.offset,
            "canvas":[rect.min.x,rect.min.y,rect.max.x,rect.max.y],
            "zoom":zoom,"pan":[pan.x,pan.y],"pixels_per_point":ctx.pixels_per_point(),
            "checkerboard":self.preferences.checkerboard
        });
        Ok(Some(probe))
    }

    pub(crate) fn smoke_native_aircraft_window(
        &mut self,
        ctx: &egui::Context,
        screenshot: &egui::ColorImage,
        output: &Path,
        stage: &str,
    ) -> Result<Value> {
        let displayed = self
            .displayed
            .as_ref()
            .context("Native Aircraft pixels lost before screenshot")?;
        let rect = self.canvas_rect.context("Native Aircraft canvas lost")?;
        let extent = egui::vec2(displayed.canvas[0] as f32, displayed.canvas[1] as f32);
        let (zoom, pan) = self.camera.view(rect.size(), extent);
        let bounds = egui::Rect::from_center_size(rect.center() + pan, extent * zoom);
        let filename = format!("{stage}-native.png");
        image::save_buffer(
            output.join(&filename),
            &displayed.image.rgba,
            displayed.canvas[0],
            displayed.canvas[1],
            image::ColorType::Rgba8,
        )?;
        let mut proof = if displayed.metadata.empty {
            ensure!(
                !self.preferences.checkerboard,
                "Empty native page requires a flat background"
            );
            // An empty native reply is 1x1 and the camera may cap its zoom.
            // No texture is drawn for metadata.empty: sample the stable canvas
            // surface instead, outside the image border drawn around `bounds`.
            let interior = rect.shrink(3.);
            ensure!(
                interior.width() >= 8. && interior.height() >= 8.,
                "Empty native page is too small to sample"
            );
            // Use a corner block wholly on one side of both possible image
            // border lines; the 3..11 point block clears the 16 point fit margin.
            let block = egui::Rect::from_min_size(interior.min, egui::vec2(8., 8.));
            ensure!(
                !block.intersects(bounds.expand(2.)) || bounds.shrink(2.).contains_rect(block),
                "Empty native page has no stable corner background block"
            );
            let background = theme::SURFACE.to_array().repeat(25);
            let mut proof = crate::asset_preview::smoke::smoke_nearest_opaque_window(
                &background,
                [5, 5],
                block,
                block,
                ctx.pixels_per_point(),
                screenshot,
            )?;
            proof["matches_production_rgba"] = false.into();
            proof["empty_page_background_verified"] = true.into();
            proof["comparison_scope"] = "Transparent production page checked separately; 25 canvas-corner surface-background samples, not stencil opacity".into();
            proof
        } else {
            crate::asset_preview::smoke::smoke_nearest_opaque_window(
                &displayed.image.rgba,
                displayed.canvas.map(|v| v as usize),
                bounds,
                rect.intersect(bounds),
                ctx.pixels_per_point(),
                screenshot,
            )?
        };
        // Exact CPU pixel+native-crop comparisons supplement the window sampler.
        // No screenshot/color hash is used as an equality oracle.
        if let Some((reference, equal)) = match stage {
            "fly-primary" | "fly-body-slope17" | "fly-return" => Some(("fly-body", true)),
            "fly-secondary" | "fly-tilt" => Some(("fly-body", false)),
            "fly-shadow-tilt" | "fly-shadow-frame-other" => Some(("fly-shadow", true)),
            "rocket-secondary" => Some(("rocket-body", true)),
            "rocket-primary" | "rocket-pitch" => Some(("rocket-body", false)),
            _ => None,
        } {
            let baseline = image::open(output.join(format!("{reference}-native.png")))?.to_rgba8();
            let metadata: Value = serde_json::from_slice(&std::fs::read(
                output.join(format!("{reference}-native.json")),
            )?)?;
            let same = baseline.dimensions() == (displayed.canvas[0], displayed.canvas[1])
                && baseline.as_raw() == &displayed.image.rgba
                && metadata["native_offset"] == json!(displayed.metadata.offset);
            ensure!(
                same == equal,
                "Native Aircraft {stage} vs {reference}: expected pixel/crop equality={equal}, actual={same}"
            );
            proof["native_comparison"] = json!({"reference":reference,"pixels_and_crop_equal":same,
                "expected_equal":equal,"comparison":"Exact RGBA bytes, dimensions and native crop offset"});
        }
        // A new model may legitimately contain an unchanged second HVA frame.
        if stage == "fly-frame-other" {
            let baseline = image::open(output.join("fly-body-native.png"))?.to_rgba8();
            proof["body_frame_pixels_changed"] = (baseline.dimensions()
                != (displayed.canvas[0], displayed.canvas[1])
                || baseline.as_raw() != &displayed.image.rgba)
                .into();
        }
        let [width, height] = screenshot.resolution();
        let ppp = ctx.pixels_per_point();
        let min = [
            (rect.min.x * ppp).floor().clamp(0., width as f32) as usize,
            (rect.min.y * ppp).floor().clamp(0., height as f32) as usize,
        ];
        let max = [
            (rect.max.x * ppp).ceil().clamp(0., width as f32) as usize,
            (rect.max.y * ppp).ceil().clamp(0., height as f32) as usize,
        ];
        ensure!(
            max[0] > min[0] && max[1] > min[1],
            "Native Aircraft screenshot canvas is empty"
        );
        let mut rgba = Vec::with_capacity((max[0] - min[0]) * (max[1] - min[1]) * 4);
        for y in min[1]..max[1] {
            for x in min[0]..max[0] {
                rgba.extend(screenshot.pixels()[y * width + x].to_array());
            }
        }
        let canvas_file = format!("{stage}-canvas.png");
        image::save_buffer(
            output.join(&canvas_file),
            &rgba,
            (max[0] - min[0]) as u32,
            (max[1] - min[1]) as u32,
            image::ColorType::Rgba8,
        )?;
        proof["production_raster"] = filename.into();
        proof["canvas_screenshot"] = canvas_file.into();
        proof["native_offset"] = json!(displayed.metadata.offset);
        proof["size"] = json!(displayed.canvas);
        proof["empty"] = displayed.metadata.empty.into();
        proof["placement_scope"] = "Unbound static pose page; native offset is metadata, not an egui image offset or map anchor".into();
        std::fs::write(
            output.join(format!("{stage}-native.json")),
            serde_json::to_vec_pretty(&proof)?,
        )?;
        Ok(proof)
    }
}
