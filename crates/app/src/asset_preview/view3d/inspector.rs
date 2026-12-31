//! Inspector widgets collect changes before the viewport reads the current scene.
use super::*;
use crate::asset_preview::scene_controls::{
    CameraOperation as CameraOp, PlaybackOperation as Playback, Settings,
};
use ra2_map_scene::preview_camera::Preset;

enum ModelAction {
    ShowRaw,
    ShowArt,
    ApplyAircraftPose,
}

enum LoadRequest {
    Dependencies,
    Art,
}

/// Actions which can change the scene are applied after all widgets have
/// finished reading it, even when a dependency request drops the old view.
#[derive(Default)]
pub(super) struct InspectorActions {
    camera: Vec<CameraOp>,
    settings: Option<Settings>,
    model: Option<ModelAction>,
    load: Option<LoadRequest>,
    playback: Option<Playback>,
    pub(super) export: bool,
}

impl Browser {
    pub(super) fn show_model_inspector(
        &mut self,
        ui: &mut egui::Ui,
        kind: SceneKind,
        aircraft: bool,
    ) -> InspectorActions {
        let mut actions = InspectorActions::default();
        egui::ScrollArea::vertical()
            .id_salt("model-inspector")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.inspector_contents(ui, kind, aircraft, &mut actions)
            });
        actions
    }

    fn inspector_contents(
        &mut self,
        ui: &mut egui::Ui,
        kind: SceneKind,
        aircraft: bool,
        actions: &mut InspectorActions,
    ) {
        let mut settings = self.view3d.as_ref().map(View3d::inspection_settings);
        if let (Some(view), Some(settings)) = (&self.view3d, &mut settings) {
            view.style_controls(ui, settings, kind, aircraft, actions);
            let can_export = !self.exporter.busy()
                && self.renderer3d.is_some()
                && !self.game_model_pending()
                && view.bounds().is_some();
            actions.camera_controls(ui, can_export);
        }
        let status = if self.exporter.busy() {
            tr!(common.exporting)
        } else {
            self.export_status.as_deref().unwrap_or_default()
        };
        layout::status_line(ui, status);
        actions.playback = self.model_playback_controls(ui, kind);

        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if self.aircraft_inspector(ui) {
            actions.model = Some(ModelAction::ApplyAircraftPose);
        }
        ui.spacing_mut().slider_width = (ui.available_width() * 0.22).clamp(48., 100.);
        egui::CollapsingHeader::new(tr!(model.model_dependencies))
            .id_salt("model-dependencies")
            .show(ui, |ui| match kind {
                SceneKind::Voxel => self.voxel_dependencies(ui, actions),
                SceneKind::RawGlb | SceneKind::Art => {
                    self.model_dependencies(ui, kind, aircraft, actions)
                }
            });
        if let Some(error) = &self.error {
            ui.colored_label(theme::ERROR, error);
        }
        let (Some(view), Some(mut settings)) = (&mut self.view3d, settings) else {
            ui.label(if self.request_id.is_some() {
                tr!(model.preparing_live_3d_geometry)
            } else {
                tr!(model.model_not_ready_adjust_dependencies_reload)
            });
            return;
        };
        if kind == SceneKind::Art && !aircraft && view.game_ground_ui(ui) {
            view.fit_dirty = true;
        }
        actions.background_controls(ui, &mut settings);
        if view.parts_and_lighting(ui, &mut settings, kind) {
            self.playing = false;
            self.presented_at = Instant::now();
        }
        if settings != view.inspection_settings() {
            actions.settings = Some(settings);
        }
        view.scene_diagnostics(ui, kind);
        // Allow for fractional rounding below the last diagnostic.
        ui.add_space(4.);
    }

    pub(super) fn apply_model_actions(&mut self, actions: &InspectorActions, aircraft: bool) {
        if let Some(view) = &mut self.view3d {
            // Explicit presets use Aircraft coordinates whenever ART is active.
            // Merely changing the lighting preserves the current orbit.
            let aircraft_camera = aircraft && view.active_game().is_some();
            for command in &actions.camera {
                view.inspection_camera_command(command, aircraft_camera);
            }
            if let Some(settings) = &actions.settings
                && let Err(error) = view.publish_inspection_settings(settings)
            {
                self.error = Some(format!("{error:#}"));
            }
        }
        match actions.model {
            Some(ModelAction::ShowRaw) => self.set_game_model_mode(false),
            Some(ModelAction::ShowArt) => self.set_game_model_mode(true),
            Some(ModelAction::ApplyAircraftPose) => {
                self.set_game_model_mode(true);
                if let Some(view) = &mut self.view3d {
                    view.style = Style3d::Game;
                    view.aircraft_game_camera();
                }
            }
            None => {}
        }
        match actions.load {
            Some(LoadRequest::Art) => self.request_game_model(),
            Some(LoadRequest::Dependencies) => {
                let configuration = self.scene_dependency_configuration();
                if let Err(error) = self.reload_scene_dependencies(&configuration) {
                    self.error = Some(format!("{error:#}"));
                }
            }
            None => {}
        }
        if let Some(operation) = &actions.playback
            && let Err(error) = self.publish_voxel_playback(operation)
        {
            self.error = Some(format!("{error:#}"));
        }
    }

    fn model_playback_controls(&mut self, ui: &mut egui::Ui, kind: SceneKind) -> Option<Playback> {
        let view = self.view3d.as_mut()?;
        match kind {
            SceneKind::Art => view.game_timeline(
                ui,
                &mut self.playing,
                &mut self.preferences.fps,
                &mut self.presented_at,
            ),
            SceneKind::RawGlb => {
                ui.scope(|ui| {
                    ui.spacing_mut().slider_width = (ui.available_width() * 0.18).clamp(48., 100.);
                    view.model_timeline(ui, &mut self.playing, &mut self.presented_at);
                });
            }
            SceneKind::Voxel => return view.voxel_timeline(ui, self.playing, self.preferences.fps),
        }
        None
    }

    fn model_dependencies(
        &mut self,
        ui: &mut egui::Ui,
        kind: SceneKind,
        aircraft: bool,
        actions: &mut InspectorActions,
    ) {
        let game_active = kind == SceneKind::Art;
        let game_model_pending = self.game_model_pending();
        let bound = aircraft || self.mode.vehicle().is_some();
        theme::check(
            ui,
            &mut self.options3d.model_sidecars,
            tr!(model.load_matching_model_textures),
        );
        ui.horizontal_wrapped(|ui| {
            if ui
                .selectable_label(!game_active, tr!(model.raw_glb))
                .clicked()
            {
                actions.model = Some(ModelAction::ShowRaw);
            }
            let loaded_game = self.view3d.as_ref().is_some_and(|view| view.game.is_some());
            if ui
                .add_enabled(
                    loaded_game,
                    egui::Button::new(tr!(model.art_declaration_inspection)).selected(game_active),
                )
                .clicked()
            {
                actions.model = Some(ModelAction::ShowArt);
            }
        });
        if !game_active {
            ui.small(tr!(model.raw_glb_nodes_units_art_model));
        }
        let label = ui.label(tr!(model.art_section));
        let width = ui.available_width().min(240.);
        ui.add_enabled(
            !bound,
            egui::TextEdit::singleline(&mut self.options3d.art_section).desired_width(width),
        )
        .labelled_by(label.id);
        if bound {
            ui.small(tr!(model.art_declaration_bound_current_rules_type));
        }

        if ui
            .add_enabled(
                !game_model_pending && !self.options3d.art_section.trim().is_empty(),
                egui::Button::new(tr!(model.inspect_art_declaration)),
            )
            .clicked()
        {
            actions.load = Some(LoadRequest::Art);
        }
        layout::status_line(
            ui,
            if game_model_pending {
                tr!(model.reading_art_declaration)
            } else {
                ""
            },
        );
        if ui
            .add_enabled(
                !game_model_pending,
                egui::Button::new(tr!(model.reload_model)),
            )
            .clicked()
        {
            if !game_active {
                actions.load = Some(LoadRequest::Dependencies);
            } else if let Some(game) = self
                .view3d
                .as_ref()
                .and_then(|view| view.scene.model.as_ref())
                .and_then(|model| model.game.as_ref())
            {
                self.options3d.art_section.clone_from(&game.art_section);
                actions.load = Some(LoadRequest::Art);
            }
        }
    }

    fn voxel_dependencies(&mut self, ui: &mut egui::Ui, actions: &mut InspectorActions) {
        if self.mode.aircraft().is_some() {
            ui.small(tr!(model.vxl_hva_use_actual_rules_bindings));
        } else {
            if theme::check(
                ui,
                &mut self.options3d.companions,
                tr!(model.attach_same_name_turret_barrel),
            )
            .changed()
            {
                actions.load = Some(LoadRequest::Dependencies);
            }
            ui.small(tr!(model.same_name_parts_share_their_origins));
            dependency_name(
                ui,
                "HVA",
                &mut self.options3d.hva,
                tr!(model.leave_blank_match_hva_automatically),
            );
        }
        dependency_name(ui, "VPL", &mut self.options3d.vpl, "voxels.vpl");
        if ui.button(tr!(model.reload_model)).clicked() {
            actions.load = Some(LoadRequest::Dependencies);
        }
    }
}

