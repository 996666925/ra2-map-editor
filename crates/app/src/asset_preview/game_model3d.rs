//! ART declaration inspection in a separate visibility and frame index space.
use super::{view3d::View3d, *};
use ra2_map_assets::preview::{
    model3d::{
        GameModelMetadata3d, GameModelSelection3d, ModelAircraftPose3d, ModelGroundMatrices3d,
        ModelGroundPose3d, ModelGroundSlope3d, ModelPart, ModelScene3d,
    },
    scene3d::Scene3d,
};
use ra2_map_render::asset_preview3d::Style3d;
use ra2_map_scene::preview_camera::Bounds3;
use std::collections::HashMap;

pub(super) struct GameView3d {
    pub active: bool,
    pub frames: Vec<Option<u32>>,
    pub visible: Vec<bool>,
    pub ground_enabled: bool,
    pub ground_pose: ModelGroundPose3d,
    local_bounds: Vec<Option<Bounds3>>,
}

impl GameView3d {
    pub fn new(model: &ModelScene3d) -> Option<Self> {
        let game = model.game.as_ref()?;
        // Build each referenced primitive's local box once, including geometry
        // that is absent from the raw default scene. No vertex visits on paint.
        let mut primitives = HashMap::new();
        let local_bounds = game
            .instances
            .iter()
            .map(|instance| {
                *primitives
                    .entry((instance.mesh, instance.primitive))
                    .or_insert_with(|| {
                        let primitive = model
                            .model
                            .meshes
                            .get(instance.mesh)?
                            .primitives
                            .get(instance.primitive)?;
                        if primitive.indices.is_empty() {
                            return None;
                        }
                        let positions = &primitive.positions;
                        let first = *positions.first()?;
                        let (mut min, mut max) = (first, first);
                        for position in positions {
                            for axis in 0..3 {
                                min[axis] = min[axis].min(position[axis]);
                                max[axis] = max[axis].max(position[axis]);
                            }
                        }
                        Bounds3::new(min, max)
                    })
            })
            .collect();
        Some(Self {
            active: true,
            ground_enabled: false,
            ground_pose: ModelGroundPose3d::default(),
            frames: vec![None; game.parts.len()],
            visible: game
                .instances
                .iter()
                .map(|instance| instance.part != ModelPart::Shadow)
                .collect(),
            local_bounds,
        })
    }
}

fn slope_ui(ui: &mut egui::Ui, slope: &mut ModelGroundSlope3d) {
    use ModelGroundSlope3d::{Stable, Transition};
    let (mut to, mut from, mut phase) = match *slope {
        Stable(id) => (id, id, 3),
        Transition { from, to, tick } => (to, from, tick),
    };
    ui.horizontal_wrapped(|ui| {
        let target_label = ui.label(tr!(model.target_slope_id));
        ui.add(egui::DragValue::new(&mut to).range(0..=16))
            .labelled_by(target_label.id)
            .on_hover_text(tr!(model.value_0_flat_ground_ids_1_16));
        let phase_label = |phase| {
            if phase == 3 {
                tr!(model.settled).to_string()
            } else {
                format!("{phase}/3")
            }
        };
        let phase_label_widget = ui.label(tr!(model.slope_phase));
        egui::ComboBox::from_id_salt("game-ground-slope-phase")
            .width(72.)
            .selected_text(phase_label(phase))
            .show_ui(ui, |ui| {
                for sample in 0..=3 {
                    if ui
                        .selectable_value(&mut phase, sample, phase_label(sample))
                        .clicked()
                        && sample < 3
                        && from == to
                    {
                        from = u8::from(to == 0);
                    }
                }
            })
            .response
            .labelled_by(phase_label_widget.id)
            .on_hover_text(tr!(model.inspect_three_simulation_ticks_drive_ship));
        if phase < 3 {
            let from_label = ui.label(tr!(model.starting_slope_id));
            ui.add(egui::DragValue::new(&mut from).range(0..=16))
                .labelled_by(from_label.id);
        }
    });
    *slope = if phase == 3 {
        Stable(to)
    } else {
        Transition {
            from,
            to,
            tick: phase,
        }
    };
}

