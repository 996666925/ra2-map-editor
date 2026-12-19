//! Rules-bound aircraft models and retained infantry SHP action records.
use super::*;
use ra2_map_assets::catalog::Catalog;
use vera20k_core::rules::theater::theater_def;

pub(super) struct AppliedObjects {
    pub(super) source: PreviewSource,
    pub(super) catalog: Arc<Catalog>,
}

#[derive(Default)]
pub(super) struct AircraftView {
    query: String,
    pub(super) id: String,
    pub(super) pose: AircraftPoseSettings,
    pub(super) placement: Option<aircraft_placement::AircraftPlacement>,

    filtered: Vec<usize>,
    filter_key: Option<(String, crate::i18n::Language)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AircraftPoseSettings {
    pub primary_facing: u16,
    pub secondary_facing: u16,
    pub pitch_degrees: f32,
    pub roll_degrees: f32,
    pub ground_slope: u8,
}

impl Default for AircraftPoseSettings {
    fn default() -> Self {
        Self {
            primary_facing: 0,
            secondary_facing: 0,
            pitch_degrees: 0.0,
            roll_degrees: 0.0,
            ground_slope: 0,
        }
    }
}

#[derive(Default)]
pub(super) struct ObjectView {
    query: String,
    id: String,
    action: i32,
    facing: u8,
    relative_frame: usize,
    filtered: Vec<usize>,
    filter_key: Option<(String, crate::i18n::Language)>,
}

impl Browser {
    pub(crate) fn set_applied_objects(&mut self, mapped: Option<(PreviewSource, Arc<Catalog>)>) {
        let changed = match (&self.applied_objects, &mapped) {
            (None, None) => false,
            (Some(old), Some((source, catalog))) => {
                old.source != *source || !Arc::ptr_eq(&old.catalog, catalog)
            }
            _ => true,
        };
        if changed {
            self.clear_aircraft();
            self.applied_objects =
                mapped.map(|(source, catalog)| AppliedObjects { source, catalog });
            if self.object_view.take().is_some() {
                self.clear_audio();
                self.cancel_primary();
                self.request_id = None;
                self.displayed = None;
                self.error = None;
                self.playing = false;
            }
        }
    }

    pub(super) fn current_objects(&self) -> Option<&AppliedObjects> {
        self.applied_objects.as_ref().filter(|objects| {
            self.preferences.map_source && self.source.as_ref() == Some(&objects.source)
        })
    }

    pub(super) fn clear_aircraft(&mut self) {
        self.clear_vehicle();
        self.clear_native_context();
        if self.aircraft_view.take().is_some() {
            self.clear_aircraft_preview();
        }
    }

    pub(super) fn clear_aircraft_preview(&mut self) {
        self.export_status = None;
        self.cancel_primary();
        self.request_id = None;
        self.game_model_pending = false;
        self.selection = None;
        self.selection3d = None;
        self.displayed = None;
        self.view3d = None;
        self.native3d = Default::default();
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.playing = false;
        self.notice = None;
        self.error = None;
        self.canvas_rect = None;
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
    }

    pub(super) fn aircraft_mode_button(&mut self, ui: &mut egui::Ui) {
        let available = self.current_objects().is_some();
        let active = self.aircraft_view.is_some();
        if ui
            .add_enabled(
                available,
                egui::Button::new(tr!(object_preview.aircraft_models)).selected(active),
            )
            .on_disabled_hover_text(tr!(object_preview.available_after_opening_map_loading))
            .clicked()
            && !active
        {
            self.clear_placed();
            self.enter_aircraft_mode();
        }
    }

    pub(super) fn enter_aircraft_mode(&mut self) {
        self.clear_vehicle();
        self.object_view = None;
        self.clear_video();
        self.clear_audio();
        self.cancel_primary();
        self.request_id = None;
        self.error = None;
        self.notice = None;
        self.selection = None;
        self.selection3d = None;
        self.game_model_pending = false;
        self.displayed = None;
        self.view3d = None;
        self.native3d = Default::default();
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.playing = false;
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
        self.canvas_rect = None;
        self.aircraft_view = Some(AircraftView::default());
    }

    pub(super) fn aircraft_library(&mut self, ui: &mut egui::Ui) {
        let Some(objects) = self.current_objects() else {
            self.clear_aircraft();
            ui.label(tr!(object_preview.current_map_resource_catalog_changed));
            return;
        };
        let catalog = objects.catalog.clone();
        let restore_raw = ui
            .horizontal(|ui| {
                let back = ui
                    .add(egui::Button::new("←").min_size(egui::vec2(28., 28.)))
                    .accessible_name(tr!(common.resource_files));
                ui.heading(tr!(object_preview.aircraft_models));
                back.clicked()
            })
            .inner;
        if restore_raw {
            self.open_name(self.preferences.name.clone(), self.manual_index);
            return;
        }

        let mut selected = None;
        let active_id = {
            let Some(view) = &mut self.aircraft_view else {
                return;
            };
            ui.add(
                egui::TextEdit::singleline(&mut view.query)
                    .desired_width(ui.available_width())
                    .hint_text(tr!(object_preview.find_aircraft_type)),
            )
            .accessible_name(tr!(object_preview.find_aircraft_type));
            let language = crate::i18n::selected_language();
            let key = (view.query.trim().to_ascii_uppercase(), language);
            let types = catalog
                .object_types
                .get("Aircraft")
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            if view.filter_key.as_ref() != Some(&key) {
                view.filtered = types
                    .iter()
                    .enumerate()
                    .filter_map(|(i, id)| {
                        let name = if language == crate::i18n::Language::Chinese {
                            catalog.object_name_zh(id)
                        } else {
                            catalog.object_name(id)
                        };
                        (key.0.is_empty()
                            || id.to_ascii_uppercase().contains(&key.0)
                            || name.to_ascii_uppercase().contains(&key.0))
                        .then_some(i)
                    })
                    .collect();
                view.filter_key = Some(key.clone());
            }
            if view.filtered.is_empty() {
                ui.label(tr!(object_preview.no_matching_aircraft_types));
            }
            egui::ScrollArea::vertical()
                .id_salt("object-aircraft")
                .max_height((ui.available_height() - 170.).max(60.))
                .auto_shrink([false, false])
                .show_rows(ui, 30., view.filtered.len(), |ui, rows| {
                    for index in rows {
                        let id = &types[view.filtered[index]];
                        let name = if language == crate::i18n::Language::Chinese {
                            catalog.object_name_zh(id)
                        } else {
                            catalog.object_name(id)
                        };
                        use ra2_map_assets::mission_resources::AircraftModelSource;
                        let source = match catalog.aircraft_appearance(id).map(|a| a.model_source) {
                            Some(AircraftModelSource::Glb) => tr!(object_preview.glb),
                            Some(AircraftModelSource::Voxel) => tr!(object_preview.vxl_hva),
                            Some(AircraftModelSource::Sprite) => tr!(object_preview.shp_non_3d),
                            Some(AircraftModelSource::Missing) => tr!(object_preview.model_missing),
                            None => tr!(common.resource_missing),
                        };
                        let label = format!("{name} · {id} · {source}");
                        if ui
                            .add_sized(
                                [ui.available_width(), 28.],
                                egui::Button::new(&label)
                                    .selected(view.id.eq_ignore_ascii_case(id))
                                    .truncate(),
                            )
                            .on_hover_text(&label)
                            .clicked()
                        {
                            selected = Some(id.clone());
                        }
                    }
                });
            view.id.clone()
        };

        let displayed_id = selected.as_deref().unwrap_or(&active_id);
        if !displayed_id.is_empty() {
            let id = displayed_id;
            if let Some(appearance) = catalog.aircraft_appearance(id) {
                ui.separator();
                ui.strong(format!(
                    "{} · {}",
                    id,
                    match appearance.model_source {
                        ra2_map_assets::mission_resources::AircraftModelSource::Glb =>
                            tr!(object_preview.rules_glb_model),
                        ra2_map_assets::mission_resources::AircraftModelSource::Voxel =>
                            tr!(object_preview.rules_vxl_model),
                        ra2_map_assets::mission_resources::AircraftModelSource::Sprite =>
                            tr!(object_preview.rules_shp_appearance),
                        ra2_map_assets::mission_resources::AircraftModelSource::Missing =>
                            tr!(object_preview.missing_3d_model_binding),
                    }
                ));
                ui.small(tr!(
                    object_preview.model_considered_aircraft_aircraft_shadow,
                    model = appearance.model_file.as_deref().unwrap_or("—"),
                    aircraft = appearance.considered_aircraft,
                    shadow = appearance.shadow_index
                ));
                ui.label(match appearance.model_source {
                    ra2_map_assets::mission_resources::AircraftModelSource::Glb => {
                        tr!(object_preview.canvas_offers_explicit_manual_pose)
                    }
                    ra2_map_assets::mission_resources::AircraftModelSource::Voxel => {
                        tr!(object_preview.free_view_inspects_vxl_hva_geometry)
                    }
                    ra2_map_assets::mission_resources::AircraftModelSource::Sprite => {
                        tr!(object_preview.type_no_rules_3d_model_declaration)
                    }
                    ra2_map_assets::mission_resources::AircraftModelSource::Missing => {
                        tr!(object_preview.type_requests_3d_model_but_binding)
                    }
                });
            }
        }
        if let Some(id) = selected {
            self.select_aircraft(&id);
        }
    }

