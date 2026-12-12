//! Isolated native-window aircraft acceptance. Selection uses the production
//! aircraft picker entry point programmatically, not synthetic OS input.
use super::*;
use ra2_map_assets::{
    mission_resources::AircraftModelSource,
    preview::model3d::{ModelGroundMatrices3d, ModelPart},
};
use ra2_map_render::asset_preview3d::Style3d;
use ra2_map_scene::preview_camera::{OrbitCamera, Projection};
use serde_json::{Value, json};
use std::{path::Path, sync::Weak};
use vera20k_core::rules::locomotor_type::LocomotorKind;

const MAX_AIRCRAFT_VERTEX_VISITS: usize = 1_000_000;
const MAX_AIRCRAFT_INSTANCES: usize = 4096;

impl Browser {
    /// Select only identities published by the actual map Catalog. No fixture
    /// Catalog is created or patched by this acceptance path.
    pub(crate) fn smoke_aircraft_choose(&mut self, glb: bool) -> Result<Option<Value>> {
        self.smoke_aircraft_choose_impl(glb, false, false)
    }

    pub(crate) fn smoke_aircraft_choose_framing(&mut self) -> Result<Option<Value>> {
        self.smoke_aircraft_choose_impl(true, true, false)
    }

    pub(crate) fn smoke_aircraft_choose_placement(&mut self) -> Result<Option<Value>> {
        self.smoke_aircraft_choose_impl(true, false, true)
    }

    fn smoke_aircraft_choose_impl(
        &mut self,
        glb: bool,
        framing: bool,
        placement: bool,
    ) -> Result<Option<Value>> {
        let catalog = self
            .current_objects()
            .context("Aircraft smoke has no published Catalog")?
            .catalog
            .clone();
        let ids = catalog
            .object_types
            .get("Aircraft")
            .context("Catalog has no AircraftTypes")?;
        let wanted = if glb {
            AircraftModelSource::Glb
        } else {
            AircraftModelSource::Voxel
        };
        let selected = ids
            .iter()
            .filter(|id| {
                catalog.aircraft_appearance(id).is_some_and(|a| {
                    a.model_source == wanted
                        && a.model_file.is_some()
                        && (!framing || a.no_shadow)
                        && (!placement
                            || (!a.no_shadow && !self.aircraft_map_records(id).is_empty()))
                        && (glb
                            || a.bound_voxels
                                .as_ref()
                                .is_some_and(|b| b.main.hva.is_some()))
                })
            })
            // Preserve the original first-match picker for =1. For =2 prefer
            // Fly, while admitting other locomotors with only legal manual tilt.
            .min_by_key(|id| {
                usize::from(
                    framing
                        && catalog
                            .aircraft_appearance(id)
                            .is_some_and(|a| a.locomotor != LocomotorKind::Fly),
                )
            })
            .cloned();
        let Some(id) = selected else {
            ensure!(
                glb,
                "No Catalog AircraftType with VXL and explicitly bound main HVA"
            );
            return Ok(None);
        };
        let a = catalog
            .aircraft_appearance(&id)
            .context("Selected AircraftType disappeared")?;
        let parts: Vec<_> = a
            .bound_voxels
            .as_ref()
            .map(|b| {
                std::iter::once(&b.main)
                    .chain(b.auxiliary.iter())
                    .chain(b.barrel.iter())
                    .map(|p| json!({"vxl": p.vxl, "hva": p.hva, "rigid": p.hva.is_none()}))
                    .collect()
            })
            .unwrap_or_default();
        let evidence = json!({
            "rules_id": id, "catalog_registry": "AircraftTypes", "catalog_types": ids.len(),
            "image": a.image, "art_section": a.art_section, "model_file": a.model_file,
            "model_kind": if glb { "GLB" } else { "VXL" }, "bound_parts": parts,
            "no_shadow": a.no_shadow, "locomotor": format!("{:?}", a.locomotor),
            "selection_scope": "Programmatic call to the same select_aircraft entry point used by the UI; no OS click assertion",
            "resource_scope": "Actual published map Catalog and VFS; authored map/mod models may be fixtures, no retail GLB assertion",
        });
        self.enter_aircraft_mode();
        self.select_aircraft(&id);
        if let Some(error) = &self.error {
            anyhow::bail!("Aircraft selection failed: {error}");
        }
        Ok(Some(evidence))
    }

