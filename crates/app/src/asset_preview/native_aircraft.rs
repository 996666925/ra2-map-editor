//! Rules-bound VXL Aircraft native pages. Body and ground stencil deliberately
//! use different native parameters; these are static inputs, not a World.
use super::*;
use crate::asset_preview::aircraft_placement::AircraftPlacement;
use ra2_map_assets::{
    mission_resources::AircraftModelSource,
    preview::scene3d::{AircraftRaster3d, AircraftRasterKind3d, RasterSelection3d},
};
use vera20k_core::rules::locomotor_type::LocomotorKind;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::asset_preview) struct Key {
    pub(in crate::asset_preview) request: RasterSelection3d,
    catalog: usize,
    baseline: Option<usize>,
    placement: Option<AircraftPlacement>,
    rules_id: String,
}

impl Browser {
    pub(super) fn native_aircraft_available(&self) -> bool {
        let Some(aircraft) = &self.aircraft_view else {
            return false;
        };
        self.current_objects()
            .and_then(|objects| objects.catalog.aircraft_appearance(&aircraft.id))
            .is_some_and(|appearance| {
                appearance.model_source == AircraftModelSource::Voxel
                    && matches!(
                        appearance.locomotor,
                        LocomotorKind::Fly | LocomotorKind::Rocket
                    )
                    && appearance.bound_voxels.is_some()
            })
    }

    pub(in crate::asset_preview) fn native_aircraft_request(&self) -> Result<Key> {
        let aircraft = self
            .aircraft_view
            .as_ref()
            .context(tr!(model.no_aircraft_rules_identity))?;
        let objects = self
            .current_objects()
            .context(tr!(model.published_aircraft_catalog_unavailable))?;
        let appearance = objects
            .catalog
            .aircraft_appearance(&aircraft.id)
            .context(tr!(model.aircraft_rules_identity_disappeared))?;
        ensure!(
            appearance.model_source == AircraftModelSource::Voxel,
            tr!(model.aircraft_not_vxl)
        );
        let kind = match appearance.locomotor {
            LocomotorKind::Fly => AircraftRasterKind3d::Fly,
            LocomotorKind::Rocket => AircraftRasterKind3d::Rocket,
            _ => anyhow::bail!(tr!(model.static_vxl_aircraft_pose_requires_fly)),
        };
        let selection = self
            .selection3d
            .as_ref()
            .context(tr!(model.vxl_dependencies_not_loaded))?;
        ensure!(
            selection.bound_voxels.as_ref() == appearance.bound_voxels.as_ref()
                && selection.bound_voxels.is_some(),
            tr!(model.vxl_dependencies_do_not_match_aircraft)
        );
        ensure!(
            appearance
                .model_file
                .as_ref()
                .is_some_and(|file| file.eq_ignore_ascii_case(&selection.name)),
            tr!(model.primary_vxl_does_not_match_aircraft)
        );
        let sample = self.aircraft_placement_sample().transpose()?;
        let mut pose = aircraft.pose;
        if let Some(sample) = &sample {
            pose.primary_facing = sample.facing;
            pose.secondary_facing = sample.facing;
        }
        ensure!(
            pose.pitch_degrees.is_finite()
                && pose.roll_degrees.is_finite()
                && pose.pitch_degrees.abs() <= 90.
                && pose.roll_degrees.abs() <= 90.,
            tr!(model.static_aircraft_angles_finite_within_90)
        );
        let mut selection = selection.clone();
        selection.attach_companions = false;
        let request = RasterSelection3d {
            selection,
            frame: self.native3d.frame,
            facing: 0, // Body/shadow independently select the native facing owner.
            use_buffer: appearance.use_buffer,
            remap: self.native3d.remap_enabled.then_some(self.native3d.remap),
            aircraft: Some(AircraftRaster3d {
                kind,
                primary_facing: pose.primary_facing,
                secondary_facing: pose.secondary_facing,
                pitch_radians: pose.pitch_degrees.to_radians(),
                roll_radians: if kind == AircraftRasterKind3d::Fly {
                    pose.roll_degrees.to_radians()
                } else {
                    0.
                },
                shadow_slope: sample
                    .as_ref()
                    .map_or(pose.ground_slope, |sample| sample.slope),
                shadow_index: appearance.shadow_index,
                considered_aircraft: appearance.considered_aircraft,
                no_shadow: appearance.no_shadow,
                shadow_only: self.native3d.shadow,
            }),
        };
        Ok(Key {
            request,
            catalog: Arc::as_ptr(&objects.catalog) as usize,
            baseline: self
                .current_scene()
                .map(|scene| Arc::as_ptr(&scene.baseline) as usize),
            placement: aircraft.placement,
            rules_id: aircraft.id.clone(),
        })
    }

    /// Runs before response acceptance as well as after controls. A map or Rules
    /// replacement cannot publish a stale native page under the new identity.
    pub(in crate::asset_preview) fn sync_native_aircraft_request(&mut self) {
        if !self.native3d.enabled || !self.native3d.aircraft || self.native3d.aircraft_key.is_none()
        {
            return;
        }
        match self.native_aircraft_request() {
            Ok(key) if self.native3d.aircraft_key.as_ref() == Some(&key) => {}
            _ => self.request_native3d(),
        }
    }