    /// Keep the generic ART/Game defaults separate from Aircraft identity.
    /// Only Aircraft GLB Game draws admit manual flight pose and type-level
    /// shadow gating; raw/Studio and ordinary ground units retain their path.
    pub(super) fn aircraft_frame_state(
        &self,
    ) -> (
        Option<ra2_map_assets::preview::model3d::ModelAircraftPose3d>,
        bool,
    ) {
        use ra2_map_assets::{
            mission_resources::AircraftModelSource, preview::model3d::ModelAircraftPose3d,
        };
        use vera20k_core::rules::locomotor_type::LocomotorKind;
        let Some(aircraft) = self.aircraft_view.as_ref() else {
            return (None, self.vehicle_model_shadows());
        };
        if !view3d::aircraft_game_active(self.view3d.as_ref()) {
            return (None, true);
        }
        let Some(appearance) = self
            .current_objects()
            .and_then(|objects| objects.catalog.aircraft_appearance(&aircraft.id))
            .filter(|appearance| appearance.model_source == AircraftModelSource::Glb)
        else {
            return (None, false);
        };
        let mut pose = ModelAircraftPose3d {
            locomotor: appearance.locomotor,
            primary_facing: aircraft.pose.primary_facing,
            secondary_facing: aircraft.pose.secondary_facing,
            pitch: aircraft.pose.pitch_degrees.to_radians(),
            roll: aircraft.pose.roll_degrees.to_radians(),
            considered_aircraft: appearance.considered_aircraft,
            ground_slope: aircraft.pose.ground_slope,
            ground_anchor: [0.0, 0.0],
            // Renderer resolves bottom from the frame-zero shadow geometry.
            shadow_bottom: 0.0,
        };
        if let Some(sample) = self.aircraft_placement_sample() {
            let Ok(sample) = sample else {
                return (None, false);
            };
            pose.primary_facing = sample.facing;
            pose.secondary_facing = sample.facing;
            pose.ground_slope = sample.slope;
            pose.ground_anchor = sample.relative_anchor;
        }
        let shadows = !appearance.no_shadow
            && matches!(
                appearance.locomotor,
                LocomotorKind::Fly | LocomotorKind::Rocket
            );
        (Some(pose), shadows)
    }

    /// Context for dedicated aircraft controls, independent of render style.
    /// Resolve against the published source; never retain stale Rules fields.
    pub(super) fn aircraft_inspector_context(
        &self,
    ) -> Option<(vera20k_core::rules::locomotor_type::LocomotorKind, bool)> {
        let aircraft = self.aircraft_view.as_ref()?;
        let appearance = self
            .current_objects()?
            .catalog
            .aircraft_appearance(&aircraft.id)?;
        (appearance.model_source == ra2_map_assets::mission_resources::AircraftModelSource::Glb)
            .then_some((appearance.locomotor, appearance.no_shadow))
    }

    /// A logical Aircraft must never combine one Rules identity with another
    /// ART declaration, even when both declarations share the same GLB file.
    pub(super) fn aircraft_model_binding_matches(&self, section: &str, model: &str) -> bool {
        let Some(aircraft) = self.aircraft_view.as_ref() else {
            return true;
        };
        self.current_objects()
            .and_then(|objects| objects.catalog.aircraft_appearance(&aircraft.id))
            .is_some_and(|appearance| {
                appearance.model_source
                    == ra2_map_assets::mission_resources::AircraftModelSource::Glb
                    && appearance
                        .art_section
                        .as_deref()
                        .unwrap_or(&aircraft.id)
                        .eq_ignore_ascii_case(section.trim())
                    && appearance.model_file.as_deref().is_some_and(|bound| {
                        bound
                            .replace('\\', "/")
                            .eq_ignore_ascii_case(&model.replace('\\', "/"))
                    })
            })
    }

    pub(super) fn aircraft_inspector(&mut self, ui: &mut egui::Ui) {
        use ra2_map_render::asset_preview3d::Style3d;
        use vera20k_core::rules::locomotor_type::LocomotorKind;
        let Some((locomotor, no_shadow)) = self.aircraft_inspector_context() else {
            return;
        };
        let available =
            self.view3d.as_ref().is_some_and(|v| v.game.is_some()) && !self.game_model_pending;
        let active = view3d::aircraft_game_active(self.view3d.as_ref());
        egui::CollapsingHeader::new(tr!(object_preview.manual_aircraft_pose_inspection))
            .id_salt("aircraft-pose-inspector")
            .default_open(true)
            .show(ui, |ui| {
                ui.small(tr!(object_preview.these_static_inspection_inputs_they_do));
                if !active {
                    ui.small(tr!(object_preview.current_view_does_not_apply_aircraft));
                    if ui
                        .add_enabled(
                            available,
                            egui::Button::new(tr!(object_preview.apply_aircraft_pose)),
                        )
                        .clicked()
                    {
                        self.set_game_model_mode(true);
                        if let Some(view) = &mut self.view3d {
                            view.style = Style3d::Game;
                            view.aircraft_game_camera();
                        }
                    }
                }
                self.aircraft_placement_inspector(ui);
                let map_placement = self
                    .aircraft_view
                    .as_ref()
                    .is_some_and(|view| view.placement.is_some());
                if let Some(aircraft) = &mut self.aircraft_view {
                    ui.add_enabled_ui(active, |ui| {
                        egui::Grid::new("aircraft-manual-pose-controls")
                            .num_columns(2)
                            .show(ui, |ui| {
                                let label = if locomotor == LocomotorKind::Fly {
                                    ui.add(
                                        egui::Label::new(tr!(common.secondary_facing))
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    )
                                } else {
                                    ui.add(
                                        egui::Label::new(tr!(common.primary_facing))
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    )
                                };
                                let facing = if locomotor == LocomotorKind::Fly {
                                    &mut aircraft.pose.secondary_facing
                                } else {
                                    &mut aircraft.pose.primary_facing
                                };
                                ui.add_enabled(
                                    !map_placement,
                                    egui::DragValue::new(facing).range(0..=u16::MAX),
                                )
                                .labelled_by(label.id)
                                .on_hover_text(tr!(object_preview.native_16_bit_facing_0_65535));
                                ui.end_row();
                                if matches!(locomotor, LocomotorKind::Fly | LocomotorKind::Rocket) {
                                    let label = ui.add(
                                        egui::Label::new(tr!(common.body_pitch_degrees))
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut aircraft.pose.pitch_degrees)
                                            .range(-90.0..=90.0)
                                            .speed(0.5),
                                    )
                                    .labelled_by(label.id);
                                    ui.end_row();
                                }
                                if locomotor == LocomotorKind::Fly {
                                    let label = ui.add(
                                        egui::Label::new(tr!(common.body_roll_degrees))
                                            .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut aircraft.pose.roll_degrees)
                                            .range(-90.0..=90.0)
                                            .speed(0.5),
                                    )
                                    .labelled_by(label.id);
                                    ui.end_row();
                                }
                                if !map_placement
                                    && !no_shadow
                                    && matches!(
                                        locomotor,
                                        LocomotorKind::Fly | LocomotorKind::Rocket
                                    )
                                {
                                    let label = ui.add(
                                        egui::Label::new(tr!(
                                            object_preview.shadow_inspection_slope_id
                                        ))
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    ui.add(
                                        egui::DragValue::new(&mut aircraft.pose.ground_slope)
                                            .range(0..=20),
                                    )
                                    .labelled_by(label.id);
                                    ui.end_row();
                                }
                            });
                    });
                    if no_shadow {
                        ui.small(tr!(object_preview.rules_no_shadow_yes_aircraft_shadows));
                    } else if !matches!(locomotor, LocomotorKind::Fly | LocomotorKind::Rocket) {
                        ui.small(tr!(object_preview.locomotor_does_not_enable_aircraft_shadow));
                    }
                    if ui.button(tr!(object_preview.reset_aircraft_pose)).clicked() {
                        aircraft.pose = Default::default();
                        if let Some(view) = &mut self.view3d {
                            view.reset_model_fit();
                        }
                    }
                }
            });
    }