    /// Called once per stage, never from the polling probe. `false` means that
    /// the two animation captures are inapplicable, not a fabricated frame.
    pub(crate) fn smoke_aircraft_configure(
        &mut self,
        selected: &Value,
        stage: &str,
    ) -> Result<Option<bool>> {
        if self.smoke_aircraft_probe(selected)?.is_none() {
            return Ok(None);
        }
        if stage.starts_with("placement-") || stage.starts_with("terrain-") {
            return self.smoke_aircraft_placement_configure(stage).map(Some);
        }
        self.playing = false;
        let view = self.view3d.as_mut().context("Aircraft view disappeared")?;
        view.grid = false;
        view.axes = false;
        if stage == "legacy" {
            return Ok(Some(true));
        }
        ensure!(
            selected["model_kind"] == "GLB",
            "Framing requires a GLB aircraft"
        );
        let aircraft = self
            .aircraft_view
            .as_mut()
            .context("Missing aircraft controls")?;
        let appearance = self
            .applied_objects
            .as_ref()
            .and_then(|o| o.catalog.aircraft_appearance(&aircraft.id))
            .context("Aircraft Catalog identity disappeared")?;
        ensure!(
            appearance.no_shadow,
            "Framing requires Catalog NoShadow=yes"
        );
        let game = view.game.as_mut().context("Missing Game view")?;
        ensure!(game.active, "Framing requires active ART Game instances");
        let model = view.scene.model.as_ref().context("Missing GLB model")?;
        let metadata = model.game.as_ref().context("Missing ART metadata")?;
        let animated = metadata.parts.iter().position(|part| {
            part.part != ModelPart::Shadow
                && part.clip.is_some()
                && part.frame_count > 1
                && part
                    .instances
                    .clone()
                    .any(|i| game.visible.get(i).copied().unwrap_or(false))
        });
        if matches!(stage, "animation-first" | "animation-other") && animated.is_none() {
            return Ok(Some(false));
        }
        ensure!(
            matches!(
                stage,
                "catalog"
                    | "level"
                    | "tilt"
                    | "orthographic"
                    | "animation-first"
                    | "animation-other"
                    | "studio"
                    | "return-game"
            ),
            "Unknown aircraft framing stage: {stage}"
        );
        // Only the animation-other stage retains the previous camera and fit
        // state. Auto-fit remains production-owned, so camera chasing is caught.
        if stage != "animation-other" {
            aircraft.pose = Default::default();
            if !matches!(stage, "catalog" | "level") {
                aircraft.pose.primary_facing = 0x6000;
                aircraft.pose.secondary_facing = 0xA000;
                if matches!(
                    appearance.locomotor,
                    LocomotorKind::Fly | LocomotorKind::Rocket
                ) {
                    aircraft.pose.pitch_degrees = 18.;
                }
                if appearance.locomotor == LocomotorKind::Fly {
                    aircraft.pose.roll_degrees = -24.;
                }
            }
            game.ground_enabled = false;
            game.frames.fill(None); // None is literal rest, never frame zero.
            view.style = if stage == "studio" {
                Style3d::Studio
            } else {
                Style3d::Game
            };
            view.camera = OrbitCamera::default();
            view.camera.set_projection(if stage == "orthographic" {
                Projection::Orthographic
            } else {
                Projection::Perspective
            });
        }
        if let Some(slot) =
            animated.filter(|_| matches!(stage, "animation-first" | "animation-other"))
        {
            game.frames[slot] = Some(if stage == "animation-first" {
                0
            } else {
                (metadata.parts[slot].frame_count / 3).max(1)
            });
        }
        if stage != "animation-other" {
            view.aircraft_game_camera();
            view.reset_model_fit();
        }
        Ok(Some(true))
    }