fn dependency_name(ui: &mut egui::Ui, label: &str, value: &mut String, hint: &str) {
    ui.horizontal(|ui| {
        ui.label(label);
        let width = ui.available_width().min(240.);
        ui.add(
            egui::TextEdit::singleline(value)
                .char_limit(256)
                .hint_text(hint)
                .desired_width(width),
        );
    });
}

impl View3d {
    fn voxel_timeline(&self, ui: &mut egui::Ui, playing: bool, mut fps: f32) -> Option<Playback> {
        let mut operation = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().slider_width = (ui.available_width() * 0.18).clamp(48., 100.);
            ui.label("HVA")
                .on_hover_text(tr!(model.hva_contains_no_playback_rate_using));
            let max = self.scene.frame_count.saturating_sub(1);
            if ui
                .add_enabled(
                    self.frame > 0,
                    egui::Button::new(tr!(common.previous_frame)),
                )
                .clicked()
            {
                operation = Some(Playback::Previous);
            }
            let mut frame = self.frame;
            if ui
                .add(egui::Slider::new(&mut frame, 0..=max).text(tr!(common.frame)))
                .changed()
            {
                operation = Some(Playback::Seek {
                    frame: frame as u32,
                });
            }
            if ui
                .add_enabled(self.frame < max, egui::Button::new(tr!(common.next_frame)))
                .clicked()
            {
                operation = Some(Playback::Next);
            }
            if ui
                .add_enabled(
                    max > 0,
                    egui::Button::new(if playing {
                        tr!(common.pause)
                    } else {
                        tr!(common.play)
                    }),
                )
                .clicked()
            {
                operation = Some(if playing {
                    Playback::Pause
                } else {
                    Playback::Play
                });
            }

            if ui
                .add(
                    egui::DragValue::new(&mut fps)
                        .range(1. ..=30.)
                        .suffix(" fps"),
                )
                .changed()
            {
                operation = Some(Playback::Configure { fps });
            }
        });
        operation
    }

    fn style_controls(
        &self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        kind: SceneKind,
        aircraft: bool,
        actions: &mut InspectorActions,
    ) {
        let is_model = kind != SceneKind::Voxel;
        let game_style_available = match kind {
            SceneKind::Voxel => !self.scene.vpl.is_empty(),
            SceneKind::RawGlb => false,
            SceneKind::Art => true,
        };
        if settings.style == Style3d::Game && kind == SceneKind::RawGlb {
            settings.style = Style3d::Studio;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(game_style_available, |ui| {
                let response = ui.selectable_value(
                    &mut settings.style,
                    Style3d::Game,
                    if is_model {
                        tr!(model.game_lighting)
                    } else {
                        tr!(model.game_color_tables)
                    },
                );
                if is_model {
                    response.on_hover_text(if aircraft {
                        tr!(model.use_engine_model_lighting_aircraft_panel)
                    } else {
                        tr!(model.uses_engine_ground_unit_lighting)
                    });
                }
            });
            for (style, label) in [
                (Style3d::Studio, tr!(model.studio)),
                (Style3d::Unlit, tr!(model.unlit)),
                (Style3d::Normals, tr!(model.geometry_normals)),
            ] {
                ui.selectable_value(&mut settings.style, style, label);
            }

            let mut projection = self.camera.projection();
            ui.selectable_value(
                &mut projection,
                Projection::Perspective,
                tr!(model.perspective),
            );
            ui.selectable_value(
                &mut projection,
                Projection::Orthographic,
                tr!(model.orthographic),
            );

            if projection != self.camera.projection() {
                actions.camera.push(CameraOp::Projection { projection });
            }
        })
        .response
        .on_hover_text(tr!(model.render_view));
    }

    /// Returns true when a manual ART part seek should pause playback.
    fn parts_and_lighting(
        &mut self,
        ui: &mut egui::Ui,
        settings: &mut Settings,
        kind: SceneKind,
    ) -> bool {
        egui::CollapsingHeader::new(tr!(model.parts_inspection_lighting))
            .id_salt("model-parts-lighting")
            .show(ui, |ui| {
                // Give each non-wrapping slider a full row within the inspector.
                if kind == SceneKind::Voxel {
                    let mut yaw = self.turret_yaw;
                    let mut pitch = self.barrel_pitch;
                    ui.add(egui::Slider::new(&mut yaw, -180. ..=180.).text(tr!(model.turret_yaw)));
                    ui.add(
                        egui::Slider::new(&mut pitch, -45. ..=75.).text(tr!(model.barrel_pitch)),
                    );
                    let _ = self.inspection_voxel_pose(self.frame, yaw, pitch);
                }

                self.remap_controls(ui);
                studio_lighting(ui, settings);
                if kind == SceneKind::Art {
                    return self.game_parts_ui(ui);
                }
                self.raw_parts(ui);
                false
            })
            .body_returned
            .unwrap_or(false)
    }

    fn remap_controls(&mut self, ui: &mut egui::Ui) {
        let mut remap_enabled = self.remap_enabled;
        let mut hsv = self.remap;
        ui.horizontal_wrapped(|ui| {
            theme::check(ui, &mut remap_enabled, tr!(model.team_color_inspection));
        });
        ui.add_enabled_ui(remap_enabled, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (value, label) in hsv.iter_mut().zip(["H", "S", "V"]) {
                    ui.add(egui::DragValue::new(value).range(0..=255).prefix(label));
                }
            });
        });
        self.inspection_remap(remap_enabled, hsv);
    }

    fn raw_parts(&mut self, ui: &mut egui::Ui) {
        let mut part_change = None;
        for (index, part) in self.scene.parts.iter().enumerate() {
            let (vertices, triangles) = if let Some(model) = &self.scene.model {
                let instance = &model.instances[index];
                let mesh = &model.model.meshes[instance.mesh].primitives[instance.primitive];
                (mesh.positions.len(), mesh.indices.len() / 3)
            } else {
                (part.vertices.len(), part.indices.len() / 3)
            };
            let details = tr!(
                model.vertices_vertices_triangles_triangles,
                vertices = vertices,
                triangles = triangles,
            );
            let mut visible = self.visible[index];
            if theme::check(ui, &mut visible, &part.name)
                .on_hover_text(details)
                .changed()
            {
                part_change = Some((index, visible));
            }
        }
        if let Some((index, visible)) = part_change {
            let _ = self.inspection_part(index, visible);
        }
    }

    fn scene_diagnostics(&self, ui: &mut egui::Ui, kind: SceneKind) {
        egui::CollapsingHeader::new(tr!(model.model_sources_diagnostics))
            .id_salt("model-diagnostics")
            .show(ui, |ui| {
                ui.label(&self.scene.name);
                ui.small(match kind {
                    SceneKind::Art => tr!(model.inspects_art_declaration_named_parts_does),
                    SceneKind::RawGlb => tr!(model.glb_materials_nodes),
                    SceneKind::Voxel => tr!(model.live_geometry_inspection_not_pixel_exact),
                });
                ui.label(&self.scene.source);
                if let Some(model) = &self.scene.model {
                    self.model_diagnostics(ui, model, kind == SceneKind::Art);
                } else {
                    ui.label(tr!(
                        model.parts_parts_voxels_voxels_bytes_bytes,
                        parts = self.scene.parts.len(),
                        voxels = self.scene.voxel_count,
                        bytes = self.scene.geometry_bytes,
                    ));
                }
                for dependency in &self.scene.dependencies {
                    ui.label(tr!(
                        model.name_source_bytes_bytes,
                        name = dependency.name,
                        source = dependency.source,
                        bytes = dependency.bytes,
                    ));
                }
                for warning in &self.scene.warnings {
                    ui.colored_label(theme::ACCENT, warning.to_string());
                }
            });
    }

    fn model_diagnostics(
        &self,
        ui: &mut egui::Ui,
        model: &preview::model3d::ModelScene3d,
        game_active: bool,
    ) {
        if game_active && let Some(game) = &model.game {
            ui.label(format!("{} [{}]", game.art_root, game.art_section));
            ui.label(format!(
                "Model={} · ModelSize={} leptons",
                game.declaration.file, game.declaration.size
            ));
            if let Some([x, y]) = game.declaration.voxels {
                ui.label(format!("ModelVoxels={x},{y}"));
            }
            ui.small(tr!(model.model_size_scales_model_using_body));
        }
        ui.label(tr!(
            model.instances_instances_meshes_meshes_materials,
            instances = if game_active {
                model.game.as_ref().map_or(0, |game| game.instances.len())
            } else {
                model.instances.len()
            },
            meshes = model.model.meshes.len(),
            materials = model.model.materials.len(),
            images = model.model.images.len(),
            clips = model.clips.len(),
        ));
        ui.label(tr!(
            model.bytes_geometry_bytes_budget_request_budget,
            bytes = self.scene.geometry_bytes,
            budget = model.memory_bytes,
        ));
        for (channel, texture) in [
            (tr!(model.base_rgb), &model.sidecars.base_color),
            (tr!(model.normal_linear), &model.sidecars.normals),
            (tr!(model.mask_linear), &model.sidecars.mask),
        ] {
            if let Some(texture) = texture {
                ui.label(format!(
                    "{channel} · {} · {}×{} · {}",
                    texture.name, texture.image.width, texture.image.height, texture.source
                ));
            }
        }
    }
}