// Resolve the same external transform priority as the renderer: a valid
// Aircraft context replaces (never composes with) the ordinary ground mount.
// Store just the matrices used for framing; do not retain derived pose state
// across resource, style, Catalog or animation changes.
struct GameMount3d(Option<[[f32; 16]; 3]>);

impl GameMount3d {
    fn new(
        state: &GameView3d,
        game: &GameModelMetadata3d,
        aircraft: Option<ModelAircraftPose3d>,
    ) -> Option<Self> {
        let viewport = if let Some(aircraft) = aircraft {
            // An invalid explicit pose is not permission to fit the unrelated
            // ground/rest pose. Fail closed, just like renderer admission.
            Some(aircraft.matrices().ok()?.viewport)
        } else if state.ground_enabled {
            Some(
                state
                    .ground_pose
                    .matrices(game.turret_offset, game.tilt_half_sizes)
                    .ok()?
                    .viewport,
            )
        } else {
            None
        };
        Some(Self(
            viewport.map(|matrices| matrices.map(|m| m.to_cols_array())),
        ))
    }

    fn mount(&self, part: ModelPart, local_to_voxel: [f32; 16]) -> [f32; 16] {
        self.0.as_ref().map_or(local_to_voxel, |matrices| {
            vera20k_core::assets::model_file::mul_matrix(
                &matrices[ModelGroundMatrices3d::slot(part)],
                &local_to_voxel,
            )
        })
    }
}

impl View3d {
    pub(super) fn active_game(&self) -> Option<&GameView3d> {
        self.game.as_ref().filter(|state| state.active)
    }

    pub(super) fn game_bounds(&self) -> Option<Bounds3> {
        self.game_bounds_with_aircraft(None)
    }

    pub(super) fn game_bounds_with_aircraft(
        &self,
        aircraft: Option<ModelAircraftPose3d>,
    ) -> Option<Bounds3> {
        let state = self.active_game()?;
        let model = self.scene.model.as_ref()?;
        let game = model.game.as_ref()?;
        let mount = GameMount3d::new(state, game, aircraft)?;
        let mut bounds: Option<Bounds3> = None;
        for (slot, part) in game.parts.iter().enumerate() {
            for index in part.instances.clone() {
                if !state.visible.get(index).copied().unwrap_or(false) {
                    continue;
                }
                let Some(local) = state.local_bounds.get(index).copied().flatten() else {
                    continue;
                };
                let pose = model.game_instance_pose(index, state.frames[slot]).ok()?;
                let matrix = mount.mount(part.part, pose.local_to_voxel);
                let world = local.transformed(columns(matrix))?;
                bounds = Some(match bounds {
                    Some(old) => old.union(world)?,
                    None => world,
                });
            }
        }
        bounds
    }

    pub(super) fn game_fit_envelope(&self) -> Option<Bounds3> {
        self.game_fit_envelope_with_aircraft(None)
    }

    pub(super) fn game_fit_envelope_with_aircraft(
        &self,
        aircraft: Option<ModelAircraftPose3d>,
    ) -> Option<Bounds3> {
        let state = self.active_game()?;
        let model = self.scene.model.as_ref()?;
        let game = model.game.as_ref()?;
        let mount = GameMount3d::new(state, game, aircraft)?;
        let mut combined: Option<Bounds3> = None;
        for (slot, part) in game.parts.iter().enumerate() {
            for index in part.instances.clone() {
                if !state.visible.get(index).copied().unwrap_or(false) {
                    continue;
                }
                let Some(local) = state.local_bounds.get(index).copied().flatten() else {
                    continue;
                };
                let animated = part.clip.is_some() && state.frames.get(slot)?.is_some();
                let bounds = if animated {
                    // This bound is already in RAW world coordinates and includes
                    // all ancestors. Apply ModelSize/axis + external mount exactly
                    // once; never multiply the rest node matrix a second time.
                    let raw = game.instances.get(index)?.animation_bounds?;
                    let matrix = mount.mount(part.part, game.gltf_to_voxels);
                    Bounds3::new(raw.min, raw.max)?.transformed(columns(matrix))?
                } else {
                    // None is literal rest, not frame zero. A different part may
                    // be playing while this visible instance remains at rest.
                    let pose = model.game_instance_pose(index, state.frames[slot]).ok()?;
                    let matrix = mount.mount(part.part, pose.local_to_voxel);
                    local.transformed(columns(matrix))?
                };
                combined = Some(match combined {
                    Some(previous) => previous.union(bounds)?,
                    None => bounds,
                });
            }
        }
        combined
    }

