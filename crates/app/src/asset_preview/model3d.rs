//! GLB timeline and bounds in the shared Z-up inspection camera.
use super::view3d::View3d;
use super::*;
use ra2_map_scene::preview_camera::Bounds3;

impl View3d {
    /// Same proper axis permutation used by the locked game's model renderer.
    pub(super) fn model_axis() -> [[f32; 4]; 4] {
        [
            [0., 1., 0., 0.],
            [0., 0., 1., 0.],
            [1., 0., 0., 0.],
            [0., 0., 0., 1.],
        ]
    }

    pub(super) fn model_animation_bounds(&self) -> Option<Bounds3> {
        let scene = self.scene.model.as_ref()?;
        let clip = self.model_clip?;
        let mut combined: Option<Bounds3> = None;
        for (index, instance) in scene.instances.iter().enumerate() {
            if !self.visible.get(index).copied().unwrap_or(true) {
                continue;
            }
            let primitive = &scene.model.meshes[instance.mesh].primitives[instance.primitive];
            if primitive.positions.is_empty() || primitive.indices.is_empty() {
                continue;
            }
            // Missing bounds for any visible instance make the animated fit
            // incomplete. Fail closed instead of silently using a partial box.
            let bounds = instance.animation_bounds.get(clip).copied().flatten()?;
            let bounds = Bounds3::new(bounds.min, bounds.max)?.transformed(Self::model_axis())?;
            combined = Some(match combined {
                Some(previous) => previous.union(bounds)?,
                None => bounds,
            });
        }
        combined
    }

    pub(super) fn model_bounds(&self) -> Option<Bounds3> {
        // Raw default-scene instances and GLB seconds remain the raw mode's
        // domain. ART pose bounds are evaluated from the independent DTO.
        let scene = self.scene.model.as_ref()?;
        let mut combined: Option<Bounds3> = None;
        for (index, instance) in scene.instances.iter().enumerate() {
            if !self.visible.get(index).copied().unwrap_or(true) {
                continue;
            }
            let primitive = &scene.model.meshes[instance.mesh].primitives[instance.primitive];
            if primitive.positions.is_empty() || primitive.indices.is_empty() {
                continue;
            }
            let first = primitive.positions.first()?;
            // Mesh positions are immutable and bounded; Part3d publishes a local
            // box so orbit and playback never need to rescan the vertex buffer.
            let (lo, hi) = self
                .scene
                .parts
                .get(index)?
                .bounds
                .unwrap_or((*first, *first));
            let world = scene
                .instance_world_matrix(index, self.model_clip, self.model_seconds)
                .ok()?;
            let matrix: [[f32; 4]; 4] =
                std::array::from_fn(|c| std::array::from_fn(|r| world[c * 4 + r]));
            let bounds = Bounds3::new(lo, hi)?
                .transformed(matrix)?
                .transformed(Self::model_axis())?;
            combined = Some(combined.map_or(bounds, |old| old.union(bounds).unwrap_or(old)));
        }
        combined
    }

    pub(super) fn model_seek_frame(&mut self, frame: usize) {
        let Some(clip) = self
            .scene
            .model
            .as_ref()
            .and_then(|m| self.model_clip.and_then(|i| m.clips.get(i)))
        else {
            self.frame = 0;
            return;
        };
        self.frame = frame.min(clip.frame_times.len().saturating_sub(1));
        self.model_seconds = clip
            .frame_times
            .get(self.frame)
            .copied()
            .unwrap_or(clip.time_range[0]);
    }

    pub(super) fn model_advance(&mut self, elapsed: f32) {
        let Some(clip) = self
            .scene
            .model
            .as_ref()
            .and_then(|m| self.model_clip.and_then(|i| m.clips.get(i)))
        else {
            return;
        };
        let span = clip.time_range[1] - clip.time_range[0];
        if span > 0. && elapsed.is_finite() && elapsed >= 0. {
            self.model_seconds = clip.time_range[0]
                + (self.model_seconds - clip.time_range[0]
                    + elapsed * self.model_speed.clamp(0.1, 4.))
                .rem_euclid(span);
            self.frame = clip
                .frame_times
                .partition_point(|t| *t <= self.model_seconds)
                .saturating_sub(1);
        }
    }

