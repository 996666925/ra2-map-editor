//! A real published map record supplies position/facing/terrain. Height and
//! bridge state remain explicit static test inputs, never a simulated World.
use super::*;
use ra2_map_voxel::aircraft_shadow::{
    AircraftShadowContext, static_aircraft_shadow, static_aircraft_surface,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AircraftPlacement {
    pub owner: u64,
    pub height: i32,
    pub on_bridge: bool,
}

#[derive(Clone, Debug)]
pub(super) struct PlacementSample {
    pub xyz: [i32; 3],
    pub facing: u16,
    pub slope: u8,
    pub relative_anchor: [f32; 2],
    pub shadow_anchor: Option<[f32; 2]>,
    pub body_anchor: [f32; 2],
    pub bridge_available: bool,
    pub ground_z: i32,
    pub deck_z: Option<i32>,
    pub surface_z: i32,
    pub shadow_z: Option<i32>,
    pub terrain_slope: u8,
}

impl Browser {
    pub(super) fn clear_aircraft_placement(&mut self) {
        if self
            .aircraft_view
            .as_mut()
            .is_some_and(|view| view.placement.take().is_some())
        {
            if let Some(view) = &mut self.view3d {
                view.reset_model_fit();
            }
            self.notice = Some(tr!(object_preview.map_snapshot_changed_aircraft_placement).into());
        }
    }

    /// Only Game mode applies this context; Studio/raw views remain inspectable
    /// when a static map link has invalid data.
    pub(super) fn active_aircraft_placement_error(&self) -> Option<String> {
        if !view3d::aircraft_game_active(self.view3d.as_ref()) {
            return None;
        }
        self.aircraft_placement_sample()?
            .err()
            .map(|error| format!("{error:#}"))
    }

    pub(super) fn aircraft_placement_sample(&self) -> Option<Result<PlacementSample>> {
        let view = self.aircraft_view.as_ref()?;
        let selection = view.placement?;
        Some((|| {
            ensure!(
                (0..=8192).contains(&selection.height),
                tr!(object_preview.aircraft_test_height_outside_0_8192)
            );
            let (terrain, record) = self
                .aircraft_map_record(selection.owner)
                .context(tr!(object_preview.aircraft_map_record_no_longer_published))?;
            ensure!(
                record.section == "Aircraft" && record.type_id().eq_ignore_ascii_case(&view.id),
                tr!(object_preview.aircraft_map_record_does_not_match)
            );
            let at = record
                .cell()
                .context(tr!(object_preview.aircraft_map_record_no_cell))?;
            let cell = terrain.cell(at[0], at[1]).context(tr!(
                object_preview.aircraft_map_cell_outside_resolved_terrain
            ))?;
            let bridge_available = cell.bridge_facts.raw_flags & 0x100 != 0;
            ensure!(
                !selection.on_bridge || bridge_available,
                tr!(object_preview.selected_aircraft_map_cell_no_bridge)
            );
            let xy = [i32::from(at[0]) * 256 + 128, i32::from(at[1]) * 256 + 128];
            let ground_z = static_aircraft_surface(terrain, xy, false)
                .context(tr!(object_preview.aircraft_map_surface_cannot_resolved))?;
            let deck_z = if bridge_available {
                Some(static_aircraft_surface(terrain, xy, true).context(tr!(
                    object_preview.aircraft_map_bridge_surface_cannot_resolved
                ))?)
            } else {
                None
            };
            let surface = if selection.on_bridge {
                deck_z.context(tr!(object_preview.missing_bridge_surface))?
            } else {
                ground_z
            };
            let xyz = [
                xy[0],
                xy[1],
                surface
                    .checked_add(selection.height)
                    .context(tr!(object_preview.aircraft_height_overflow))?,
            ];
            let fields = record.fields();
            let facing = fields
                .get(5)
                .and_then(|s| s.parse::<u8>().ok())
                .context(tr!(object_preview.aircraft_map_facing_invalid))?;
            let facing = u16::from(facing) * 256;
            let appearance = self
                .current_objects()
                .and_then(|objects| objects.catalog.aircraft_appearance(&view.id))
                .context(tr!(object_preview.aircraft_rules_source_no_longer_published))?;
            let shadow = static_aircraft_shadow(
                terrain,
                AircraftShadowContext {
                    xyz,
                    on_bridge: selection.on_bridge,
                    locomotor: appearance.locomotor,
                    is_dropship: appearance.is_dropship,
                    primary_facing: facing,
                    secondary_facing: facing,
                },
            );
            let body_anchor =
                vera20k_core::util::lepton::absolute_leptons_to_screen(xyz[0], xyz[1], xyz[2]);
            let body_anchor = [body_anchor.0, body_anchor.1];
            Ok(PlacementSample {
                xyz,
                facing,
                slope: shadow.map_or(0, |shadow| shadow.slope),
                relative_anchor: shadow.map_or([0.; 2], |shadow| {
                    [
                        shadow.anchor[0] - body_anchor[0],
                        shadow.anchor[1] - body_anchor[1],
                    ]
                }),
                shadow_anchor: shadow.map(|shadow| shadow.anchor),
                body_anchor,
                bridge_available,
                ground_z,
                deck_z,
                surface_z: surface,
                shadow_z: shadow.map(|pose| pose.world_z),
                terrain_slope: cell.slope_type,
            })
        })())
    }

    pub(super) fn aircraft_placement_inspector(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.aircraft_view.as_ref().map(|view| view.id.clone()) else {
            return;
        };
        let options = self.aircraft_map_records(&id);
        if options.is_empty()
            && self
                .aircraft_view
                .as_ref()
                .is_none_or(|view| view.placement.is_none())
        {
            return;
        }
        // Keep the disabled facing control truthful even with this section closed.
        if let Some(Ok(sample)) = self.aircraft_placement_sample()
            && let Some(view) = &mut self.aircraft_view
        {
            view.pose.primary_facing = sample.facing;
            view.pose.secondary_facing = sample.facing;
        }
        let mut changed = false;
        egui::CollapsingHeader::new(tr!(object_preview.map_placement_static_inspection))
            .id_salt("aircraft-placement-inspector")
            .default_open(true)
            .show(ui, |ui| {
                ui.small(tr!(object_preview.position_facing_come_published_map_height));
                let view = self.aircraft_view.as_mut().expect("checked aircraft view");
                let mut selected = view.placement.map(|p| p.owner);
                let previous = selected;
                let label = ui.label(tr!(object_preview.map_aircraft_record));
                egui::ComboBox::from_id_salt("aircraft-map-placement")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(
                        selected
                            .and_then(|id| {
                                options
                                    .iter()
                                    .find(|(owner, _)| *owner == id)
                                    .map(|(_, label)| label.as_str())
                            })
                            .unwrap_or(tr!(object_preview.no_map_placement)),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut selected,
                            None,
                            tr!(object_preview.no_map_placement),
                        );
                        for (owner, label) in &options {
                            ui.selectable_value(&mut selected, Some(*owner), label);
                        }
                    })
                    .response
                    .labelled_by(label.id);
                if selected != previous {
                    view.placement = selected.map(|owner| AircraftPlacement {
                        owner,
                        height: 0,
                        on_bridge: false,
                    });
                    changed = true;
                }
                if let Some(placement) = &mut view.placement {
                    ui.horizontal_wrapped(|ui| {
                        let label = ui.label(tr!(object_preview.height_above_surface_leptons));
                        changed |= ui
                            .add(
                                egui::DragValue::new(&mut placement.height)
                                    .range(0..=8192)
                                    .speed(16),
                            )
                            .labelled_by(label.id)
                            .changed();
                    });
                }
                if let Some(result) = self.aircraft_placement_sample() {
                    match result {
                        Ok(sample) => {
                            if let Some(view) = &mut self.aircraft_view {
                                view.pose.primary_facing = sample.facing;
                                view.pose.secondary_facing = sample.facing;
                            }
                            if let Some(placement) = self
                                .aircraft_view
                                .as_mut()
                                .and_then(|view| view.placement.as_mut())
                            {
                                changed |= ui
                                    .add_enabled(
                                        sample.bridge_available,
                                        egui::Checkbox::new(
                                            &mut placement.on_bridge,
                                            tr!(object_preview.bridge_test_input),
                                        ),
                                    )
                                    .changed();
                            }
                            ui.small(tr!(
                                object_preview.height_reference_z_surface_ground_z,
                                surface = sample.surface_z,
                                ground = sample.ground_z
                            ));
                            if let Some(deck) = sample.deck_z {
                                ui.small(tr!(
                                    object_preview.bridge_z_deck_bridge_flag_selects,
                                    deck = deck
                                ));
                            }
                            if let Some(shadow) = sample.shadow_z {
                                ui.small(tr!(
                                    object_preview.shadow_reference_z_shadow_terrain_slope,
                                    shadow = shadow,
                                    terrain = sample.terrain_slope,
                                    slope = sample.slope
                                ));
                            }
                            if sample.shadow_anchor.is_none() {
                                ui.small(tr!(
                                    object_preview.locomotor_no_aircraft_ground_shadow_map
                                ));
                            }
                            if self.native3d.enabled {
                                ui.small(tr!(object_preview.map_facing_locked_page_shows_body));
                            } else {
                                ui.small(tr!(object_preview.map_facing_locked_body_stays_canvas));
                            }
                            ui.small(tr!(
                                object_preview.xyz_xyz_slope_slope_body_body,
                                xyz = format!("{:?}", sample.xyz),
                                slope = sample.slope,
                                body = format!("{:?}", sample.body_anchor),
                                shadow = format!("{:?}", sample.shadow_anchor),
                            ));
                        }
                        Err(error) => {
                            // Invalid bridge input must remain recoverable without
                            // discarding the selected record and test height.
                            if let Some(placement) = self
                                .aircraft_view
                                .as_mut()
                                .and_then(|v| v.placement.as_mut())
                                && placement.on_bridge
                            {
                                changed |= ui
                                    .checkbox(
                                        &mut placement.on_bridge,
                                        tr!(object_preview.bridge_test_input),
                                    )
                                    .changed();
                            }
                            ui.colored_label(egui::Color32::LIGHT_RED, format!("{error:#}"));
                        }
                    }
                }
            });
        if changed && let Some(view) = &mut self.view3d {
            view.reset_model_fit();
        }
    }
}

#[cfg(test)]
#[path = "aircraft_placement_tests.rs"]
pub(crate) mod tests;