    /// Shadow is an independent frame-zero source. Visibility toggles of the
    /// body do not select a different source, matching the renderer's contract.
    pub(super) fn game_aircraft_shadow_bounds(
        &self,
        mut aircraft: ModelAircraftPose3d,
    ) -> Result<Option<Bounds3>> {
        let state = self.active_game().context(tr!(model.missing_art_view))?;
        let model = self
            .scene
            .model
            .as_ref()
            .context(tr!(model.missing_model))?;
        let game = model
            .game
            .as_ref()
            .context(tr!(model.missing_art_metadata))?;
        let source_part = if game.parts.iter().any(|part| part.part == ModelPart::Shadow) {
            ModelPart::Shadow
        } else {
            ModelPart::Body
        };
        let part = game
            .parts
            .iter()
            .find(|part| part.part == source_part)
            .context(tr!(model.missing_shadow_source_part))?;
        let mut sources = Vec::new();
        let mut bottom = f32::INFINITY;
        for index in part.instances.clone() {
            let Some(local) = state.local_bounds.get(index).copied().flatten() else {
                continue;
            };
            let pose = model.game_instance_pose(index, Some(0))?;
            let voxel = local
                .transformed(columns(pose.local_to_voxel))
                .context(tr!(model.invalid_shadow_source_bounds))?;
            bottom = bottom.min(voxel.min[2]);
            sources.push((local, pose.local_to_voxel));
        }
        if sources.is_empty() {
            return Ok(None);
        }
        aircraft.shadow_bottom = bottom;
        let matrices = aircraft.matrices()?;
        let mut combined: Option<Bounds3> = None;
        for (local, matrix) in sources {
            let world = local
                .transformed(matrices.shadow_model_matrix(matrix).to_cols_array_2d())
                .context(tr!(model.invalid_projected_shadow_bounds))?;
            combined = Some(match combined {
                Some(previous) => previous
                    .union(world)
                    .context(tr!(model.invalid_combined_shadow_bounds))?,
                None => world,
            });
        }
        Ok(combined)
    }

    pub(super) fn model_has_swept_bounds(&self) -> bool {
        self.scene.model.as_ref().is_some_and(|_| {
            if self.active_game().is_some() {
                // The aggregate may be present even if a visible animated
                // instance has no envelope. Fail closed and retain once-fit
                // playback rather than fitting an incomplete/rest-only box.
                self.game_fit_envelope().is_some()
            } else {
                self.model_animation_bounds().is_some()
            }
        })
    }

    pub(super) fn game_can_play(&self) -> bool {
        let Some((state, game)) = self.active_game().zip(
            self.scene
                .model
                .as_ref()
                .and_then(|model| model.game.as_ref()),
        ) else {
            return false;
        };
        state
            .frames
            .iter()
            .zip(&game.parts)
            .any(|(frame, part)| frame.is_some() && part.clip.is_some() && part.frame_count > 1)
    }

    pub(super) fn game_advance(&mut self, steps: u32) {
        let Some((state, game)) = self.game.as_mut().filter(|state| state.active).zip(
            self.scene
                .model
                .as_ref()
                .and_then(|model| model.game.as_ref()),
        ) else {
            return;
        };
        for (frame, part) in state.frames.iter_mut().zip(&game.parts) {
            if part.clip.is_some()
                && part.frame_count > 1
                && let Some(index) = frame
            {
                *index =
                    ((u64::from(*index) + u64::from(steps)) % u64::from(part.frame_count)) as u32;
            }
        }
    }