    pub(super) fn native_aircraft_inspector(&mut self, ui: &mut egui::Ui) -> bool {
        let available = self.native_aircraft_available();
        if !available && !self.native3d.aircraft {
            return false;
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .selectable_value(
                    &mut self.native3d.aircraft,
                    false,
                    tr!(model.raw_vxl_raster),
                )
                .changed();
            if ui
                .add_enabled(
                    available,
                    egui::Button::new(tr!(model.rules_aircraft_pose))
                        .selected(self.native3d.aircraft),
                )
                .clicked()
            {
                changed |= !self.native3d.aircraft;
                self.native3d.aircraft = true;
            }
        });
        if !self.native3d.aircraft {
            return changed;
        }
        ui.small(tr!(model.separate_native_body_shadow_pages_map));
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .selectable_value(
                    &mut self.native3d.shadow,
                    false,
                    tr!(model.native_body_page),
                )
                .changed();
            changed |= ui
                .selectable_value(
                    &mut self.native3d.shadow,
                    true,
                    tr!(model.native_shadow_page),
                )
                .changed();
        });
        if self.native3d.shadow {
            ui.small(tr!(model.shadow_page_shows_native_black_stencil));
        }
        let before = self
            .aircraft_view
            .as_ref()
            .map(|view| (view.pose, view.placement));
        self.aircraft_placement_inspector(ui);
        if let Some(view) = self.aircraft_view.as_mut() {
            let bound = view.placement.is_some();
            let kind = self
                .applied_objects
                .as_ref()
                .and_then(|objects| objects.catalog.aircraft_appearance(&view.id))
                .map(|appearance| appearance.locomotor);
            let stacked = ui.available_width() < 240.;
            egui::Grid::new("native-aircraft-static-pose")
                .num_columns(if stacked { 1 } else { 2 })
                .max_col_width((ui.available_width() - 70.).max(60.))
                .show(ui, |ui| {
                    for (name, value) in [
                        (tr!(common.primary_facing), &mut view.pose.primary_facing),
                        (
                            tr!(common.secondary_facing),
                            &mut view.pose.secondary_facing,
                        ),
                    ] {
                        let label =
                            ui.add(egui::Label::new(name).wrap_mode(egui::TextWrapMode::Wrap));
                        if stacked {
                            ui.end_row();
                        }
                        ui.add_enabled(!bound, egui::DragValue::new(value).range(0..=u16::MAX))
                            .labelled_by(label.id);
                        ui.end_row();
                    }
                    let label = ui.add(
                        egui::Label::new(tr!(common.body_pitch_degrees))
                            .wrap_mode(egui::TextWrapMode::Wrap),
                    );
                    if stacked {
                        ui.end_row();
                    }
                    ui.add(
                        egui::DragValue::new(&mut view.pose.pitch_degrees)
                            .range(-90.0..=90.0)
                            .speed(0.5),
                    )
                    .labelled_by(label.id);
                    ui.end_row();
                    if kind == Some(LocomotorKind::Fly) {
                        let label = ui.add(
                            egui::Label::new(tr!(common.body_roll_degrees))
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                        if stacked {
                            ui.end_row();
                        }
                        ui.add(
                            egui::DragValue::new(&mut view.pose.roll_degrees)
                                .range(-90.0..=90.0)
                                .speed(0.5),
                        )
                        .labelled_by(label.id);
                        ui.end_row();
                    }
                    if !bound {
                        let label = ui.add(
                            egui::Label::new(tr!(model.shadow_ground_slope))
                                .wrap_mode(egui::TextWrapMode::Wrap),
                        );
                        if stacked {
                            ui.end_row();
                        }
                        ui.add(egui::DragValue::new(&mut view.pose.ground_slope).range(0..=20))
                            .labelled_by(label.id);
                        ui.end_row();
                    }
                });
        }
        changed |= before
            != self
                .aircraft_view
                .as_ref()
                .map(|view| (view.pose, view.placement));
        if let Ok(key) = self.native_aircraft_request()
            && let Some(pose) = &key.request.aircraft
        {
            ui.small(format!(
                "{:?} · ShadowIndex={} · ConsideredAircraft={} · NoShadow={} · UseBuffer={}",
                pose.kind,
                pose.shadow_index,
                pose.considered_aircraft,
                pose.no_shadow,
                key.request.use_buffer
            ));
        }
        if let Some(Ok(sample)) = self.aircraft_placement_sample() {
            ui.small(tr!(
                model.body_anchor_body_shadow_anchor_shadow,
                body = format!("{:?}", sample.body_anchor),
                shadow = format!("{:?}", sample.shadow_anchor),
                height = format!("{:?}", sample.shadow_z)
            ));
        }
        ui.separator();
        changed
    }
}
#[cfg(test)]
#[path = "native_aircraft_tests.rs"]
mod tests;

#[path = "smoke_support/native_aircraft_smoke.rs"]
#[cfg(feature = "smoke-test")]
mod smoke;
