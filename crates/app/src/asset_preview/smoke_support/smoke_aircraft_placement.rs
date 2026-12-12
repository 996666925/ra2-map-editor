//! Native-window acceptance for static published-map aircraft placement.
//! Uses actual indexed body and frame-zero shadow geometry, not bounds corners.
use super::aircraft_placement::AircraftPlacement;
use super::smoke_aircraft::{aircraft_smoke_clip, aircraft_smoke_transform};
use super::*;
use glam::{Mat4, Vec3};
use ra2_map_assets::preview::model3d::{ModelGroundMatrices3d, ModelPart};
use ra2_map_render::asset_preview3d::Style3d;
use ra2_map_scene::preview_camera::OrbitCamera;
use serde_json::{Value, json};

impl Browser {
    pub(super) fn smoke_placement_input(&self, stage: &str) -> Result<(AircraftPlacement, bool)> {
        let controls = self
            .aircraft_view
            .as_ref()
            .context("Missing Aircraft controls")?;
        let terrain_stage = stage.starts_with("terrain-");
        let bridge_stage = stage.starts_with("terrain-bridge-");
        ensure!(
            matches!(
                stage,
                "placement-ground"
                    | "placement-airborne"
                    | "placement-studio"
                    | "placement-return"
                    | "terrain-flat"
                    | "terrain-ramp"
                    | "terrain-ramp-high"
                    | "terrain-low-ground"
                    | "terrain-low-airborne"
                    | "terrain-end-negative"
                    | "terrain-end-positive"
                    | "terrain-bridge-under"
                    | "terrain-bridge-below"
                    | "terrain-bridge-at"
                    | "terrain-bridge-above"
                    | "terrain-bridge-over"
                    | "terrain-bridge-airborne"
                    | "terrain-bridge-studio"
            ),
            "Unknown placement stage {stage}"
        );
        let owner = self
            .aircraft_map_records(&controls.id)
            .into_iter()
            .find_map(|(owner, _)| {
                if !terrain_stage {
                    return Some(owner);
                }
                let (terrain, record) = self.aircraft_map_record(owner)?;
                let at = record.cell()?;
                let cell = terrain.cell(at[0], at[1])?;
                let high = cell.bridge_facts.raw_flags & 0x100 != 0;
                let accept = if stage.starts_with("terrain-low-") {
                    !high
                        && cell.bridge_layer.as_ref().is_some_and(|layer| {
                            layer.direction
                                == vera20k_core::map::resolved_terrain::BridgeDirection::Low
                        })
                } else if stage.starts_with("terrain-end-") {
                    let present = |forward: bool| {
                        let axis = if cell.bridge_facts.raw_flags & 0x800 != 0 {
                            1
                        } else {
                            0
                        };
                        let mut n = at;
                        let Some(value) = (if forward {
                            n[axis].checked_add(1)
                        } else {
                            n[axis].checked_sub(1)
                        }) else {
                            return false;
                        };
                        n[axis] = value;
                        terrain
                            .cell(n[0], n[1])
                            .is_some_and(|c| c.bridge_facts.raw_flags & 0x100 != 0)
                    };
                    high && present(false) == (stage == "terrain-end-positive")
                        && present(true) == (stage == "terrain-end-negative")
                } else if bridge_stage {
                    // Filter the entire threshold-test domain before choosing
                    // a record; a low/invalid first candidate must not mask a
                    // later suitable bridge. All bridge stages use this rule.
                    let xy = [
                        i32::from(cell.rx) * 256 + 128,
                        i32::from(cell.ry) * 256 + 128,
                    ];
                    let ground = ra2_map_voxel::aircraft_shadow::static_aircraft_surface(
                        terrain, xy, false,
                    )?;
                    let deck =
                        ra2_map_voxel::aircraft_shadow::static_aircraft_surface(terrain, xy, true)?;
                    deck.checked_sub(ground)
                        .filter(|lift| *lift > 1 && *lift < 8192)?;
                    let index = terrain.native_fixed_cell_index(cell.rx as i16, cell.ry as i16)?;
                    ra2_map_voxel::sim::movement::ground_pose::corrected_deck_z(
                        terrain,
                        ra2_map_voxel::map::cell_index::NativeCellIdentity::Real(index),
                    )?;
                    let delta = if cell.bridge_facts.raw_flags & 0x800 != 0 {
                        [0, -1]
                    } else {
                        [-1, 0]
                    };
                    let nx = i32::from(cell.rx) + delta[0];
                    let ny = i32::from(cell.ry) + delta[1];
                    nx >= 0
                        && ny >= 0
                        && high
                        && terrain
                            .cell(nx as u16, ny as u16)
                            .is_some_and(|neighbor| neighbor.bridge_facts.raw_flags & 0x100 != 0)
                } else {
                    !high
                        && match stage {
                            "terrain-flat" => cell.slope_type == 0,
                            "terrain-ramp" => (1..=4).contains(&cell.slope_type),
                            "terrain-ramp-high" => (17..=20).contains(&cell.slope_type),
                            _ => false,
                        }
                };
                accept.then_some(owner)
            })
            .with_context(|| format!("No actual published Aircraft record meets stage {stage}"))?;
        let on_bridge = matches!(
            stage,
            "terrain-bridge-over" | "terrain-bridge-airborne" | "terrain-bridge-studio"
        );
        let height = if matches!(
            stage,
            "terrain-bridge-below" | "terrain-bridge-at" | "terrain-bridge-above"
        ) {
            let (terrain, record) = self
                .aircraft_map_record(owner)
                .context("Missing stage record")?;
            let at = record.cell().context("Missing stage cell")?;
            let xy = [i32::from(at[0]) * 256 + 128, i32::from(at[1]) * 256 + 128];
            let ground =
                ra2_map_voxel::aircraft_shadow::static_aircraft_surface(terrain, xy, false)
                    .context("Missing ground")?;
            let deck = ra2_map_voxel::aircraft_shadow::static_aircraft_surface(terrain, xy, true)
                .context("Missing deck")?;
            let lift = deck
                .checked_sub(ground)
                .filter(|n| *n > 1 && *n < 8192)
                .context("Need a distinct retained high bridge deck")?;
            lift + match stage {
                "terrain-bridge-below" => -1,
                "terrain-bridge-at" => 0,
                _ => 1,
            }
        } else if stage == "terrain-low-ground" {
            0
        } else if stage.starts_with("terrain-end-") || stage == "terrain-low-airborne" {
            512
        } else if matches!(
            stage,
            "placement-ground" | "terrain-bridge-under" | "terrain-bridge-over"
        ) {
            0
        } else if terrain_stage && !bridge_stage {
            128
        } else {
            512
        };
        Ok((
            AircraftPlacement {
                owner,
                height,
                on_bridge,
            },
            matches!(stage, "placement-studio" | "terrain-bridge-studio"),
        ))
    }