    pub(super) fn select_aircraft(&mut self, id: &str) {
        let Some(catalog) = self
            .current_objects()
            .map(|objects| objects.catalog.clone())
        else {
            self.clear_aircraft();
            return;
        };
        if self.aircraft_view.is_none() {
            self.enter_aircraft_mode();
        }
        if let Some(view) = &mut self.aircraft_view {
            // A different Rules identity can own a different locomotor. Do
            // not carry a Fly bank into Rocket or another level-only mode.
            if !view.id.eq_ignore_ascii_case(id) {
                view.pose = Default::default();
                view.placement = None;
            }
            view.id = id.to_owned();
        }
        if let Some((entry, kind)) = catalog
            .aircraft_appearance(id)
            .and_then(|a| a.model_file.as_deref())
            .and_then(|entry| {
                ra2_map_assets::preview::format_for_name(entry)
                    .and_then(|format| format.preview_kind.map(|kind| (entry.to_owned(), kind)))
            })
        {
            self.options3d.art_section = catalog
                .aircraft_appearance(id)
                .and_then(|appearance| appearance.art_section.clone())
                .unwrap_or_else(|| id.to_owned());
            self.select_resource(entry, kind, 0, true);
        } else {
            // Revoke stale pixels without discarding the list/search context.
            self.clear_aircraft_preview();
            self.error = Some(
                if catalog.aircraft_appearance(id).is_some_and(|a| {
                    a.model_source == ra2_map_assets::mission_resources::AircraftModelSource::Sprite
                }) {
                    tr!(
                        object_preview.aircraft_uses_non_3d_appearance_such,
                        image = catalog
                            .aircraft_appearance(id)
                            .map(|a| a.image.as_str())
                            .unwrap_or("—")
                    )
                } else {
                    tr!(object_preview.aircraft_requests_3d_model_but_rules).into()
                },
            );
        }
    }

    pub(super) fn object_mode_button(&mut self, ui: &mut egui::Ui) {
        let available = self.current_objects().is_some();
        let active = self.object_view.is_some();
        if ui
            .add_enabled(
                available,
                egui::Button::new(tr!(object_preview.infantry_actions)).selected(active),
            )
            .on_disabled_hover_text(tr!(object_preview.available_after_opening_map_loading))
            .clicked()
            && !active
        {
            self.clear_placed();
            self.enter_object_mode();
        }
    }