fn studio_lighting(ui: &mut egui::Ui, settings: &mut Settings) {
    ui.add_enabled_ui(settings.style == Style3d::Studio, |ui| {
        ui.add(
            egui::Slider::new(&mut settings.light_angle_degrees, -180. ..=180.)
                .text(tr!(model.light_direction)),
        );
        ui.add(
            egui::Slider::new(&mut settings.light_intensity, 0. ..=2.)
                .text(tr!(model.main_light_intensity)),
        );
        ui.add(egui::Slider::new(&mut settings.ambient, 0. ..=1.).text(tr!(model.ambient_light)));
    });
}

impl InspectorActions {
    fn camera_controls(&mut self, ui: &mut egui::Ui, can_export: bool) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr!(common.fit_view)).clicked() {
                self.camera.push(CameraOp::Fit);
            }
            if ui.button(tr!(model.reset_camera)).clicked() {
                self.camera.push(CameraOp::Reset);
            }
            self.preset_buttons(
                ui,
                &[
                    (Preset::Game, tr!(model.game_view)),
                    (Preset::Isometric, tr!(model.isometric)),
                ],
            );
            self.export = ui
                .add_enabled(can_export, egui::Button::new(tr!(model.export_3d_view_png)))
                .on_hover_text(tr!(model.exports_current_viewport_including))
                .clicked();
        })
        .response
        .on_hover_text(tr!(model.drag_orbit_right_drag_shift_drag));
    }

    fn preset_buttons(&mut self, ui: &mut egui::Ui, presets: &[(Preset, &str)]) {
        for &(preset, label) in presets {
            if ui.button(label).clicked() {
                self.camera.push(CameraOp::Preset { preset });
            }
        }
    }

    fn background_controls(&mut self, ui: &mut egui::Ui, settings: &mut Settings) {
        egui::CollapsingHeader::new(tr!(model.camera_presets_background))
            .id_salt("model-camera-presets")
            .show(ui, |ui| {
                // Keep overlays off the compact, always-visible camera row.
                ui.horizontal_wrapped(|ui| {
                    theme::check(ui, &mut settings.grid, tr!(model.ground_grid));
                    theme::check(ui, &mut settings.axes, tr!(model.axes));
                });
                ui.horizontal_wrapped(|ui| {
                    self.preset_buttons(
                        ui,
                        &[
                            (Preset::Front, tr!(model.front)),
                            (Preset::Back, tr!(model.back)),
                            (Preset::Left, tr!(model.left)),
                            (Preset::Right, tr!(model.right)),
                            (Preset::Top, tr!(model.top)),
                        ],
                    );
                    ui.label(tr!(model.background));
                    ui.selectable_value(
                        &mut settings.background_rgba,
                        [0.055, 0.065, 0.08, 1.],
                        tr!(model.dark),
                    );
                    ui.selectable_value(
                        &mut settings.background_rgba,
                        [0.85, 0.87, 0.9, 1.],
                        tr!(model.light),
                    );
                    ui.selectable_value(
                        &mut settings.background_rgba,
                        [0.; 4],
                        tr!(model.transparent),
                    );
                });
            });
    }
}