    pub(super) fn game_timeline(
        &mut self,
        ui: &mut egui::Ui,
        playing: &mut bool,
        fps: &mut f32,
        presented: &mut Instant,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.strong(tr!(model.art_declaration_inspection));
            if ui
                .add_enabled(
                    self.game_can_play(),
                    egui::Button::new(if *playing {
                        tr!(common.pause)
                    } else {
                        tr!(common.play)
                    }),
                )
                .on_disabled_hover_text(tr!(model.switch_least_one_animated_part_rest))
                .clicked()
            {
                *playing = !*playing;
                *presented = Instant::now();
                if *playing && !self.model_has_swept_bounds() {
                    self.auto_fit = false;
                }
            }
            ui.add(egui::DragValue::new(fps).range(1. ..=30.).suffix(" fps"))
                .on_hover_text(tr!(model.preview_playback_rate_stepping_through_each));
        });
    }

    pub(super) fn game_ground_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let Some((state, game)) = self
            .game
            .as_mut()
            .zip(self.scene.model.as_ref().and_then(|m| m.game.as_ref()))
        else {
            return false;
        };
        let old = (state.ground_enabled, state.ground_pose);
        // The inspector can call this from a horizontal_wrapped parent. Give
        // the whole group its own vertical layout, not just each slider's
        // internal horizontal row.
        ui.vertical(|ui| {
            crate::ui_theme::check(ui, &mut state.ground_enabled, tr!(model.ground_unit_pose))
                .on_hover_text(tr!(model.mounts_art_parts_using_engine_s));
            if state.ground_enabled {
                let pose = &mut state.ground_pose;
                slope_ui(ui, &mut pose.slope);
                let has_barrel = game
                    .parts
                    .iter()
                    .any(|part| matches!(part.part, ModelPart::Barrel(_)));
                let has_turret = has_barrel
                    || game
                        .parts
                        .iter()
                        .any(|part| matches!(part.part, ModelPart::Turret(_)));
                ui.scope(|ui| {
                    // Slider labels do not wrap. Budget the translated label
                    // and a fixed-width number field before allocating the
                    // track, so neither long English labels nor changing
                    // digit/sign counts move or clip the following controls.
                    let font = egui::TextStyle::Body.resolve(ui.style());
                    let label_width = [
                        tr!(model.body_facing),
                        tr!(model.turret_facing),
                        tr!(model.barrel_pitch_step),
                    ]
                    .into_iter()
                    .map(|label| {
                        ui.painter()
                            .layout_no_wrap(
                                label.to_owned(),
                                font.clone(),
                                ui.visuals().text_color(),
                            )
                            .size()
                            .x
                    })
                    .fold(0.0_f32, f32::max);
                    let number_width = ui
                        .painter()
                        .layout_no_wrap(
                            "255".into(),
                            egui::TextStyle::Monospace.resolve(ui.style()),
                            ui.visuals().text_color(),
                        )
                        .size()
                        .x
                        + 2.0 * ui.spacing().button_padding.x;
                    let number_width = number_width.ceil().max(48.0);
                    let track_width = (ui.available_width()
                        - label_width
                        - number_width
                        - 2.0 * ui.spacing().item_spacing.x
                        - 4.0)
                        .clamp(24.0, ui.spacing().slider_width);
                    ui.spacing_mut().slider_width = track_width;
                    ui.spacing_mut().interact_size.x = number_width;
                    ui.add(
                        egui::Slider::new(&mut pose.body_facing, 0..=255)
                            .text(tr!(model.body_facing)),
                    );
                    if has_turret {
                        ui.add(
                            egui::Slider::new(&mut pose.turret_facing, 0..=255)
                                .text(tr!(model.turret_facing)),
                        );
                        if game.turret_offset[1..] != [0, 0] {
                            crate::ui_theme::check(
                                ui,
                                &mut pose.three_axis_offset,
                                tr!(model.use_three_axis_turret_offset),
                            );
                        }
                    }
                    if has_barrel {
                        ui.add(
                            egui::Slider::new(&mut pose.barrel_pitch, -8..=8)
                                .text(tr!(model.barrel_pitch_step)),
                        );
                    }
                });
            }
        });
        old != (state.ground_enabled, state.ground_pose)
    }

    pub(super) fn game_parts_ui(&mut self, ui: &mut egui::Ui) -> bool {
        let Some((state, model)) = self
            .game
            .as_mut()
            .filter(|state| state.active)
            .zip(self.scene.model.as_ref())
        else {
            return false;
        };
        let Some(game) = &model.game else {
            return false;
        };
        let mut seek = false;
        for (slot, part) in game.parts.iter().enumerate() {
            ui.push_id(slot, |ui| {
                ui.strong(part_name(part.part));
                if part.part == ModelPart::Shadow {
                    ui.small(tr!(model.shadow_node_toggle_controls_visible_mesh));
                }
                let frame = &mut state.frames[slot];
                let mut rest = frame.is_none();
                let clip = part
                    .clip
                    .and_then(|index| model.model.animations.get(index));
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            clip.is_some(),
                            egui::Checkbox::new(&mut rest, tr!(model.rest_pose)),
                        )
                        .changed()
                    {
                        *frame = (!rest).then_some(0);
                        seek = true;
                    }
                    if let Some(clip) = clip {
                        let count = part.frame_count.max(1);
                        let mut index = frame.unwrap_or(0);
                        let response = ui.add_enabled(
                            !rest,
                            egui::DragValue::new(&mut index)
                                .range(0..=count - 1)
                                .prefix(format!("{} ", tr!(common.frame))),
                        );
                        if response.changed() && !rest {
                            *frame = Some(index);
                            seek = true;
                        }
                        if let Some(index) = *frame {
                            ui.small(format!("/ {} · {:.3} s", count - 1, clip.frame_time(index)));
                        } else {
                            ui.small(tr!(model.count_actual_frames, count = count));
                        }
                    }
                });
                for index in part.instances.clone() {
                    let instance = &game.instances[index];
                    let primitive =
                        &model.model.meshes[instance.mesh].primitives[instance.primitive];
                    let name = model.model.nodes[instance.node]
                        .name
                        .as_deref()
                        .unwrap_or_else(|| tr!(model.unnamed_node));
                    crate::ui_theme::check(
                        ui,
                        &mut state.visible[index],
                        tr!(
                            model.name_node_primitive_vertices_vertices,
                            name = name,
                            node = instance.node,
                            primitive = instance.primitive,
                            vertices = primitive.positions.len(),
                            triangles = primitive.indices.len() / 3,
                        ),
                    );
                }
            });
        }
        seek
    }
}