    pub(super) fn smoke_aircraft_placement_configure(&mut self, stage: &str) -> Result<bool> {
        let (placement, studio) = self.smoke_placement_input(stage)?;
        let aircraft = self
            .aircraft_view
            .as_mut()
            .context("Missing Aircraft controls")?;
        aircraft.pose = Default::default();
        aircraft.placement = Some(placement);
        let view = self.view3d.as_mut().context("Missing GLB view")?;
        let game = view.game.as_mut().context("Missing ART instances")?;
        ensure!(game.active, "Placement requires active ART");
        game.ground_enabled = false;
        game.frames.fill(None);
        view.style = if studio {
            Style3d::Studio
        } else {
            Style3d::Game
        };
        view.grid = false;
        view.axes = false;
        view.background = [0.25, 0.27, 0.30, 1.];
        view.camera = OrbitCamera::default();
        view.aircraft_game_camera();
        view.reset_model_fit();
        self.playing = false;
        Ok(true)
    }

    /// Shared physical-placement checks for both GLB and native VXL captures.
    /// GPU/page success alone cannot prove that a stage used the intended map.
    pub(super) fn smoke_placement_evidence(
        &self,
        evidence: &mut Value,
        stage: &str,
    ) -> Result<(
        super::aircraft_placement::PlacementSample,
        AircraftPlacement,
        bool,
    )> {
        let sample = self
            .aircraft_placement_sample()
            .context("Missing map placement")??;
        let controls = self
            .aircraft_view
            .as_ref()
            .context("Missing aircraft controls")?;
        let placement = controls.placement.context("Missing placement selection")?;
        let (expected, studio) = self.smoke_placement_input(stage)?;
        ensure!(
            placement == expected,
            "Unexpected map record/height/bridge input"
        );
        if stage.starts_with("terrain-") {
            ensure!(
                sample.xyz[2] == sample.surface_z + placement.height,
                "Body Z is not relative to the selected physical surface"
            );
            match stage {
                "terrain-flat" => ensure!(
                    sample.terrain_slope == 0 && !sample.bridge_available,
                    "Flat terrain stage is not flat ground"
                ),
                "terrain-ramp" => ensure!(
                    (1..=4).contains(&sample.terrain_slope) && !sample.bridge_available,
                    "Ramp stage did not load a genuine ordinary TMP slope"
                ),
                "terrain-ramp-high" => ensure!(
                    (17..=20).contains(&sample.terrain_slope) && !sample.bridge_available,
                    "High ramp stage did not load a genuine TMP slope17..20"
                ),
                "terrain-low-ground" | "terrain-low-airborne" => {
                    ensure!(
                        !sample.bridge_available
                            && sample.deck_z.is_none()
                            && sample.shadow_z == Some(sample.ground_z),
                        "Low bridge must not acquire a structural high deck"
                    );
                }
                "terrain-end-negative" => {
                    ensure!(
                        sample.bridge_available && sample.shadow_z == Some(sample.ground_z),
                        "Missing negative span neighbor must keep off-bridge Fly shadow on ground"
                    );
                }
                "terrain-end-positive" => {
                    ensure!(
                        sample.bridge_available && sample.shadow_z == sample.deck_z,
                        "Positive end retains its negative span neighbor and deck shadow"
                    );
                }
                "terrain-bridge-under" | "terrain-bridge-below" => {
                    ensure!(
                        sample.shadow_z == Some(sample.ground_z),
                        "Below-deck aircraft shadow must remain on actual ground"
                    );
                }
                _ => {
                    ensure!(
                        sample.bridge_available && sample.shadow_z == sample.deck_z,
                        "Above/on-deck aircraft must use retained bridge shadow reference"
                    );
                    ensure!(
                        sample.slope == 0,
                        "Fixed deck must clear only the shadow slope"
                    );
                }
            }
        }
        let appearance = self
            .current_objects()
            .and_then(|o| o.catalog.aircraft_appearance(&controls.id))
            .context("Missing Aircraft appearance")?;
        ensure!(
            self.native3d.enabled || !appearance.no_shadow,
            "GLB placement requires shadow-enabled Aircraft"
        );
        evidence["rules_no_shadow"] = json!(appearance.no_shadow);
        if stage.starts_with("terrain-") {
            let (terrain, record) = self
                .aircraft_map_record(placement.owner)
                .context("Missing captured record")?;
            let at = record.cell().context("Missing captured cell")?;
            let cell = terrain
                .cell(at[0], at[1])
                .context("Missing captured terrain")?;
            let delta = if cell.bridge_facts.raw_flags & 0x800 != 0 {
                [0i32, -1]
            } else {
                [-1, 0]
            };
            let nx = i32::from(cell.rx) + delta[0];
            let ny = i32::from(cell.ry) + delta[1];
            let neighbor_flags = if nx >= 0 && ny >= 0 {
                terrain
                    .cell(nx as u16, ny as u16)
                    .map(|n| n.bridge_facts.raw_flags)
            } else {
                None
            };
            evidence["terrain"] = json!({"record_cell":at,"stored_cell":[cell.rx,cell.ry],
                "raw_flags":cell.bridge_facts.raw_flags,"native_anchor":cell.bridge_facts.native_anchor,
                "fixed_deck_level":cell.bridge_facts.fixed_deck_level,"level":cell.level,
                "ground_slope":cell.slope_type,"neighbor_flags":neighbor_flags,
                "low_bridge_layer":cell.bridge_layer.as_ref().is_some_and(|layer| layer.direction == vera20k_core::map::resolved_terrain::BridgeDirection::Low),
                "low_bridge_tube":cell.is_low_bridge_tube_cell() && terrain.tube_at_cell(at[0],at[1]).is_some(),
                "ground_z":sample.ground_z,"deck_z":sample.deck_z,"surface_z":sample.surface_z,
                "body_z":sample.xyz[2],"shadow_z":sample.shadow_z,
                "reference_scope":"Actual published terrain, not a fabricated decoded grid; static test inputs only"});
        }
        Ok((sample, placement, studio))
    }

