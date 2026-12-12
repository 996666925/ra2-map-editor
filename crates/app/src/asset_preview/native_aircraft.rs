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
            .context("No Aircraft Rules identity")?;
        let objects = self
            .current_objects()
            .context("Published Aircraft Catalog unavailable")?;
        let appearance = objects
            .catalog
            .aircraft_appearance(&aircraft.id)
            .context("Aircraft Rules identity disappeared")?;
        ensure!(
            appearance.model_source == AircraftModelSource::Voxel,
            "Aircraft is not VXL"
        );
        let kind = match appearance.locomotor {
            LocomotorKind::Fly => AircraftRasterKind3d::Fly,
            LocomotorKind::Rocket => AircraftRasterKind3d::Rocket,
            _ => anyhow::bail!("Static VXL Aircraft pose requires Fly or Rocket"),
        };
        let selection = self
            .selection3d
            .as_ref()
            .context("VXL dependencies are not loaded")?;
        ensure!(
            selection.bound_voxels.as_ref() == appearance.bound_voxels.as_ref()
                && selection.bound_voxels.is_some(),
            "VXL dependencies do not match Aircraft Rules identity"
        );
        ensure!(
            appearance
                .model_file
                .as_ref()
                .is_some_and(|file| file.eq_ignore_ascii_case(&selection.name)),
            "Primary VXL does not match Aircraft Rules identity"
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
            "Static aircraft angles must be finite and within -90..90 degrees"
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
                .selectable_value(&mut self.native3d.aircraft, false, tr!("原始 VXL 栅格"))
                .changed();
            if ui
                .add_enabled(
                    available,
                    egui::Button::new(tr!("Rules 飞机姿态")).selected(self.native3d.aircraft),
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
        ui.small(tr!(
            "独立原生机身或阴影页；地图位置用于朝向、坡面和锚点采样，不是地图合成或实时飞行。"
        ));
        ui.horizontal_wrapped(|ui| {
            changed |= ui
                .selectable_value(&mut self.native3d.shadow, false, tr!("机身原生页"))
                .changed();
            changed |= ui
                .selectable_value(&mut self.native3d.shadow, true, tr!("阴影原生页"))
                .changed();
        });
        if self.native3d.shadow {
            ui.small(tr!("阴影页显示原生黑色遮罩；地面混合效果需要地图合成。"));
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
                        (tr!("Primary Facing"), &mut view.pose.primary_facing),
                        (tr!("Secondary Facing"), &mut view.pose.secondary_facing),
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
                        egui::Label::new(tr!("机身俯仰（度）")).wrap_mode(egui::TextWrapMode::Wrap),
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
                            egui::Label::new(tr!("机身横滚（度）"))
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
                            egui::Label::new(tr!("阴影地面坡面"))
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
            ui.small(format!(
                "Body anchor={:?} · Shadow anchor={:?} · Shadow Z={:?}",
                sample.body_anchor, sample.shadow_anchor, sample.shadow_z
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