    pub(crate) fn smoke_aircraft_probe(&self, selected: &Value) -> Result<Option<Value>> {
        if let Some(error) = &self.error {
            anyhow::bail!("Aircraft preview failed: {error}");
        }
        if let Some(error) = self.renderer3d.as_ref().and_then(|r| r.last_error()) {
            anyhow::bail!("Aircraft GPU renderer failed: {error}");
        }
        if self.request_id.is_some() || self.game_model_pending {
            return Ok(None);
        }
        ensure!(
            self.aircraft_view
                .as_ref()
                .is_some_and(|v| Some(v.id.as_str()) == selected["rules_id"].as_str()),
            "Aircraft Rules id lost"
        );
        let Some(view) = &self.view3d else {
            return Ok(None);
        };
        ensure!(
            self.displayed.is_none(),
            "Aircraft scene retained a stale 2D raster"
        );
        ensure!(
            Some(view.scene.name.to_ascii_lowercase())
                == selected["model_file"].as_str().map(str::to_ascii_lowercase),
            "Aircraft model differs from Catalog"
        );
        ensure!(
            !view.scene.source.is_empty(),
            "Aircraft model lacks VFS source"
        );
        ensure!(
            !self.native3d.enabled,
            "Aircraft smoke requires the interactive GPU scene, not fixed native raster"
        );
        let drawable = if let Some(model) = &view.scene.model {
            // Model scenes intentionally keep their vertices in Model, not
            // the legacy voxel-part buffers. Inspect visible ART instances;
            // an empty voxel placeholder is not evidence of an empty GLB.
            model
                .game
                .as_ref()
                .zip(view.active_game())
                .is_some_and(|(metadata, game)| {
                    metadata
                        .instances
                        .iter()
                        .enumerate()
                        .any(|(index, instance)| {
                            game.visible.get(index).copied().unwrap_or(false)
                                && model
                                    .model
                                    .meshes
                                    .get(instance.mesh)
                                    .and_then(|mesh| mesh.primitives.get(instance.primitive))
                                    .is_some_and(|primitive| {
                                        !primitive.positions.is_empty()
                                            && !primitive.indices.is_empty()
                                    })
                        })
                })
        } else {
            view.scene
                .parts
                .iter()
                .any(|p| !p.vertices.is_empty() && !p.indices.is_empty())
        };
        ensure!(drawable, "Aircraft scene has no drawable geometry");
        let dependencies: Vec<_> = view
            .scene
            .dependencies
            .iter()
            .map(|d| json!({"name":d.name,"source":d.source,"bytes":d.bytes}))
            .collect();
        if selected["model_kind"] == "VXL" {
            let bound = self
                .selection3d
                .as_ref()
                .and_then(|s| s.bound_voxels.as_ref())
                .context("Aircraft VXL request has no explicit Rules binding")?;
            let requested: Vec<_> = std::iter::once(&bound.main)
                .chain(bound.auxiliary.iter())
                .chain(bound.barrel.iter())
                .map(|p| json!({"vxl":p.vxl,"hva":p.hva,"rigid":p.hva.is_none()}))
                .collect();
            ensure!(
                json!(requested) == selected["bound_parts"],
                "Aircraft request changed Rules VXL/HVA identities"
            );
            for part in std::iter::once(&bound.main)
                .chain(bound.auxiliary.iter())
                .chain(bound.barrel.iter())
            {
                for name in std::iter::once(&part.vxl).chain(part.hva.iter()) {
                    ensure!(
                        view.scene
                            .dependencies
                            .iter()
                            .any(|d| d.name.eq_ignore_ascii_case(name)
                                && !d.source.is_empty()
                                && d.bytes > 0),
                        "Aircraft lacks bound dependency provenance: {name}"
                    );
                }
            }
        } else {
            ensure!(
                view.game.as_ref().is_some_and(|g| g.active),
                "Aircraft GLB has not published its ART Game layout"
            );
        }
        let Some(rect) = self.canvas_rect else {
            return Ok(None);
        };
        ensure!(
            rect.width() > 64. && rect.height() > 64.,
            "Aircraft canvas clipped"
        );
        Ok(Some(
            json!({"rules_id":selected["rules_id"],"name":view.scene.name,"source":view.scene.source,
            "dependencies":dependencies,"frame_count":view.scene.frame_count,"parts":view.scene.parts.len(),
            "canvas_points":[rect.width(),rect.height()],"grid_axes_disabled":!view.grid && !view.axes,"native_fixed_raster":self.native3d.enabled}),
        ))
    }