    fn enter_object_mode(&mut self) {
        self.clear_aircraft();
        self.clear_video();
        self.clear_audio();
        self.cancel_primary();
        self.request_id = None;
        self.error = None;
        self.notice = None;
        self.selection = None;
        self.selection3d = None;
        self.game_model_pending = false;
        self.displayed = None;
        self.view3d = None;
        self.native3d = Default::default();
        self.pending_export3d = None;
        self.export_draw3d = None;
        self.playing = false;
        if let Some(renderer) = &self.renderer3d {
            renderer.clear();
        }
        self.object_view = Some(ObjectView::default());
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_infantry_request(&mut self, walking: bool) -> Result<()> {
        let objects = self
            .current_objects()
            .context("Infantry smoke needs the published catalog")?;
        let action_name = if walking { "Walk" } else { "Ready" };
        let action = objects
            .catalog
            .infantry_shp_actions("E1")
            .into_iter()
            .find(|action| action.name().eq_ignore_ascii_case(action_name))
            .with_context(|| format!("E1 has no retained {action_name} action"))?;
        ensure!(
            !walking || action.frame_count() > 1,
            "GI Walk has no nonzero relative frame"
        );
        self.clear_placed();
        self.enter_object_mode();
        let view = self
            .object_view
            .as_mut()
            .context("Infantry mode was not entered")?;
        view.id = "E1".into();
        view.action = action.action();
        view.facing = if walking { 64 } else { 0 };
        view.relative_frame = usize::from(walking);
        self.camera.reset_fit();
        self.request_object();
        Ok(())
    }

    #[cfg(feature = "smoke-test")]
    pub(super) fn smoke_infantry_probe(&self) -> Result<Option<serde_json::Value>> {
        let Some(mut probe) = self.smoke_probe()? else {
            return Ok(None);
        };
        let objects = self
            .current_objects()
            .context("Infantry catalog was revoked")?;
        let view = self
            .object_view
            .as_ref()
            .context("Infantry mode was revoked")?;
        let theater = theater_def(&objects.source.theater).context("Unknown infantry theater")?;
        let plan = objects
            .catalog
            .infantry_shp_plan(
                &view.id,
                theater.extension,
                &objects.source.theater,
                view.action,
                view.facing,
                view.relative_frame,
            )
            .context("Retained infantry frame plan disappeared")?;
        ensure!(
            probe["frame"].as_u64() == Some(plan.physical_frame() as u64),
            "Infantry worker resolved a different physical frame"
        );
        let resolved = probe["resolved_name"]
            .as_str()
            .context("Infantry resolved file missing")?;
        ensure!(
            plan.candidates()
                .iter()
                .any(|name| name.eq_ignore_ascii_case(resolved)),
            "Infantry worker resolved a file outside the retained ART candidates"
        );
        probe["infantry"] = serde_json::json!({"type":view.id, "action":view.action,
            "facing":view.facing, "relative_frame":view.relative_frame,
            "physical_frame":plan.physical_frame(), "action_frames":plan.action_frame_count(),
            "retained_image":plan.image(), "candidates":plan.candidates(),
            "declared_palette":plan.palette_filename(),
            "iso_palette_fallback":plan.uses_iso_palette_fallback(),
            "plan_matches_production_reply":true});
        Ok(Some(probe))
    }

    pub(super) fn object_library(&mut self, ui: &mut egui::Ui) {
        let Some(catalog) = self
            .current_objects()
            .map(|objects| objects.catalog.clone())
        else {
            return;
        };
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        let restore_raw = ui
            .horizontal(|ui| {
                let back = ui
                    .add(egui::Button::new("←").min_size(egui::vec2(28., 28.)))
                    .accessible_name(tr!(common.resource_files))
                    .on_hover_text(tr!(common.resource_files));
                ui.heading(tr!(object_preview.infantry_actions));
                back.clicked()
            })
            .inner;
        if restore_raw {
            self.open_name(self.preferences.name.clone(), self.manual_index);
            return;
        }
        let Some(view) = &mut self.object_view else {
            return;
        };
        ui.spacing_mut().slider_width = (ui.available_width() * 0.45).clamp(48., 100.);
        ui.add(
            egui::TextEdit::singleline(&mut view.query)
                .desired_width(ui.available_width())
                .hint_text(tr!(object_preview.find_infantry_type)),
        )
        .accessible_name(tr!(object_preview.find_infantry_type));
        let mut changed = false;
        if !view.id.is_empty() {
            ui.strong(&view.id);
            let actions = catalog.infantry_shp_actions(&view.id);
            if actions.is_empty() {
                ui.label(tr!(object_preview.infantry_type_no_viewable_shp_actions));
            } else {
                let prev_action = view.action;
                let selected = actions
                    .iter()
                    .find(|entry| entry.action() == view.action)
                    .unwrap_or(&actions[0]);
                ui.horizontal(|ui| {
                    let action_label = ui.label(tr!(common.actions));
                    egui::ComboBox::from_id_salt("infantry-action")
                        .width(ui.available_width())
                        .selected_text(selected.name())
                        .show_ui(ui, |ui| {
                            for action in &actions {
                                ui.selectable_value(
                                    &mut view.action,
                                    action.action(),
                                    action.name(),
                                );
                            }
                        })
                        .response
                        .labelled_by(action_label.id);
                });
                if prev_action != view.action {
                    changed = true;
                    view.relative_frame = 0;
                }
                let count = actions
                    .iter()
                    .find(|entry| entry.action() == view.action)
                    .map_or(1, |entry| entry.frame_count());
                changed |= ui
                    .add(egui::Slider::new(&mut view.facing, 0..=255).text(tr!(common.facing)))
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut view.relative_frame, 0..=count - 1)
                            .text(tr!(object_preview.action_frame)),
                    )
                    .on_hover_text(tr!(object_preview.action_frames_zero_based_offsets_within))
                    .changed();
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            view.relative_frame > 0,
                            egui::Button::new(tr!(object_preview.previous_action_frame)),
                        )
                        .clicked()
                    {
                        view.relative_frame -= 1;
                        changed = true;
                    }
                    if ui
                        .add_enabled(
                            view.relative_frame + 1 < count,
                            egui::Button::new(tr!(object_preview.next_action_frame)),
                        )
                        .clicked()
                    {
                        view.relative_frame += 1;
                        changed = true;
                    }
                });
            }
        }
        ui.separator();
        let language = crate::i18n::selected_language();
        let key = (view.query.trim().to_ascii_uppercase(), language);
        let types = catalog
            .object_types
            .get("Infantry")
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let filter_changed = view.filter_key.as_ref() != Some(&key);
        if filter_changed {
            view.filtered = types
                .iter()
                .enumerate()
                .filter_map(|(index, id)| {
                    let name = if language == crate::i18n::Language::Chinese {
                        catalog.object_name_zh(id)
                    } else {
                        catalog.object_name(id)
                    };
                    (key.0.is_empty()
                        || id.to_ascii_uppercase().contains(&key.0)
                        || name.to_ascii_uppercase().contains(&key.0))
                    .then_some(index)
                })
                .collect();
            view.filter_key = Some(key);
        }
        if view.filtered.is_empty() {
            ui.label(tr!(common.no_matching_resources));
        }
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("object-infantry")
            .max_height(ui.available_height().max(1.))
            .auto_shrink([false, false]);
        if filter_changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let list = scroll.show_rows(ui, 28., view.filtered.len(), |ui, range| {
            for index in range {
                let id = &types[view.filtered[index]];
                let name = if language == crate::i18n::Language::Chinese {
                    catalog.object_name_zh(id)
                } else {
                    catalog.object_name(id)
                };
                let label = format!("{name} · {id}");
                if ui
                    .add_sized(
                        [ui.available_width(), 28.],
                        egui::Button::new(&label)
                            .selected(view.id == *id)
                            .truncate(),
                    )
                    .on_hover_text(&label)
                    .clicked()
                {
                    view.id.clone_from(id);
                    view.action = catalog
                        .infantry_shp_actions(id)
                        .first()
                        .map_or(0, |action| action.action());
                    view.relative_frame = 0;
                    changed = true;
                }
            }
        });
        self.list_rect = Some(list.inner_rect);
        if changed {
            self.request_object();
        }
    }

    pub(super) fn request_object(&mut self) {
        let Some(view) = &self.object_view else {
            return;
        };
        let plan = self.current_objects().and_then(|objects| {
            let theater = theater_def(&objects.source.theater)?;
            objects.catalog.infantry_shp_plan(
                &view.id,
                theater.extension,
                &objects.source.theater,
                view.action,
                view.facing,
                view.relative_frame,
            )
        });
        self.clear_audio();
        self.cancel_primary();
        self.request_id = None;
        self.displayed = None;
        self.playing = false;
        let Some(plan) = plan else {
            self.error = Some(tr!(object_preview.action_facing_frame_no_viewable_shp).into());
            return;
        };
        self.submit(
            PreviewAction::ObjectShp(preview::ObjectShpFrame {
                candidates: plan.candidates().to_vec(),
                index: plan.physical_frame(),
                palette: plan.palette_filename().map(str::to_owned),
                fallback_iso_palette: plan.uses_iso_palette_fallback(),
            }),
            false,
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    mod aircraft_panel_tests {
        include!("aircraft_panel_tests.rs");
    }

    use super::*;
    use egui_kittest::{Harness, kittest::Queryable as _};
    use ra2_map_assets::{
        mission_resources::AircraftModelSource, sprites::SpritePalette, test_support::Fixture,
    };

    fn write_action_shp(path: &std::path::Path) {
        const COUNT: u16 = 16;
        let mut bytes = Vec::new();
        for word in [0u16, 4, 4, COUNT] {
            bytes.extend(word.to_le_bytes());
        }
        bytes.resize(8 + usize::from(COUNT) * 24, 0);
        for frame in 0..usize::from(COUNT) {
            let start = 8 + frame * 24;
            for (word, value) in [1u16, 2, 2, 1].into_iter().enumerate() {
                bytes[start + word * 2..start + word * 2 + 2].copy_from_slice(&value.to_le_bytes());
            }
            let offset = bytes.len() as u32;
            bytes[start + 20..start + 24].copy_from_slice(&offset.to_le_bytes());
            bytes.extend(if frame == 7 { [1, 0] } else { [0, 1] });
        }
        std::fs::write(path, bytes).unwrap();
    }

    fn finish(browser: &mut Browser, ctx: &egui::Context) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while browser.request_id.is_some() {
            browser.poll(ctx);
            assert!(Instant::now() < deadline, "object preview worker timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn drain(browser: &mut Browser, ctx: &egui::Context) {
        finish(browser, ctx);
        assert!(browser.error.is_none(), "{:?}", browser.error);
    }

    #[test]
    fn infantry_worker_matches_map_frame_palette_pixels_and_revokes_old_catalog() {
        let fixture = Fixture::with_startup_archives();
        std::fs::write(
            fixture.0.join("rulesmd.ini"),
            b"[InfantryTypes]\n0=GI\n[GI]\nImage=GI\n",
        )
        .unwrap();
        std::fs::write(fixture.0.join("artmd.ini"), b"[GI]\nSequence=TestSeq\nPalette=missing.pal\nTerrainPalette=yes\n[TestSeq]\nReady=2,1,1\nWalk=12,3,-4\n").unwrap();
        write_action_shp(&fixture.0.join("gi.shp"));
        let install = fixture.install();
        let catalog = Catalog::load(&install.manager, &install.theater);
        let map_sprites = SpritePalette::load(&install, &catalog);
        let source = PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        };
        let ctx = egui::Context::default();
        let mut browser = Browser::new(ctx.clone(), None, &AssetSelection::default()).unwrap();
        browser.mount(source.clone(), false);
        drain(&mut browser, &ctx);
        browser.set_applied_objects(Some((source.clone(), catalog.clone())));
        browser.selection = None;
        browser.object_view = Some(ObjectView {
            id: "GI".into(),
            facing: 64,
            ..Default::default()
        });
        browser.manual_index = 11;
        browser.request_object();
        drain(&mut browser, &ctx);
        let actual = browser.displayed.as_ref().unwrap();
        let map = map_sprites
            .objects
            .get(&("Infantry".into(), "GI".into()))
            .unwrap()
            .image(64);
        assert!(actual.metadata.name.eq_ignore_ascii_case(&map.info.name));
        assert_eq!(actual.metadata.index, map.info.index);
        let centered = std::array::from_fn(|axis| {
            actual.metadata.offset[axis] - (actual.canvas[axis] / 2) as i32
        });
        assert_eq!(centered, map.info.offset);
        assert_eq!(actual.image.rgba, map.rgba);
        assert_eq!(actual.metadata.palette, "isotem.pal");
        assert_eq!(browser.manual_index, 11);

        let view = browser.object_view.as_mut().unwrap();
        view.action = 3;
        view.relative_frame = 2;
        browser.request_object();
        drain(&mut browser, &ctx);
        assert_eq!(browser.displayed.as_ref().unwrap().metadata.index, 14);

        browser.request_object();
        assert!(browser.request_id.is_some());
        // A different published Catalog can share the resource profile revision.
        browser.set_applied_objects(Some((source, Arc::new((*catalog).clone()))));
        assert!(browser.request_id.is_none());
        assert!(browser.object_view.is_none());
        assert!(browser.displayed.is_none());
    }

    fn ui_fixture() -> (Fixture, Arc<Catalog>, PreviewSource) {
        let fixture = Fixture::with_startup_archives();
        let mut rules = String::from("[InfantryTypes]\n0=GI\n1=EMPTY\n");
        for index in 0..512 {
            rules.push_str(&format!("{}=P5{index:04}\n", index + 2));
        }
        rules.push_str("[AircraftTypes]\n0=TESTAIR\n1=MISSINGAIR\n[MISSINGAIR]\nName=Missing Aircraft\n[GI]\nImage=GI\n[EMPTY]\nImage=NoAction\n[TESTAIR]\nName=Test Aircraft\nImage=TESTAIR\nVoxel=yes\nLocomotor=Fly\n");
        for index in 0..512 {
            rules.push_str(&format!("[P5{index:04}]\nImage=GI\n"));
        }
        std::fs::write(fixture.0.join("rulesmd.ini"), rules).unwrap();
        std::fs::write(
            fixture.0.join("artmd.ini"),
            b"[GI]\nSequence=TestSeq\nPalette=missing.pal\nTerrainPalette=yes\n\
              [TESTAIR]\nVoxel=yes\nModel=aircraft.glb\nModelSize=256\n[MISSINGAIR]\nVoxel=yes\n\
              [TestSeq]\nReady=2,1,1\nWalk=12,5,-4\nCrawl=-1,2,0\n",
        )
        .unwrap();
        write_action_shp(&fixture.0.join("gi.shp"));
        std::fs::write(
            fixture.0.join("aircraft.glb"),
            vera20k_core::assets::model_file::test_glb::box_model(2., 2., 4., &[]),
        )
        .unwrap();
        let install = fixture.install();
        let catalog = Catalog::load(&install.manager, &install.theater);
        let source = PreviewSource {
            directory: fixture.0.clone(),
            resources: None,
            theater: "TEMPERATE".into(),
            bundled_ice: false,
            revision: String::new(),
        };
        (fixture, catalog, source)
    }

    struct ObjectUi {
        browser: Browser,
        source: PreviewSource,
    }

    fn object_harness(
        source: &PreviewSource,
        catalog: &Arc<Catalog>,
        size: [f32; 2],
        ppp: f32,
    ) -> Harness<'static, ObjectUi> {
        let mut harness = Harness::builder()
            .with_size(size)
            .with_pixels_per_point(ppp)
            .with_accessibility_check(false)
            .with_max_steps(48)
            .with_context_setup(|ctx| {
                theme::install(ctx);
                ctx.add_font_provider(Arc::new(
                    egui_system_font_provider::SystemFontProvider::new(),
                ));
            })
            .build_ui_state(
                |ui, state| {
                    egui::Panel::top("object-preview-editor-header")
                        .exact_size(50.)
                        .show(ui, |ui| {
                            ui.label("Editor");
                        });
                    egui::CentralPanel::default()
                        .frame(egui::Frame::new())
                        .show(ui, |ui| {
                            state
                                .browser
                                .show(ui, &mut String::new(), Some(state.source.clone()));
                        });
                },
                ObjectUi {
                    browser: Browser::new(
                        egui::Context::default(),
                        None,
                        &AssetSelection::default(),
                    )
                    .unwrap(),
                    source: source.clone(),
                },
            );
        let ctx = harness.ctx.clone();
        let browser = &mut harness.state_mut().browser;
        browser.preferences.map_source = true;
        browser.followed_map = Some(source.clone());
        browser.mount(source.clone(), false);
        drain(browser, &ctx);
        browser.set_applied_objects(Some((source.clone(), catalog.clone())));
        browser.open_name("gi.shp".into(), 7);
        drain(browser, &ctx);
        harness.run();
        harness
    }

    fn click(harness: &mut Harness<'_, ObjectUi>, label: &str) {
        if harness.query_by_label(label).is_none() {
            harness.get_by_label(tr!(common.preview_settings)).click();
            harness.run();
        }
        harness.get_by_label(label).scroll_to_me();
        harness.run();
        let rect = harness.get_by_label(label).rect();
        assert!(
            harness.ctx.content_rect().contains_rect(rect),
            "control outside window: {label} {rect:?}"
        );
        harness.get_by_label(label).click();
        // Apply pointer events before waiting for worker completion. A pending
        // request legitimately keeps repainting the loading spinner.
        harness.run_steps(2);
        let ctx = harness.ctx.clone();
        finish(&mut harness.state_mut().browser, &ctx);
        harness.run();
    }

    fn search(harness: &mut Harness<'_, ObjectUi>, query: &str) {
        harness
            .get_by_role_and_label(
                egui::accesskit::Role::TextInput,
                tr!(object_preview.find_infantry_type),
            )
            .click();
        harness.run();
        harness.key_press_modifiers(
            egui::Modifiers {
                ctrl: true,
                command: true,
                ..Default::default()
            },
            egui::Key::A,
        );
        harness.event(egui::Event::Text(query.into()));
        harness.run();
        assert_eq!(
            harness.state().browser.object_view.as_ref().unwrap().query,
            query
        );
    }

    fn infantry_label(catalog: &Catalog, id: &str) -> String {
        let name = if crate::i18n::selected_language() == crate::i18n::Language::Chinese {
            catalog.object_name_zh(id)
        } else {
            catalog.object_name(id)
        };
        format!("{name} · {id}")
    }

    fn choose_action(harness: &mut Harness<'_, ObjectUi>, action: &str) {
        harness
            .get_by_role_and_label(egui::accesskit::Role::ComboBox, tr!(common.actions))
            .click();
        harness.run();
        click(harness, action);
        let ctx = harness.ctx.clone();
        finish(&mut harness.state_mut().browser, &ctx);
        harness.run();
    }

    #[test]
    fn infantry_widgets_navigate_actions_recover_errors_and_restore_raw_frame_in_compact_ui() {
        // Synthetic records and encoded SHP bytes exercise production Browser UI
        // and worker inputs. These are CPU egui tests, not OS-input/GPU evidence.
        let (_fixture, catalog, source) = ui_fixture();
        for language in [
            crate::i18n::Language::Chinese,
            crate::i18n::Language::English,
        ] {
            let _language = crate::i18n::enter(language);
            for (size, ppp) in [([800., 600.], 1.), ([900., 600.], 1.), ([1024., 768.], 1.5)] {
                let mut harness = object_harness(&source, &catalog, size, ppp);
                click(&mut harness, tr!(object_preview.infantry_actions));
                assert!(harness.state().browser.object_view.is_some());
                search(&mut harness, "GI");
                click(&mut harness, &infantry_label(&catalog, "GI"));
                let ctx = harness.ctx.clone();
                drain(&mut harness.state_mut().browser, &ctx);
                harness.run();

                if harness
                    .query_by_label(
                        &harness
                            .state()
                            .browser
                            .displayed
                            .as_ref()
                            .unwrap()
                            .metadata
                            .name,
                    )
                    .is_none()
                {
                    harness.get_by_label(tr!(common.preview_settings)).click();
                    harness.run();
                }
                let browser = &harness.state().browser;
                let preview_top = harness
                    .get_by_label(tr!(common.preview_settings))
                    .rect()
                    .top();
                let canvas = browser.canvas_rect.unwrap();
                let preview_height = canvas.bottom() - preview_top;
                assert!(
                    canvas.height() >= 220.,
                    "{language:?} {size:?} {ppp}: {canvas:?}"
                );
                assert!(canvas.height() >= preview_height * 0.55);
                assert!(canvas.right() <= size[0] && canvas.bottom() <= size[1]);
                let back = harness
                    .get_by_role_and_label(
                        egui::accesskit::Role::Button,
                        tr!(common.resource_files),
                    )
                    .rect();
                assert!(harness.ctx.content_rect().contains_rect(back));
                assert!(back.width() >= 28. && back.height() >= 28.);
                assert!(
                    back.right() < canvas.left(),
                    "return control belongs in sidebar"
                );
                let before_facing = browser.object_view.as_ref().unwrap().facing;
                harness
                    .get_by_role_and_label(egui::accesskit::Role::Slider, tr!(common.facing))
                    .scroll_to_me();
                harness.run();
                let facing_rect = harness
                    .get_by_role_and_label(egui::accesskit::Role::Slider, tr!(common.facing))
                    .rect();
                assert!(harness.ctx.content_rect().contains_rect(facing_rect));
                harness
                    .get_by_role_and_label(egui::accesskit::Role::Slider, tr!(common.facing))
                    .click();
                harness.run_steps(2);
                drain(&mut harness.state_mut().browser, &ctx);
                harness.run();
                assert_ne!(
                    harness.state().browser.object_view.as_ref().unwrap().facing,
                    before_facing
                );
                choose_action(&mut harness, "Walk");
                assert!(harness.state().browser.error.is_none());
                assert_eq!(
                    harness
                        .state()
                        .browser
                        .displayed
                        .as_ref()
                        .unwrap()
                        .metadata
                        .index,
                    12
                );
                assert_eq!(harness.state().browser.manual_index, 7);
                for step in 1..=3 {
                    click(&mut harness, tr!(object_preview.next_action_frame));
                    drain(&mut harness.state_mut().browser, &ctx);
                    harness.run();
                    let browser = &harness.state().browser;
                    let canvas = browser.canvas_rect.unwrap();
                    assert!(canvas.height() >= 220., "action frame {step}: {canvas:?}");
                    assert!(canvas.height() >= preview_height * 0.55);
                    assert_eq!(browser.object_view.as_ref().unwrap().relative_frame, step);
                    assert_eq!(
                        browser.displayed.as_ref().unwrap().metadata.index,
                        12 + step
                    );
                }
                let physical_label = tr!(
                    object_preview.shp_file_frame_index_max_zero,
                    index = 15,
                    max = 15
                );
                click(&mut harness, tr!(common.source_palette));
                harness.get_by_label(&physical_label).scroll_to_me();
                harness.run();
                let expanded_canvas = harness.state().browser.canvas_rect.unwrap();
                assert!(
                    expanded_canvas.height() >= 220.,
                    "expanded metadata: {expanded_canvas:?}"
                );
                assert!(expanded_canvas.height() >= preview_height * 0.55);
                let physical_rect = harness.get_by_label(&physical_label).rect();
                assert!(physical_rect.top() >= preview_top);
                assert!(
                    physical_rect.left() >= harness.state().browser.canvas_rect.unwrap().right()
                );
                assert!(harness.query_by_label(tr!(common.next_frame)).is_none());
                assert!(harness.query_by_label(tr!(common.play)).is_none());

                // The declared action extends beyond the real file. Requesting
                // that record must expose the decode error and revoke old pixels.
                click(&mut harness, tr!(object_preview.next_action_frame));
                finish(&mut harness.state_mut().browser, &ctx);
                harness.run();
                assert!(
                    harness
                        .state()
                        .browser
                        .error
                        .as_deref()
                        .is_some_and(|error| {
                            error.contains(if language == crate::i18n::Language::Chinese {
                                "SHP 帧 16 越界"
                            } else {
                                "SHP frame 16 is out of range"
                            })
                        }),
                    "{:?}",
                    harness.state().browser.error
                );
                assert!(harness.state().browser.displayed.is_none());
                assert!(harness.state().browser.canvas_rect.is_none());
                click(&mut harness, tr!(common.retry_selected_asset));
                finish(&mut harness.state_mut().browser, &ctx);
                harness.run();
                assert!(harness.state().browser.error.is_some());
                assert!(harness.state().browser.displayed.is_none());
                click(&mut harness, tr!(object_preview.previous_action_frame));
                drain(&mut harness.state_mut().browser, &ctx);
                harness.run();
                assert_eq!(
                    harness
                        .state()
                        .browser
                        .displayed
                        .as_ref()
                        .unwrap()
                        .metadata
                        .index,
                    15
                );

                choose_action(&mut harness, "Crawl");
                assert_eq!(
                    harness.state().browser.error.as_deref(),
                    Some(tr!(object_preview.action_facing_frame_no_viewable_shp))
                );
                assert!(harness.state().browser.displayed.is_none());
                click(&mut harness, tr!(object_preview.next_action_frame));
                drain(&mut harness.state_mut().browser, &ctx);
                harness.run();
                assert_eq!(
                    harness
                        .state()
                        .browser
                        .displayed
                        .as_ref()
                        .unwrap()
                        .metadata
                        .index,
                    0
                );
                click(&mut harness, tr!(common.resource_files));
                drain(&mut harness.state_mut().browser, &ctx);
                harness.run();
                assert!(harness.state().browser.object_view.is_none());
                assert_eq!(
                    harness
                        .state()
                        .browser
                        .displayed
                        .as_ref()
                        .unwrap()
                        .metadata
                        .index,
                    7
                );
                assert_eq!(harness.state().browser.manual_index, 7);
            }
        }
    }

    #[test]
    fn infantry_list_virtualizes_scrolls_and_filters_without_stale_pixels() {
        let (_fixture, catalog, source) = ui_fixture();
        let mut harness = object_harness(&source, &catalog, [900., 600.], 1.);
        click(&mut harness, tr!(object_preview.infantry_actions));
        let count = harness
            .state()
            .browser
            .object_view
            .as_ref()
            .unwrap()
            .filtered
            .len();
        assert!(count >= 514);
        let rendered = harness.query_all_by_label_contains(" · P5").count();
        assert!(
            rendered > 0 && rendered < 32,
            "materialized {rendered} / {count} rows"
        );
        let list = harness.state().browser.list_rect.unwrap();
        harness.event(egui::Event::PointerMoved(list.center()));
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::vec2(0., -30_000.),
            modifiers: Default::default(),
        });
        harness.run();
        let last_id = catalog.object_types["Infantry"].last().unwrap();
        let last = infantry_label(&catalog, last_id);
        assert!(
            harness
                .state()
                .browser
                .list_rect
                .unwrap()
                .contains_rect(harness.get_by_label(&last).rect())
        );
        click(&mut harness, &last);
        let ctx = harness.ctx.clone();
        drain(&mut harness.state_mut().browser, &ctx);
        harness.run();
        assert_eq!(
            harness.state().browser.object_view.as_ref().unwrap().id,
            last_id.as_str()
        );
        search(&mut harness, "does-not-exist");
        assert!(
            harness
                .state()
                .browser
                .object_view
                .as_ref()
                .unwrap()
                .filtered
                .is_empty()
        );
        assert!(
            harness
                .query_by_label(tr!(common.no_matching_resources))
                .is_some()
        );
        assert_eq!(
            harness.state().browser.object_view.as_ref().unwrap().id,
            last_id.as_str()
        );
        assert!(harness.state().browser.displayed.is_some());
        search(&mut harness, "EMPTY");
        click(&mut harness, &infantry_label(&catalog, "EMPTY"));
        harness.run();
        assert!(
            harness
                .query_by_label(tr!(object_preview.infantry_type_no_viewable_shp_actions))
                .is_some()
        );
        assert!(harness.state().browser.error.is_some());
        assert!(harness.state().browser.displayed.is_none());
        search(&mut harness, "GI");
        click(&mut harness, &infantry_label(&catalog, "GI"));
        drain(&mut harness.state_mut().browser, &ctx);
        harness.run();
        assert!(harness.state().browser.error.is_none());
        assert!(harness.state().browser.displayed.is_some());
    }
    #[test]
    fn aircraft_picker_loads_rules_glb_parts_and_keeps_rules_identity() {
        let (fixture, catalog, source) = ui_fixture();
        let aircraft = catalog.aircraft_appearance("TESTAIR").unwrap();
        assert_eq!(aircraft.model_source, AircraftModelSource::Glb);
        assert_eq!(aircraft.model_file.as_deref(), Some("aircraft.glb"));
        let mut harness = object_harness(&source, &catalog, [960., 720.], 1.);
        click(&mut harness, tr!(object_preview.aircraft_models));
        assert!(harness.state().browser.aircraft_view.is_some());
        click(&mut harness, "Test Aircraft · TESTAIR · GLB");
        let ctx = harness.ctx.clone();
        finish(&mut harness.state_mut().browser, &ctx);
        harness.run();
        let browser = &harness.state().browser;
        assert_eq!(browser.aircraft_view.as_ref().unwrap().id, "TESTAIR");
        assert_eq!(browser.selection.as_ref().unwrap().name, "aircraft.glb");
        assert!(
            browser
                .view3d
                .as_ref()
                .and_then(view3d::View3d::active_game)
                .is_some(),
            "err={:?}, pending={}, selection={:?}, view={:?}",
            browser.error,
            browser.game_model_pending,
            browser.selection.as_ref().map(|s| (&s.name, s.kind)),
            browser.view3d.as_ref().map(|v| v.scene.model.is_some())
        );
        assert!(browser.error.is_none(), "{:?}", browser.error);
        assert!(fixture.0.join("aircraft.glb").is_file());
        assert!(
            harness
                .query_by_label(tr!(object_preview.manual_aircraft_pose_inspection))
                .is_some()
        );
        assert!(harness.query_by_label(tr!(common.primary_facing)).is_none());
        assert!(
            harness
                .query_by_label(tr!(common.secondary_facing))
                .is_some()
        );
        assert!(
            harness
                .query_by_label(tr!(object_preview.shadow_inspection_slope_id))
                .is_some()
        );
        assert_eq!(browser.aircraft_view.as_ref().unwrap().pose.ground_slope, 0);
        assert!(!view3d::aircraft_game_active(browser.view3d.as_ref()));
        let browser = &mut harness.state_mut().browser;
        browser.view3d.as_mut().unwrap().style = ra2_map_render::asset_preview3d::Style3d::Game;
        assert!(view3d::aircraft_game_active(browser.view3d.as_ref()));
        browser.view3d.as_mut().unwrap().style = ra2_map_render::asset_preview3d::Style3d::Studio;
        assert!(!view3d::aircraft_game_active(browser.view3d.as_ref()));
        browser.view3d.as_mut().unwrap().style = ra2_map_render::asset_preview3d::Style3d::Game;
        browser.set_game_model_mode(false);
        assert!(!view3d::aircraft_game_active(browser.view3d.as_ref()));
        browser.set_game_model_mode(true);
        browser.view3d.as_mut().unwrap().style = ra2_map_render::asset_preview3d::Style3d::Game;
        assert!(view3d::aircraft_game_active(browser.view3d.as_ref()));
    }
    #[test]
    fn aircraft_fit_uses_the_draw_pose_for_offset_geometry_in_both_projections() {
        use ra2_map_render::asset_preview3d::Style3d;
        use ra2_map_scene::preview_camera::{Bounds3, Projection};
        use vera20k_core::assets::model_file::{mul_matrix, test_glb::GlbBuilder};
        let (fixture, mut catalog, source) = ui_fixture();
        // This is the body-only fit regression. Shadow-inclusive placement has
        // its own independent indexed-geometry regression.
        Arc::make_mut(&mut catalog)
            .aircraft_appearances
            .get_mut("TESTAIR")
            .unwrap()
            .no_shadow = true;
        // Keep the published Rules identity but replace its model before mount:
        // a thin, asymmetric primitive below a translated ancestor. Rotation
        // must move its world-space center, not merely alter its lighting.
        let mut builder = GlbBuilder::default();
        let positions = builder.floats(&[0., 0., 0., 7., 0., 0., 0., 1., 0.5], "VEC3", 3);
        let bytes = builder.build(serde_json::json!({
            "scene":0,"scenes":[{"nodes":[0]}],
            "nodes":[{"translation":[14.,-3.,5.],"children":[1]},
                {"name":"body","mesh":0,"translation":[2.,1.,-1.]}],
            "meshes":[{"primitives":[{"attributes":{"POSITION":positions}}]}]
        }));
        std::fs::write(fixture.0.join("aircraft.glb"), bytes).unwrap();
        let mut harness = object_harness(&source, &catalog, [1000., 800.], 1.);
        click(&mut harness, tr!(object_preview.aircraft_models));
        click(&mut harness, "Test Aircraft · TESTAIR · GLB");
        harness.state_mut().browser.view3d.as_mut().unwrap().style = Style3d::Game;
        for projection in [Projection::Perspective, Projection::Orthographic] {
            for (facing, pitch, roll) in [(0, 0., 0.), (16384, 25., -20.), (40000, -18., 35.)] {
                let browser = &mut harness.state_mut().browser;
                let settings = &mut browser.aircraft_view.as_mut().unwrap().pose;
                settings.secondary_facing = facing;
                settings.pitch_degrees = pitch;
                settings.roll_degrees = roll;
                browser
                    .view3d
                    .as_mut()
                    .unwrap()
                    .camera
                    .set_projection(projection);
                harness.run();
                let browser = &harness.state().browser;
                let aircraft = browser
                    .aircraft_frame_state()
                    .0
                    .unwrap()
                    .matrices()
                    .unwrap();
                let view = browser.view3d.as_ref().unwrap();
                let model = view.scene.model.as_ref().unwrap();
                let local = model.game_instance_pose(0, None).unwrap().local_to_voxel;
                let draw = mul_matrix(&aircraft.viewport[0].to_cols_array(), &local);
                let columns = std::array::from_fn(|c| std::array::from_fn(|r| draw[c * 4 + r]));
                let expected = Bounds3::new([0.; 3], [7., 1., 0.5])
                    .unwrap()
                    .transformed(columns)
                    .unwrap();
                for (actual, wanted) in view.camera.target.into_iter().zip(expected.center()) {
                    assert!(
                        (actual - wanted).abs() < 0.001,
                        "camera framed unposed geometry: {projection:?}, {facing}, {pitch}/{roll}; target={:?}, expected={:?}",
                        view.camera.target,
                        expected.center()
                    );
                }
                let canvas = browser.canvas_rect.unwrap();
                let vp = view.camera.matrix(canvas.aspect_ratio(), expected);
                for point in expected.corners() {
                    let clip: [f32; 4] = std::array::from_fn(|row| {
                        vp[0][row] * point[0]
                            + vp[1][row] * point[1]
                            + vp[2][row] * point[2]
                            + vp[3][row]
                    });
                    assert!(
                        clip[3] > 0.
                            && clip[0].abs() <= clip[3] * 1.001
                            && clip[1].abs() <= clip[3] * 1.001
                            && clip[2] >= -0.001
                            && clip[2] <= clip[3] * 1.001,
                        "posed geometry clipped after Fit: {projection:?} {clip:?}"
                    );
                }
            }
        }
        // Style and active ART transitions must not reuse a cached Aircraft
        // transform after the renderer returns to the ordinary inspection path.
        harness.state_mut().browser.view3d.as_mut().unwrap().style = Style3d::Studio;
        harness.run();
        let browser = &harness.state().browser;
        assert!(browser.aircraft_frame_state().0.is_none());
        let view = browser.view3d.as_ref().unwrap();
        assert_eq!(view.camera.target, view.game_bounds().unwrap().center());
        harness.state_mut().browser.view3d.as_mut().unwrap().style = Style3d::Game;
        harness.run();
        let target = harness
            .state()
            .browser
            .view3d
            .as_ref()
            .unwrap()
            .camera
            .target;
        click(&mut harness, tr!(common.fit_view));
        assert_eq!(
            harness
                .state()
                .browser
                .view3d
                .as_ref()
                .unwrap()
                .camera
                .target,
            target
        );
    }

    #[test]
    #[cfg(feature = "smoke-test")]
    fn aircraft_frame_state_preserves_ground_defaults_and_applies_type_shadow_gates() {
        use ra2_map_render::asset_preview3d::Style3d;
        use vera20k_core::rules::locomotor_type::LocomotorKind;
        let (_fixture, catalog, source) = ui_fixture();
        let mut harness = object_harness(&source, &catalog, [960., 720.], 1.);
        let ctx = harness.ctx.clone();
        let browser = &mut harness.state_mut().browser;
        browser.smoke_aircraft_choose(true).unwrap().unwrap();
        finish(browser, &ctx);
        browser.view3d.as_mut().unwrap().style = Style3d::Game;
        for (locomotor, no_shadow, considered, expected) in [
            (LocomotorKind::Fly, false, true, true),
            (LocomotorKind::Fly, true, true, false),
            (LocomotorKind::Rocket, false, true, true),
            (LocomotorKind::Rocket, true, true, false),
            (LocomotorKind::Fly, false, false, true),
            (LocomotorKind::Rocket, false, false, true),
            (LocomotorKind::Drive, false, true, false),
            (LocomotorKind::Jumpjet, false, true, false),
        ] {
            let mut changed = (*catalog).clone();
            let appearance = changed.aircraft_appearances.get_mut("TESTAIR").unwrap();
            appearance.locomotor = locomotor;
            appearance.no_shadow = no_shadow;
            appearance.considered_aircraft = considered;
            browser.applied_objects.as_mut().unwrap().catalog = Arc::new(changed);
            let (pose, shadows) = browser.aircraft_frame_state();
            assert!(pose.is_some());
            assert_eq!(
                shadows, expected,
                "{locomotor:?} no_shadow={no_shadow} considered={considered}"
            );
            assert_eq!(pose.unwrap().considered_aircraft, considered);
        }
        // An ordinary ground ART model must not inherit Aircraft fail-closed.
        let aircraft = browser.aircraft_view.take();
        let (pose, shadows) = browser.aircraft_frame_state();
        assert!(pose.is_none());
        assert!(shadows);
        browser.aircraft_view = aircraft;
        browser.aircraft_view.as_mut().unwrap().id = "unknown-type".into();
        let (pose, shadows) = browser.aircraft_frame_state();
        assert!(pose.is_none());
        assert!(!shadows, "Aircraft identity loss must fail closed");
        browser.aircraft_view.as_mut().unwrap().id = "TESTAIR".into();
        browser.view3d.as_mut().unwrap().style = Style3d::Studio;
        let (pose, shadows) = browser.aircraft_frame_state();
        assert!(pose.is_none());
        assert!(shadows, "Studio is not an Aircraft Game draw");
    }

    #[test]
    #[cfg(feature = "smoke-test")]
    fn aircraft_native_probe_reads_glb_geometry_instead_of_voxel_placeholders() {
        let (_fixture, catalog, source) = ui_fixture();
        let mut harness = object_harness(&source, &catalog, [1000., 800.], 1.);
        let selected = harness
            .state_mut()
            .browser
            .smoke_aircraft_choose(true)
            .unwrap()
            .unwrap();
        let ctx = harness.ctx.clone();
        finish(&mut harness.state_mut().browser, &ctx);
        harness.run();
        let browser = &mut harness.state_mut().browser;
        let view = browser.view3d.as_ref().unwrap();
        assert!(view.scene.parts.iter().all(|part| part.vertices.is_empty()));
        assert!(view.scene.model.is_some());
        assert!(browser.smoke_aircraft_probe(&selected).unwrap().is_some());
        browser
            .view3d
            .as_mut()
            .unwrap()
            .game
            .as_mut()
            .unwrap()
            .visible
            .fill(false);
        assert!(
            browser.smoke_aircraft_probe(&selected).is_err(),
            "no visible Model geometry must still fail the smoke gate"
        );
    }

    #[test]
    #[cfg(feature = "smoke-test")]
    fn aircraft_native_smoke_reads_the_published_catalog_registry() {
        let (_fixture, catalog, source) = ui_fixture();
        assert!(catalog.object_types.contains_key("Aircraft"));
        let mut harness = object_harness(&source, &catalog, [960., 720.], 1.);
        let selected = harness
            .state_mut()
            .browser
            .smoke_aircraft_choose(true)
            .unwrap()
            .unwrap();
        assert_eq!(selected["rules_id"], "TESTAIR");
        assert_eq!(selected["catalog_registry"], "AircraftTypes");
        assert_eq!(
            harness.state().browser.aircraft_view.as_ref().unwrap().id,
            "TESTAIR"
        );
    }

    #[test]
    fn aircraft_catalog_replacement_revokes_pending_and_displayed_models() {
        let (_fixture, catalog, source) = ui_fixture();
        let mut harness = object_harness(&source, &catalog, [960., 720.], 1.);
        let ctx = harness.ctx.clone();
        click(&mut harness, tr!(object_preview.aircraft_models));
        click(&mut harness, "Test Aircraft · TESTAIR · GLB");
        let browser = &mut harness.state_mut().browser;
        assert!(browser.view3d.as_ref().unwrap().active_game().is_some());
        // A new Catalog Arc denotes a freshly published map even at the same VFS.
        browser.set_applied_objects(Some((source.clone(), Arc::new((*catalog).clone()))));
        assert!(browser.aircraft_view.is_none());
        assert!(browser.view3d.is_none());
        assert!(browser.selection.is_none());
        assert!(browser.selection3d.is_none());
        assert!(browser.request_id.is_none());
        assert!(!browser.game_model_pending);
        browser.enter_aircraft_mode();
        browser.aircraft_view.as_mut().unwrap().id = "TESTAIR".into();
        let view = browser.aircraft_view.take();
        browser.select_at("aircraft.glb".into(), AssetKind::Model, 0);
        browser.aircraft_view = view;
        assert!(browser.request_id.is_some());
        browser.set_applied_objects(None);
        finish(browser, &ctx);
        assert!(browser.aircraft_view.is_none());
        assert!(
            browser.view3d.is_none(),
            "late worker output republished stale geometry"
        );
        assert!(browser.selection.is_none());
    }

    #[test]
    fn aircraft_missing_model_keeps_search_and_recovers_across_modes() {
        let (_fixture, catalog, source) = ui_fixture();
        let mut harness = object_harness(&source, &catalog, [800., 600.], 1.5);
        let ctx = harness.ctx.clone();
        click(&mut harness, tr!(object_preview.aircraft_models));
        click(&mut harness, "Test Aircraft · TESTAIR · GLB");
        // Retain the same search while switching from a valid model to a missing one.
        harness
            .state_mut()
            .browser
            .aircraft_view
            .as_mut()
            .unwrap()
            .query = "AIR".into();
        harness.run();
        click(
            &mut harness,
            &format!(
                "Missing Aircraft · MISSINGAIR · {}",
                tr!(object_preview.model_missing)
            ),
        );
        let browser = &harness.state().browser;
        let view = browser.aircraft_view.as_ref().unwrap();
        assert_eq!(view.query, "AIR");
        assert_eq!(view.id, "MISSINGAIR");
        assert!(browser.error.is_some());
        assert!(browser.view3d.is_none());
        assert!(browser.selection.is_none());
        assert!(browser.request_id.is_none());
        click(&mut harness, "Test Aircraft · TESTAIR · GLB");
        assert!(harness.state().browser.error.is_none());
        assert!(
            harness
                .state()
                .browser
                .view3d
                .as_ref()
                .unwrap()
                .active_game()
                .is_some()
        );
        click(&mut harness, tr!(object_preview.infantry_actions));
        assert!(harness.state().browser.aircraft_view.is_none());
        assert!(harness.state().browser.view3d.is_none());
        click(&mut harness, tr!(object_preview.aircraft_models));
        assert!(harness.state().browser.object_view.is_none());
        click(&mut harness, "Test Aircraft · TESTAIR · GLB");
        let browser = &mut harness.state_mut().browser;
        browser.open_name("gi.shp".into(), 0);
        drain(browser, &ctx);
        assert!(browser.aircraft_view.is_none());
        assert!(browser.view3d.is_none());
        assert!(browser.displayed.is_some());
    }
}