    pub(super) fn smoke_aircraft_placement_probe(
        &self,
        selected: &Value,
        stage: &str,
    ) -> Result<Option<Value>> {
        let Some(mut evidence) = self.smoke_aircraft_probe(selected)? else {
            return Ok(None);
        };
        let (sample, placement, studio) = self.smoke_placement_evidence(&mut evidence, stage)?;
        let (aircraft, shadows) = self.aircraft_frame_state();
        ensure!(
            aircraft.is_none() == studio && shadows,
            "Placement pose/shadow admission differs from stage"
        );
        let view = self.view3d.as_ref().context("Missing GLB view")?;
        ensure!(
            view.style
                == if studio {
                    Style3d::Studio
                } else {
                    Style3d::Game
                },
            "Unexpected style"
        );
        ensure!(
            !view.grid && !view.axes && !self.playing,
            "Unstable capture"
        );
        let game = view.active_game().context("Inactive ART instances")?;
        ensure!(
            !game.ground_enabled && game.frames.iter().all(Option::is_none),
            "Unexpected ground mount or animation"
        );
        let model = view.scene.model.as_ref().context("Missing GLB payload")?;
        let metadata = model.game.as_ref().context("Missing ART metadata")?;
        ensure!(metadata.instances.len() <= 4096, "Instance budget exceeded");
        let current = view
            .frame_bounds_with_aircraft(aircraft, shadows)
            .context("No frame bounds")?;
        let envelope = view.animation_bounds(aircraft, shadows);
        let bounds = envelope.unwrap_or(current);
        let rect = self.canvas_rect.context("Missing canvas")?;
        let vp = view.camera.matrix(
            (rect.width() / rect.height().max(1.)).clamp(0.01, 100.),
            bounds,
        );
        let matrices = aircraft.map(|p| p.matrices()).transpose()?;
        let mut visits = 0usize;
        let mut shadow_visits = 0usize;
        let mut shadow_area_points2 = 0.0f64;
        let mut triangle = [[0.; 3]; 3];
        let mut min_w = f64::INFINITY;
        let mut ndc_min = [f64::INFINITY; 3];
        let mut ndc_max = [f64::NEG_INFINITY; 3];
        let mut check =
            |matrix: Mat4, positions: &[[f32; 3]], indices: &[u32], shadow: bool| -> Result<()> {
                visits = visits
                    .checked_add(indices.len())
                    .context("Visit overflow")?;
                ensure!(
                    visits <= 1_000_000 && positions.len() <= 1_000_000,
                    "Vertex budget exceeded"
                );
                if shadow {
                    shadow_visits += indices.len();
                }
                for (visit, &index) in indices.iter().enumerate() {
                    let position = positions.get(index as usize).context("Bad vertex index")?;
                    let world = aircraft_smoke_transform(
                        matrix.to_cols_array_2d(),
                        [
                            position[0] as f64,
                            position[1] as f64,
                            position[2] as f64,
                            1.,
                        ],
                    );
                    let clip = aircraft_smoke_transform(vp, world);
                    let ndc = aircraft_smoke_clip(clip).with_context(|| {
                        format!(
                            "{stage}: {} vertex {index} outside camera: {clip:?}",
                            if shadow { "shadow" } else { "body" }
                        )
                    })?;
                    if shadow {
                        triangle[visit % 3] = ndc;
                        if visit % 3 == 2 {
                            let a = [
                                triangle[1][0] - triangle[0][0],
                                triangle[1][1] - triangle[0][1],
                            ];
                            let b = [
                                triangle[2][0] - triangle[0][0],
                                triangle[2][1] - triangle[0][1],
                            ];
                            shadow_area_points2 += (a[0] * b[1] - a[1] * b[0]).abs()
                                * f64::from(rect.width() * rect.height())
                                / 8.;
                        }
                    }
                    min_w = min_w.min(clip[3]);
                    for axis in 0..3 {
                        ndc_min[axis] = ndc_min[axis].min(ndc[axis]);
                        ndc_max[axis] = ndc_max[axis].max(ndc[axis]);
                    }
                }
                Ok(())
            };
        for (i, instance) in metadata.instances.iter().enumerate() {
            let slot = metadata
                .parts
                .iter()
                .position(|p| p.part == instance.part)
                .context("Missing part slot")?;
            let part = &metadata.parts[slot];
            if part.part == ModelPart::Shadow || !game.visible.get(i).copied().unwrap_or(false) {
                continue;
            }
            let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
            let local = Mat4::from_cols_array(
                &model
                    .game_instance_pose(i, game.frames[slot])?
                    .local_to_voxel,
            );
            let matrix = matrices.as_ref().map_or(local, |m| {
                m.viewport[ModelGroundMatrices3d::slot(part.part)] * local
            });
            check(matrix, &primitive.positions, &primitive.indices, false)?;
        }
        if shadows && !studio {
            let source = if metadata.parts.iter().any(|p| p.part == ModelPart::Shadow) {
                ModelPart::Shadow
            } else {
                ModelPart::Body
            };
            let mut sources = Vec::new();
            let mut bottom = f32::INFINITY;
            for (i, instance) in metadata.instances.iter().enumerate() {
                if instance.part != source {
                    continue;
                }
                let primitive = &model.model.meshes[instance.mesh].primitives[instance.primitive];
                if primitive.indices.is_empty() {
                    continue;
                }
                let local = model.game_instance_pose(i, Some(0))?.local_to_voxel;
                let matrix = Mat4::from_cols_array(&local);
                let mut lo = Vec3::splat(f32::INFINITY);
                let mut hi = Vec3::splat(f32::NEG_INFINITY);
                for position in &primitive.positions {
                    lo = lo.min(Vec3::from_array(*position));
                    hi = hi.max(Vec3::from_array(*position));
                }
                // The renderer obtains the native bottom from its drawable
                // local AABB, before the frame-zero instance transform.
                for x in [lo.x, hi.x] {
                    for y in [lo.y, hi.y] {
                        for z in [lo.z, hi.z] {
                            bottom = bottom.min(matrix.transform_point3(Vec3::new(x, y, z)).z);
                        }
                    }
                }
                sources.push((local, primitive));
            }
            ensure!(
                bottom.is_finite() && !sources.is_empty(),
                "No drawable shadow source"
            );
            let mut pose = aircraft.context("No Aircraft shadow pose")?;
            pose.shadow_bottom = bottom;
            let matrices = pose.matrices()?;
            for (local, primitive) in sources {
                check(
                    matrices.shadow_model_matrix(local),
                    &primitive.positions,
                    &primitive.indices,
                    true,
                )?;
            }
        }
        ensure!(
            visits > 0 && (studio || shadow_visits > 0),
            "No actual body/shadow vertices checked"
        );
        ensure!(
            studio || shadow_area_points2 > 16.,
            "Placement shadow degenerates to a sub-16-point triangle-area sum ({shadow_area_points2}); containment alone is not visual acceptance"
        );
        evidence["framing"] = json!({
            "stage":stage, "model_shadows":shadows && !studio, "shadow_permitted":shadows, "aircraft_applied":aircraft.is_some(),
            "indexed_vertex_visits":visits, "shadow_vertex_visits":shadow_visits, "shadow_triangle_area_points2":shadow_area_points2,
            "minimum_clip_w":min_w, "ndc_min":ndc_min, "ndc_max":ndc_max,
            "vertex_oracle":"All indexed visible body and frame-zero Shadow-or-Body vertices; actual production camera; finite/w/XY/depth clipping checks",
            "scope":"Published static map position/facing/terrain with explicit synthetic height; not live World or complete shadow admission parity",
            "capture_state": {
                "camera":{"target":view.camera.target,"yaw":view.camera.yaw,"pitch":view.camera.pitch,"distance":view.camera.distance,"span_y":view.camera.span_y,"fov_y":view.camera.fov_y,"projection":format!("{:?}",view.camera.projection()),"view_projection":vp},
                "bounds":{"current_min":current.min,"current_max":current.max,"near_far_min":bounds.min,"near_far_max":bounds.max},
                "placement":{"owner":placement.owner,"height":placement.height,"on_bridge":placement.on_bridge,"xyz":sample.xyz,"facing":sample.facing,"slope":sample.slope,
                    "ground_z":sample.ground_z,"deck_z":sample.deck_z,"surface_z":sample.surface_z,
                    "shadow_z":sample.shadow_z,"terrain_slope":sample.terrain_slope,"body_anchor":sample.body_anchor,"shadow_anchor":sample.shadow_anchor,"relative_anchor":sample.relative_anchor},
                "pose":aircraft.map(|p| json!({"ground_anchor":p.ground_anchor,"ground_slope":p.ground_slope})),
                "frames":game.frames,"visible":game.visible,"style":format!("{:?}",view.style),
                "canvas":[rect.min.x,rect.min.y,rect.max.x,rect.max.y]
            }
        });
        Ok(Some(evidence))
    }
}