    /// Independent indexed-geometry oracle. Production bounds are used ONLY
    /// for the camera's near/far input; no box corners prove vertex containment.
    pub(crate) fn smoke_aircraft_framing_probe(
        &self,
        selected: &Value,
        stage: &str,
    ) -> Result<Option<Value>> {
        if stage.starts_with("placement-") || stage.starts_with("terrain-") {
            return self.smoke_aircraft_placement_probe(selected, stage);
        }
        let Some(mut evidence) = self.smoke_aircraft_probe(selected)? else {
            return Ok(None);
        };
        let appearance = self
            .current_objects()
            .and_then(|o| {
                o.catalog
                    .aircraft_appearance(selected["rules_id"].as_str()?)
            })
            .context("Missing published Aircraft appearance")?;
        ensure!(appearance.no_shadow, "Framing lost Catalog NoShadow=yes");
        let (aircraft, shadows) = self.aircraft_frame_state();
        let studio = stage == "studio";
        ensure!(
            aircraft.is_none() == studio,
            "Aircraft pose admission differs from stage {stage}"
        );
        ensure!(
            studio || !shadows,
            "NoShadow aircraft still admitted shadows"
        );
        let view = self.view3d.as_ref().context("Missing GLB view")?;
        ensure!(
            view.style
                == if studio {
                    Style3d::Studio
                } else {
                    Style3d::Game
                },
            "Unexpected style for stage {stage}"
        );
        ensure!(
            !view.grid && !view.axes && !self.playing,
            "Unstable or decorated aircraft capture"
        );
        let controls = self
            .aircraft_view
            .as_ref()
            .context("Missing Aircraft controls")?;
        let tilted = !matches!(stage, "catalog" | "level");
        let expected_pitch = if tilted
            && matches!(
                appearance.locomotor,
                LocomotorKind::Fly | LocomotorKind::Rocket
            ) {
            18.
        } else {
            0.
        };
        let expected_roll = if tilted && appearance.locomotor == LocomotorKind::Fly {
            -24.
        } else {
            0.
        };
        ensure!(
            controls.pose.primary_facing == if tilted { 0x6000 } else { 0 }
                && controls.pose.secondary_facing == if tilted { 0xA000 } else { 0 }
                && controls.pose.pitch_degrees == expected_pitch
                && controls.pose.roll_degrees == expected_roll
                && controls.pose.ground_slope == 0,
            "Manual Aircraft controls differ from configured stage {stage}"
        );
        ensure!(
            view.camera.projection()
                == if stage == "orthographic" {
                    Projection::Orthographic
                } else {
                    Projection::Perspective
                },
            "Projection differs from configured stage {stage}"
        );
        let game = view.active_game().context("ART Game instances inactive")?;
        ensure!(
            !game.ground_enabled,
            "Unexpected ground transform in aircraft oracle"
        );
        let model = view
            .scene
            .model
            .as_ref()
            .context("Missing actual GLB payload")?;
        let metadata = model
            .game
            .as_ref()
            .context("Missing actual ART instances")?;
        ensure!(
            metadata.instances.len() <= MAX_AIRCRAFT_INSTANCES,
            "Aircraft oracle instance budget exceeded ({MAX_AIRCRAFT_INSTANCES})"
        );
        let current = view
            .bounds_with_aircraft(aircraft)
            .context("No aircraft bounds")?;
        let envelope = view.game_fit_envelope_with_aircraft(aircraft);
        let bounds = envelope.unwrap_or(current);
        let rect = self.canvas_rect.context("Missing aircraft canvas")?;
        let aspect = (rect.width() / rect.height().max(1.)).clamp(0.01, 100.);
        let vp = view.camera.matrix(aspect, bounds);
        let matrices = aircraft.map(|pose| pose.matrices()).transpose()?;
        let animated_slot = metadata.parts.iter().position(|part| {
            part.part != ModelPart::Shadow
                && part.clip.is_some()
                && part.frame_count > 1
                && part
                    .instances
                    .clone()
                    .any(|i| game.visible.get(i).copied().unwrap_or(false))
        });
        for (slot, part) in metadata.parts.iter().enumerate() {
            let expected = if Some(slot) == animated_slot
                && matches!(stage, "animation-first" | "animation-other")
            {
                Some(if stage == "animation-first" {
                    0
                } else {
                    (part.frame_count / 3).max(1)
                })
            } else {
                None
            };
            ensure!(
                game.frames.get(slot) == Some(&expected),
                "Frame differs from configured stage {stage}"
            );
        }
        let mut visits = 0usize;
        let mut instances = 0usize;
        let mut ndc_min = [f64::INFINITY; 3];
        let mut ndc_max = [f64::NEG_INFINITY; 3];
        let mut world_min = [f64::INFINITY; 3];
        let mut world_max = [f64::NEG_INFINITY; 3];
        let mut min_w = f64::INFINITY;
        let mut visible = Vec::new();
        let mut largest_animation_matrix_delta = 0.0_f32;
        for (slot, part) in metadata.parts.iter().enumerate() {
            let frame = *game.frames.get(slot).context("Missing part frame")?;
            ensure!(
                frame.is_none() || part.clip.is_some(),
                "Frame selected without an ART clip"
            );
            for index in part.instances.clone() {
                if !game.visible.get(index).copied().unwrap_or(false) {
                    continue;
                }
                ensure!(
                    part.part != ModelPart::Shadow,
                    "NoShadow body isolation contains visible shadow geometry"
                );
                let instance = metadata
                    .instances
                    .get(index)
                    .context("Bad ART instance index")?;
                let primitive = model
                    .model
                    .meshes
                    .get(instance.mesh)
                    .and_then(|m| m.primitives.get(instance.primitive))
                    .context("Bad GLB primitive")?;
                ensure!(
                    primitive.positions.len() <= MAX_AIRCRAFT_VERTEX_VISITS,
                    "Aircraft oracle position budget exceeded"
                );
                visits = visits
                    .checked_add(primitive.indices.len())
                    .context("Vertex visit overflow")?;
                ensure!(
                    visits <= MAX_AIRCRAFT_VERTEX_VISITS,
                    "Aircraft oracle indexed vertex budget exceeded ({MAX_AIRCRAFT_VERTEX_VISITS})"
                );
                if primitive.indices.is_empty() {
                    continue;
                }
                let pose = model.game_instance_pose(index, frame)?;
                if stage == "animation-other" && Some(slot) == animated_slot {
                    let first = model.game_instance_pose(index, Some(0))?;
                    for (a, b) in pose.raw_world.iter().zip(first.raw_world.iter()) {
                        largest_animation_matrix_delta =
                            largest_animation_matrix_delta.max((a - b).abs());
                    }
                }
                let local = std::array::from_fn(|c| {
                    std::array::from_fn(|r| pose.local_to_voxel[c * 4 + r])
                });
                let mount = matrices.as_ref().map(|m| {
                    let matrix = m.viewport[ModelGroundMatrices3d::slot(part.part)].to_cols_array();
                    std::array::from_fn(|c| std::array::from_fn(|r| matrix[c * 4 + r]))
                });
                for &vertex in &primitive.indices {
                    let position = primitive
                        .positions
                        .get(vertex as usize)
                        .context("Bad GLB vertex index")?;
                    let local_world = aircraft_smoke_transform(
                        local,
                        [
                            position[0] as f64,
                            position[1] as f64,
                            position[2] as f64,
                            1.,
                        ],
                    );
                    let world =
                        mount.map_or(local_world, |m| aircraft_smoke_transform(m, local_world));
                    let clip = aircraft_smoke_transform(vp, world);
                    let ndc = aircraft_smoke_clip(clip).with_context(|| format!(
                        "Aircraft {stage} instance {index} vertex {vertex} outside camera: {clip:?}"))?;
                    min_w = min_w.min(clip[3]);
                    for axis in 0..3 {
                        ndc_min[axis] = ndc_min[axis].min(ndc[axis]);
                        ndc_max[axis] = ndc_max[axis].max(ndc[axis]);
                        world_min[axis] = world_min[axis].min(world[axis]);
                        world_max[axis] = world_max[axis].max(world[axis]);
                    }
                }
                instances += 1;
                visible.push(json!({"instance":index,"part":format!("{:?}",part.part),
                    "frame":frame,"clip":part.clip,"indexed_vertex_visits":primitive.indices.len()}));
            }
        }
        ensure!(
            visits > 0 && instances > 0,
            "Aircraft oracle saw no drawn geometry"
        );
        evidence["framing"] = json!({
            "stage":stage, "no_shadow":appearance.no_shadow, "model_shadows":shadows,
            "aircraft_applied":aircraft.is_some(), "studio_uses_art_geometry_without_aircraft":studio,
            "vertex_oracle":"Indexed GLB positions -> game_instance_pose -> aircraft.viewport[part slot] -> actual camera VP; no bounds-corner containment proxy",
            "vertex_visit_limit":MAX_AIRCRAFT_VERTEX_VISITS, "instance_limit":MAX_AIRCRAFT_INSTANCES,
            "indexed_vertex_visits":visits,"visible_instances":visible,"minimum_clip_w":min_w,
            "animation_matrix_delta_from_frame_zero":largest_animation_matrix_delta,
            "animation_pose_changed":stage == "animation-other" && largest_animation_matrix_delta > 0.0001,
            "ndc_min":ndc_min,"ndc_max":ndc_max,"world_min":world_min,"world_max":world_max,
            "clip_relative_tolerance":0.00002,
            "clip_checks":"All indexed visible vertices: finite, w > 0, -w <= x,y <= w, 0 <= z <= w (relative tolerance above)",
            "capture_state":{
                "camera":{"target":view.camera.target,"yaw":view.camera.yaw,"pitch":view.camera.pitch,
                    "distance":view.camera.distance,"span_y":view.camera.span_y,"fov_y":view.camera.fov_y,
                    "projection":format!("{:?}",view.camera.projection()),"eye":view.camera.position(),
                    "auto_fit":view.auto_fit,"view_projection":vp},
                "bounds":{"current_min":current.min,"current_max":current.max,
                    "near_far_min":bounds.min,"near_far_max":bounds.max,"swept_envelope":envelope.is_some()},
                "pose":{"locomotor":format!("{:?}",appearance.locomotor),"applied":aircraft.is_some(),
                    "primary_facing":controls.pose.primary_facing,"secondary_facing":controls.pose.secondary_facing,
                    "pitch_degrees":controls.pose.pitch_degrees,"roll_degrees":controls.pose.roll_degrees,
                    "ground_slope":controls.pose.ground_slope},
                "frames":game.frames,"visibility":game.visible,"style":format!("{:?}",view.style),
                "canvas":[rect.min.x,rect.min.y,rect.max.x,rect.max.y]
            }
        });
        Ok(Some(evidence))
    }