fn columns(matrix: [f32; 16]) -> [[f32; 4]; 4] {
    std::array::from_fn(|col| std::array::from_fn(|row| matrix[4 * col + row]))
}

fn part_name(part: ModelPart) -> String {
    match part {
        ModelPart::Body => "body".into(),
        ModelPart::Turret(index) => format!("turret{index}"),
        ModelPart::Barrel(index) => format!("barrel{index}"),
        ModelPart::Shadow => "shadow".into(),
    }
}

impl Browser {
    /// Once the raw scene has loaded, resolve the ART declaration from the
    /// active Rules identity. Several objects may share the same GLB file.
    pub(super) fn request_bound_game_model(&mut self) {
        let Some(objects) = self.current_objects() else {
            return;
        };
        let section = match &self.mode {
            PreviewMode::Aircraft(view) => {
                let Some(appearance) = objects.catalog.aircraft_appearance(&view.id) else {
                    return;
                };
                if appearance.model_source
                    != ra2_map_assets::mission_resources::AircraftModelSource::Glb
                {
                    return;
                }
                let Some(section) = &appearance.art_section else {
                    self.error = Some(format!(
                        "{}: {}",
                        view.id,
                        tr!(preview.rules_glb_no_art_section_identity)
                    ));
                    return;
                };
                section
            }
            PreviewMode::Vehicle(view) => {
                let Some(appearance) = objects.catalog.vehicle_appearance(&view.id) else {
                    return;
                };
                &appearance.art_section
            }
            PreviewMode::Files | PreviewMode::Infantry(_) | PreviewMode::Placed(_) => return,
        };
        self.options3d.art_section = section.clone();
        self.request_game_model();
    }