    pub(super) fn model_timeline(
        &mut self,
        ui: &mut egui::Ui,
        playing: &mut bool,
        presented: &mut Instant,
    ) {
        let Some(scene) = &self.scene.model else {
            return;
        };
        use crate::asset_preview::scene_controls::ModelOperation as Op;
        let mut operations = Vec::new();
        let mut selected = self.model_clip;
        ui.horizontal_wrapped(|ui| {
            let clip_label = ui.label(tr!(common.animations));
            egui::ComboBox::from_id_salt("model-clip")
                .selected_text(selected.and_then(|i| scene.clips.get(i)).map_or(
                    tr!(model.rest_pose).to_owned(),
                    |clip| {
                        clip.name
                            .clone()
                            .unwrap_or_else(|| tr!(model.clip_index, index = clip.animation + 1))
                    },
                ))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, None, tr!(model.rest_pose));
                    for (index, clip) in scene.clips.iter().enumerate() {
                        ui.selectable_value(
                            &mut selected,
                            Some(index),
                            clip.name
                                .clone()
                                .unwrap_or_else(|| tr!(model.clip_index, index = index + 1)),
                        );
                    }
                })
                .response
                .labelled_by(clip_label.id);
            let available = selected
                .and_then(|i| scene.clips.get(i))
                .is_some_and(|c| c.time_range[1] > c.time_range[0]);
            if ui
                .add_enabled(
                    available,
                    egui::Button::new(if *playing {
                        tr!(common.pause)
                    } else {
                        tr!(common.play)
                    }),
                )
                .clicked()
            {
                operations.push(if *playing { Op::Pause } else { Op::Play });
            }
            let mut speed = self.model_speed;
            if ui
                .add(
                    egui::DragValue::new(&mut speed)
                        .range(0.1..=4.)
                        .speed(0.1)
                        .suffix("×"),
                )
                .changed()
            {
                operations.push(Op::Speed { speed });
            }
        });
        if selected != self.model_clip {
            operations.insert(
                0,
                Op::SelectClip {
                    clip: selected.map(|i| i as u32),
                },
            );
        }
        let clip = selected.and_then(|i| scene.clips.get(i));
        if clip.is_none() {
            for operation in operations {
                let _ = self.publish_model_animation(&operation, playing, presented);
            }
            return;
        }
        let clip = clip.unwrap();
        let mut seek = None;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    self.frame > 0,
                    egui::Button::new(tr!(common.previous_frame)),
                )
                .clicked()
            {
                seek = Some(self.frame - 1);
            }
            if ui
                .add_enabled(
                    self.frame + 1 < clip.frame_times.len(),
                    egui::Button::new(tr!(common.next_frame)),
                )
                .clicked()
            {
                seek = Some(self.frame + 1);
            }
            // Slider formatting may round a value even without input. Do not
            // let display precision quantize the clock or pause playback.
            let mut displayed_seconds = self.model_seconds;
            let seek_response = ui.add(
                egui::Slider::new(
                    &mut displayed_seconds,
                    clip.time_range[0]..=clip.time_range[1],
                )
                .suffix(" s")
                .max_decimals(3)
                // Always-clamping rounds even an untouched value to display
                // precision. Only edits may quantize/seek the actual clock.
                // This also preserves keyboard/AccessKit editing naturally.
                .clamping(egui::SliderClamping::Edits),
            );
            if seek_response.changed() {
                operations.push(Op::SeekSeconds {
                    seconds: displayed_seconds,
                });
            }
        });
        if let Some(frame) = seek {
            operations.push(Op::SeekFrame {
                frame: frame as u32,
            });
        }
        for operation in operations {
            let _ = self.publish_model_animation(&operation, playing, presented);
        }
    }
}