    pub(crate) fn smoke_aircraft_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        output: &Path,
        name: &str,
    ) -> Result<Value> {
        // Stage 62 has no comparison to an old baseline. Reuse its bounded
        // crop and flat-background/foreground checks, then give it an isolated name.
        let mut evidence = self.smoke_glb_window(ctx, image, 62, output)?;
        let old = evidence["canvas_screenshot"]
            .as_str()
            .context("Missing canvas screenshot")?;
        let filename = format!("{name}-canvas.png");
        std::fs::rename(output.join(old), output.join(&filename))?;
        evidence["canvas_screenshot"] = filename.into();
        Ok(evidence)
    }

    pub(crate) fn smoke_aircraft_observe(
        &self,
        ctx: &egui::Context,
        scenes: &mut Vec<Weak<preview::scene3d::Scene3d>>,
        images: &mut Vec<Weak<DecodedImage>>,
    ) -> Result<Value> {
        self.smoke_soak_observe(ctx, scenes, images)
    }
}

// Column-major application, deliberately independent of all production bounds
// and renderer matrix-composition helpers. f64 accumulation limits oracle noise.
pub(super) fn aircraft_smoke_transform(matrix: [[f32; 4]; 4], point: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|r| (0..4).map(|c| f64::from(matrix[c][r]) * point[c]).sum())
}