    pub(super) fn request_game_model(&mut self) {
        let section = self.options3d.art_section.trim();
        let Some(selection) = self
            .selection
            .as_ref()
            .filter(|s| s.kind == AssetKind::Model)
        else {
            return;
        };
        if section.is_empty() || self.source.is_none() {
            return;
        }
        if !self.aircraft_model_binding_matches(section, &selection.name)
            || !self.vehicle_model_binding_matches(section, &selection.name)
        {
            self.error = Some(tr!(model.models_use_art_declaration_bound_current).into());
            return;
        }
        let action = PreviewAction::GameModel3d(GameModelSelection3d {
            art_section: section.to_owned(),
            expected_model: Some(selection.name.clone()),
            load_sidecars: self.options3d.model_sidecars,
        });
        self.playing = false;
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.submit(action, false, true);
    }

    pub(super) fn publish_game_model(&mut self, scene: Arc<Scene3d>) {
        let Some((model, state)) = scene
            .model
            .as_ref()
            .and_then(|model| GameView3d::new(model).map(|state| (model, state)))
        else {
            self.error = Some(tr!(model.art_response_did_not_contain_declared).into());
            return;
        };
        let declaration = model.game.as_ref().expect("validated game model");
        if !self.aircraft_model_binding_matches(&declaration.art_section, &scene.name)
            || !self.vehicle_model_binding_matches(&declaration.art_section, &scene.name)
        {
            self.error = Some(tr!(model.models_use_art_declaration_bound_current).into());
            return;
        }
        let initial_aircraft = self.mode.aircraft().is_some()
            && self.view3d.as_ref().is_none_or(|view| view.game.is_none());
        // Both payloads refer to the same virtual model by the backend's
        // expected_model guard. Preserve raw state only when the raw tables
        // still have the same ordering and time domains (e.g. after a refresh).
        let (mut view, fresh_view) = if let Some(mut old) = self.view3d.take()
            && old
                .scene
                .model
                .as_ref()
                .is_some_and(|old| same_raw_tables(old, model))
        {
            old.scene = scene;
            (old, false)
        } else {
            let view = View3d::new(scene);
            self.manual_index = 0;
            if let Some(selection) = &mut self.selection {
                selection.index = 0;
            }
            (view, true)
        };
        let mut state = state;
        if self.mode.vehicle().is_some() {
            state.ground_enabled = true;
        }
        view.game = Some(state);
        // A structural refresh discards the old View3d, including its camera.
        // Its new default must match Aircraft space even if ART was already on.
        if initial_aircraft || (fresh_view && self.mode.aircraft().is_some()) {
            view.aircraft_game_camera();
        }
        view.reset_model_fit();
        self.displayed = None;
        self.view3d = Some(view);
        self.playing = false;
        self.presented_at = Instant::now();
    }

    pub(super) fn set_game_model_mode(&mut self, active: bool) {
        if !active && self.game_model_pending() {
            self.cancel_primary();
            self.error = None;
        }
        if let Some(view) = &mut self.view3d
            && let Some(state) = &mut view.game
        {
            if state.active == active {
                return;
            }
            state.active = active;
            if !active && view.style == Style3d::Game {
                view.style = Style3d::Studio;
            }
            view.reset_model_fit();
            self.playing = false;
            self.presented_at = Instant::now();
            self.pending_export3d = None;
            self.export_draw3d = None;
        }
    }
}

fn same_raw_tables(old: &ModelScene3d, new: &ModelScene3d) -> bool {
    old.instances.len() == new.instances.len()
        && old
            .instances
            .iter()
            .zip(&new.instances)
            .all(|(a, b)| (a.node, a.mesh, a.primitive) == (b.node, b.mesh, b.primitive))
        && old.clips.len() == new.clips.len()
        && old.clips.iter().zip(&new.clips).all(|(a, b)| {
            a.animation == b.animation
                && a.name == b.name
                && a.time_range == b.time_range
                && a.frame_times == b.frame_times
        })
}

#[cfg(test)]
#[path = "game_model3d_tests.rs"]
mod tests;