pub(super) fn aircraft_smoke_clip(clip: [f64; 4]) -> Result<[f64; 3]> {
    ensure!(
        clip.iter().all(|v| v.is_finite()) && clip[3] > 0.,
        "Nonfinite/behind-eye vertex"
    );
    let [x, y, z, w] = clip;
    let tolerance = w * 0.00002;
    ensure!(
        x >= -w - tolerance
            && x <= w + tolerance
            && y >= -w - tolerance
            && y <= w + tolerance
            && z >= -tolerance
            && z <= w + tolerance,
        "Vertex outside wgpu clip volume"
    );
    Ok([x / w, y / w, z / w])
}

#[cfg(test)]
mod framing_tests {
    use super::*;

    #[test]
    fn oracle_rejects_behind_eye_xy_and_depth_outliers() {
        for clip in [
            [0., 0., 0., -1.],
            [0., 0., 0., 0.],
            [1.1, 0., 0.5, 1.],
            [0., -1.1, 0.5, 1.],
            [0., 0., -0.1, 1.],
            [0., 0., 1.1, 1.],
            [f64::NAN, 0., 0., 1.],
        ] {
            assert!(aircraft_smoke_clip(clip).is_err(), "{clip:?}");
        }
        assert_eq!(
            aircraft_smoke_clip([1., -1., 1., 1.]).unwrap(),
            [1., -1., 1.]
        );
    }

    #[test]
    fn oracle_applies_column_major_translation_before_projection() {
        let matrix = [
            [2., 0., 0., 0.],
            [0., 3., 0., 0.],
            [0., 0., 4., 0.],
            [5., 6., 7., 1.],
        ];
        assert_eq!(
            aircraft_smoke_transform(matrix, [1., 2., 3., 1.]),
            [7., 12., 19., 1.]
        );
    }
}
