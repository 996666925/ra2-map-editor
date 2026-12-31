//! Live geometry viewport; orbit/pose changes never reparse or remount resources.
use super::scene_controls::{
    CameraOperation as CameraOp, Preset as CameraPreset, Projection as CameraProjection,
    Style as InspectionStyle,
};
use super::*;
use ra2_map_assets::preview::scene3d::{Scene3d, Selection3d};
use ra2_map_render::asset_preview3d::{Frame3d, Renderer3d, Style3d, part_matrix, role_matrix};
use ra2_map_scene::preview_camera::{Bounds3, OrbitCamera, Preset, Projection};

pub(super) fn aircraft_game_active(view: Option<&View3d>) -> bool {
    view.is_some_and(|view| view.style == Style3d::Game && view.active_game().is_some())
}

#[cfg(test)]
#[derive(Clone, Copy)]
struct LayoutRects3d {
    preview: egui::Rect,
    inspector: egui::Rect,
}

#[cfg(test)]
#[path = "view3d_layout_tests.rs"]
mod layout_tests;

pub(super) struct Options3d {
    pub companions: bool,
    pub hva: String,
    pub vpl: String,
    pub model_sidecars: bool,
    pub art_section: String,
}
impl Default for Options3d {
    fn default() -> Self {
        Self {
            companions: true,
            hva: String::new(),
            vpl: String::new(),
            model_sidecars: true,
            art_section: String::new(),
        }
    }
}

pub(super) struct View3d {
    pub scene: Arc<Scene3d>,
    pub camera: OrbitCamera,
    pub frame: usize,
    pub model_clip: Option<usize>,
    pub model_seconds: f32,
    pub model_speed: f32,
    pub visible: Vec<bool>,
    pub game: Option<super::game_model3d::GameView3d>,
    pub style: Style3d,
    pub turret_yaw: f32,
    pub barrel_pitch: f32,
    pub grid: bool,
    pub axes: bool,
    pub background: [f32; 4],
    pub remap_enabled: bool,
    pub remap: [u8; 3],
    pub light_angle: f32,
    pub light_intensity: f32,
    pub ambient: f32,
    pub auto_fit: bool,
    fit_dirty: bool,
    last_aspect: f32,
    last_fit_bounds: Option<Bounds3>,
}
impl View3d {
    pub fn new(scene: Arc<Scene3d>) -> Self {
        let visible = vec![true; scene.parts.len()];
        Self {
            scene,
            camera: OrbitCamera::default(),
            frame: 0,
            model_clip: None,
            model_seconds: 0.,
            model_speed: 1.,
            visible,
            game: None,
            style: Style3d::Studio,
            turret_yaw: 0.,
            barrel_pitch: 0.,
            grid: true,
            axes: true,
            background: [0.055, 0.065, 0.08, 1.],
            remap_enabled: false,
            remap: [0, 255, 230],
            light_angle: -55.,
            light_intensity: 1.,
            ambient: 0.25,
            auto_fit: true,
            fit_dirty: true,
            last_aspect: 0.,
            last_fit_bounds: None,
        }
    }

    /// Aircraft matrices are relative to the complete default native draw
    /// basis, which includes default facing. The generic raw-voxel camera only
    /// follows the camera factor and would view this shadow plane obliquely.
    pub(super) fn aircraft_game_camera(&mut self) {
        let basis = ra2_map_voxel::vxl_raster::body_draw_matrix(&Default::default());
        let back = glam::Vec3::new(basis.x_axis.z, basis.y_axis.z, basis.z_axis.z).normalize();
        self.camera.yaw = back.y.atan2(back.x);
        self.camera.pitch = back.z.asin();
        self.reset_model_fit();
    }

    pub(super) fn reset_model_fit(&mut self) {
        self.auto_fit = true;
        self.fit_dirty = true;
        self.last_fit_bounds = None;
    }

    pub(super) fn animation_bounds(
        &self,
        aircraft: Option<preview::model3d::ModelAircraftPose3d>,
        model_shadows: bool,
    ) -> Option<Bounds3> {
        if self.active_game().is_some() {
            let body = self.game_fit_envelope_with_aircraft(aircraft)?;
            return self.with_aircraft_shadow_bounds(Some(body), aircraft, model_shadows);
        }
        if self.scene.model.is_some() {
            if self.model_clip.is_none() {
                return self.bounds();
            }
            return self.model_animation_bounds();
        }
        let mut combined: Option<Bounds3> = None;
        for (index, part) in self.scene.parts.iter().enumerate() {
            if !self.visible.get(index).copied().unwrap_or(false) {
                continue;
            }
            let Some((lo, hi)) = part.animation_bounds else {
                continue;
            };
            let matrix = role_matrix(
                part.role,
                self.turret_yaw.to_radians(),
                self.barrel_pitch.to_radians(),
            );
            let bounds = Bounds3::new(lo, hi)?.transformed(matrix)?;
            combined = Some(if let Some(old) = combined {
                old.union(bounds)?
            } else {
                bounds
            });
        }
        combined
    }

    fn with_aircraft_shadow_bounds(
        &self,
        body: Option<Bounds3>,
        aircraft: Option<preview::model3d::ModelAircraftPose3d>,
        model_shadows: bool,
    ) -> Option<Bounds3> {
        if self.style == Style3d::Game
            && model_shadows
            && let Some(aircraft) = aircraft
            && let Some(shadow) = self.game_aircraft_shadow_bounds(aircraft).ok()?
        {
            return body.map_or(Some(shadow), |body| body.union(shadow));
        }
        body
    }

    pub(super) fn frame_bounds_with_aircraft(
        &self,
        aircraft: Option<preview::model3d::ModelAircraftPose3d>,
        model_shadows: bool,
    ) -> Option<Bounds3> {
        self.with_aircraft_shadow_bounds(
            self.bounds_with_aircraft(aircraft),
            aircraft,
            model_shadows,
        )
    }

    // Non-Aircraft callers (raw geometry, generic ART and availability checks)
    // keep their existing no-context query. The actual viewport resolves the
    // current Browser context once and shares it with fit, clipping and draw.
    pub(super) fn bounds(&self) -> Option<Bounds3> {
        if self.active_game().is_some() {
            return self.game_bounds();
        }
        self.bounds_with_aircraft(None)
    }

    pub(super) fn bounds_with_aircraft(
        &self,
        aircraft: Option<preview::model3d::ModelAircraftPose3d>,
    ) -> Option<Bounds3> {
        if self.active_game().is_some() {
            return self.game_bounds_with_aircraft(aircraft);
        }
        if self.scene.model.is_some() {
            return self.model_bounds();
        }
        let mut combined: Option<Bounds3> = None;
        for (index, part) in self.scene.parts.iter().enumerate() {
            if !self.visible.get(index).copied().unwrap_or(false) {
                continue;
            }
            let Some((lo, hi)) = part.bounds else {
                continue;
            };
            let matrix = part_matrix(
                part,
                self.frame,
                self.turret_yaw.to_radians(),
                self.barrel_pitch.to_radians(),
            );
            let bounds = Bounds3::new(lo, hi)?.transformed(matrix)?;
            combined = Some(if let Some(old) = combined {
                old.union(bounds)?
            } else {
                bounds
            });
        }
        combined
    }
}

impl Browser {
    pub(crate) fn with_renderer3d(
        mut self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Self {
        match Renderer3d::try_new(device, format) {
            Ok(renderer) => {
                self.renderer3d = Some(Arc::new(renderer));
                self.device3d = Some(device.clone());
                self.renderer3d_error = None;
            }
            Err(error) => self.renderer3d_error = Some(error),
        }
        self
    }

    pub(super) fn submit_selection(&mut self, selection: PreviewSelection, preserve: bool) {
        let action = if selection.kind == AssetKind::Video {
            PreviewAction::Video(selection.name.clone())
        } else if matches!(selection.kind, AssetKind::Audio | AssetKind::SoundBag) {
            PreviewAction::Audio(preview::AudioRequest {
                name: selection.name.clone(),
                entry: None,
                bag_layout: self.audio_layout,
            })
        } else if selection.kind == AssetKind::Vxl {
            PreviewAction::Scene3d(Selection3d {
                name: selection.name.clone(),
                palette: selection.palette.clone(),
                attach_companions: self.options3d.companions,
                bound_voxels: self.mode.aircraft().and_then(|view| {
                    self.current_objects()?
                        .catalog
                        .aircraft_appearance(&view.id)?
                        .bound_voxels
                        .clone()
                }),
                hva: (!self.options3d.hva.trim().is_empty())
                    .then(|| self.options3d.hva.trim().to_owned()),
                vpl: (!self.options3d.vpl.trim().is_empty())
                    .then(|| self.options3d.vpl.trim().to_owned()),
            })
        } else if selection.kind == AssetKind::Model {
            PreviewAction::Model3d(preview::model3d::ModelSelection3d {
                name: selection.name.clone(),
                load_sidecars: self.options3d.model_sidecars,
            })
        } else {
            PreviewAction::Decode(selection)
        };
        self.submit(action, false, preserve);
    }

    pub(super) fn preview3d(&mut self, ui: &mut egui::Ui) {
        // Workbench-local density: the application theme's 28pt controls and
        // 12pt vertical button padding otherwise wrap into most of a compact
        // Browser's remaining height. Do not change the enclosing Browser UI.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6., 3.);
            ui.spacing_mut().button_padding = egui::vec2(6., 2.);
            ui.spacing_mut().interact_size.y = 22.;
            self.preview3d_content(ui);
        });
    }

    fn preview3d_content(&mut self, ui: &mut egui::Ui) {
        self.native_context_modes(ui);
        if self.native_context.enabled {
            self.native_context_ui(ui);
            return;
        }
        #[cfg(test)]
        let preview_rect = ui.available_rect_before_wrap();
        let is_model = self
            .selection
            .as_ref()
            .is_some_and(|s| s.kind == AssetKind::Model);
        let aircraft_context = self.aircraft_inspector_context().is_some();
        // Aircraft owns a mutually exclusive mount. Do not leave a hidden
        // ground transform active when Studio/raw mode removes flight pose.
        if aircraft_context
            && let Some(view) = self.view3d.as_mut()
            && let Some(game) = view.game.as_mut()
            && game.ground_enabled
        {
            game.ground_enabled = false;
            view.fit_dirty = true;
        }
        let native = self.native3d.enabled;
        let mut selected = native;
        if !is_model {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut selected, false, tr!(model.free_3d));
                ui.add_enabled_ui(self.selection3d.is_some(), |ui| {
                    ui.selectable_value(&mut selected, true, tr!(model.fixed_game_raster));
                });
            });
        }
        if selected != native {
            self.switch_native3d(selected);
        }
        if selected {
            self.native3d(ui);
            return;
        }
        let original_inspection = self.view3d.as_ref().map(|v| v.inspection_settings());
        let mut inspection = original_inspection.clone();
        let mut reload = false;
        let mut request_game = false;
        let mut model_mode = None;
        let game_active = self.view3d.as_ref().and_then(View3d::active_game).is_some();
        let game_model_pending = self.game_model_pending();
        let mut voxel_operation = None;
        use super::scene_controls::PlaybackOperation as Playback;
        let mut export = false;
        let mut panes = layout::preview_panes(ui, "model3d", self.selection.as_ref());
        #[cfg(test)]
        let inspector_rect = panes
            .settings
            .as_ref()
            .map_or(egui::Rect::NOTHING, |ui| ui.max_rect());
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("model-inspector")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show(settings, |ui| {
                    // Common tools and transport never belong to the metadata scroller.
                    if let Some(view) = &mut self.view3d {
                        let inspection = inspection.as_mut().unwrap();
                        let game_style_available = if is_model {
                            game_active
                        } else {
                            !view.scene.vpl.is_empty()
                        };
                        if inspection.style == InspectionStyle::Game
                            && is_model
                            && !game_style_available
                        {
                            inspection.style = InspectionStyle::Studio;
                        }
                        ui.horizontal_wrapped(|ui| {
                            ui.add_enabled_ui(game_style_available, |ui| {
                                let response = ui.selectable_value(
                                    &mut inspection.style,
                                    InspectionStyle::Game,
                                    if is_model {
                                        tr!(model.game_lighting)
                                    } else {
                                        tr!(model.game_color_tables)
                                    },
                                );
                                if is_model {
                                    response.on_hover_text(if aircraft_context {
                                        tr!(model.use_engine_model_lighting_aircraft_panel)
                                    } else {
                                        tr!(model.uses_engine_ground_unit_lighting)
                                    });
                                }
                            });
                            for (style, label) in [
                                (InspectionStyle::Studio, tr!(model.studio)),
                                (InspectionStyle::Unlit, tr!(model.unlit)),
                                (InspectionStyle::Normals, tr!(model.geometry_normals)),
                            ] {
                                ui.selectable_value(&mut inspection.style, style, label);
                            }
                            let mut projection = view.camera.projection();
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
                            let projection = if projection == Projection::Perspective {
                                CameraProjection::Perspective
                            } else {
                                CameraProjection::Orthographic
                            };
                            let _ = view.inspection_camera_command(
                                &CameraOp::Projection { projection },
                                false,
                            );
                        })
                        .response
                        .on_hover_text(tr!(model.render_view));
                        ui.horizontal_wrapped(|ui| {
                            if ui.button(tr!(common.fit_view)).clicked() {
                                let _ = view.inspection_camera_command(&CameraOp::Fit, false);
                            }
                            // Explicit camera actions use Aircraft coordinates whenever
                            // ART is active, including Studio; they do not enable its pose.
                            // Merely changing the lighting style preserves the user's orbit.
                            if ui.button(tr!(model.reset_camera)).clicked() {
                                let _ = view.inspection_camera_command(
                                    &CameraOp::Reset,
                                    aircraft_context && game_active,
                                );
                            }
                            for (preset, label) in [
                                (Preset::Game, tr!(model.game_view)),
                                (Preset::Isometric, tr!(model.isometric)),
                            ] {
                                if ui.button(label).clicked() {
                                    let preset = if preset == Preset::Game {
                                        CameraPreset::Game
                                    } else {
                                        CameraPreset::Isometric
                                    };
                                    let _ = view.inspection_camera_command(
                                        &CameraOp::Preset { preset },
                                        aircraft_context && game_active,
                                    );
                                }
                            }
                            export = ui
                                .add_enabled(
                                    !self.exporter.busy()
                                        && self.renderer3d.is_some()
                                        && !game_model_pending
                                        && view.bounds().is_some(),
                                    egui::Button::new(tr!(model.export_3d_view_png)),
                                )
                                .on_hover_text(tr!(model.exports_current_viewport_including))
                                .clicked();
                        })
                        .response
                        .on_hover_text(tr!(model.drag_orbit_right_drag_shift_drag));
                    }
                    let status = if self.exporter.busy() {
                        tr!(common.exporting).into()
                    } else {
                        self.export_status.clone().unwrap_or_default()
                    };
                    layout::status_line(ui, &status);
                    if let Some(view) = &mut self.view3d {
                        if game_active {
                            view.game_timeline(
                                ui,
                                &mut self.playing,
                                &mut self.preferences.fps,
                                &mut self.presented_at,
                            );
                        } else if is_model {
                            ui.scope(|ui| {
                                ui.spacing_mut().slider_width =
                                    (ui.available_width() * 0.18).clamp(48., 100.);
                                view.model_timeline(ui, &mut self.playing, &mut self.presented_at);
                            });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().slider_width =
                                    (ui.available_width() * 0.18).clamp(48., 100.);
                                ui.label("HVA")
                                    .on_hover_text(tr!(model.hva_contains_no_playback_rate_using));
                                let max = view.scene.frame_count.saturating_sub(1);
                                if ui
                                    .add_enabled(
                                        view.frame > 0,
                                        egui::Button::new(tr!(common.previous_frame)),
                                    )
                                    .clicked()
                                {
                                    voxel_operation = Some(Playback::Previous);
                                }
                                let mut frame = view.frame;
                                if ui
                                    .add(
                                        egui::Slider::new(&mut frame, 0..=max)
                                            .text(tr!(common.frame)),
                                    )
                                    .changed()
                                {
                                    voxel_operation = Some(Playback::Seek {
                                        frame: frame as u32,
                                    });
                                }
                                if ui
                                    .add_enabled(
                                        view.frame < max,
                                        egui::Button::new(tr!(common.next_frame)),
                                    )
                                    .clicked()
                                {
                                    voxel_operation = Some(Playback::Next);
                                }
                                if ui
                                    .add_enabled(
                                        max > 0,
                                        egui::Button::new(if self.playing {
                                            tr!(common.pause)
                                        } else {
                                            tr!(common.play)
                                        }),
                                    )
                                    .clicked()
                                {
                                    voxel_operation = Some(if self.playing {
                                        Playback::Pause
                                    } else {
                                        Playback::Play
                                    });
                                }
                                let mut fps = self.preferences.fps;
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut fps)
                                            .range(1. ..=30.)
                                            .suffix(" fps"),
                                    )
                                    .changed()
                                {
                                    voxel_operation = Some(Playback::Configure { fps });
                                }
                            });
                        }
                    }
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
                    self.aircraft_inspector(ui);
                    ui.spacing_mut().slider_width = (ui.available_width() * 0.22).clamp(48., 100.);
                    egui::CollapsingHeader::new(tr!(model.model_dependencies))
                        .id_salt("model-dependencies")
                        .show(ui, |ui| {
                            if is_model {
                                crate::ui_theme::check(
                                    ui,
                                    &mut self.options3d.model_sidecars,
                                    tr!(model.load_matching_model_textures),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .selectable_label(!game_active, tr!(model.raw_glb))
                                        .clicked()
                                    {
                                        model_mode = Some(false);
                                    }
                                    let loaded_game = self
                                        .view3d
                                        .as_ref()
                                        .is_some_and(|view| view.game.is_some());
                                    if ui
                                        .add_enabled(
                                            loaded_game,
                                            egui::Button::new(
                                                tr!(model.art_declaration_inspection),
                                            )
                                            .selected(game_active),
                                        )
                                        .clicked()
                                    {
                                        model_mode = Some(true);
                                    }
                                });
                                if !game_active {
                                    ui.small(tr!(model.raw_glb_nodes_units_art_model));
                                }
                                let label = ui.label(tr!(model.art_section));
                                let width = ui.available_width().min(240.);
                                ui.add_enabled(
                                    !aircraft_context && self.mode.vehicle().is_none(),
                                    egui::TextEdit::singleline(&mut self.options3d.art_section)
                                        .desired_width(width),
                                )
                                .labelled_by(label.id);
                                if aircraft_context || self.mode.vehicle().is_some() {
                                    ui.small(tr!(model.art_declaration_bound_current_rules_type));
                                }
                                request_game |= ui
                                    .add_enabled(
                                        !game_model_pending
                                            && !self.options3d.art_section.trim().is_empty(),
                                        egui::Button::new(tr!(model.inspect_art_declaration)),
                                    )
                                    .clicked();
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
                                    if game_active {
                                        if let Some(game) = self
                                            .view3d
                                            .as_ref()
                                            .and_then(|view| view.scene.model.as_ref())
                                            .and_then(|model| model.game.as_ref())
                                        {
                                            self.options3d
                                                .art_section
                                                .clone_from(&game.art_section);
                                            request_game = true;
                                        }
                                    } else {
                                        reload = true;
                                    }
                                }
                                return;
                            }
                            if self.mode.aircraft().is_some() {
                                ui.small(tr!(model.vxl_hva_use_actual_rules_bindings));
                            } else {
                                reload |= crate::ui_theme::check(
                                    ui,
                                    &mut self.options3d.companions,
                                    tr!(model.attach_same_name_turret_barrel),
                                )
                                .changed();
                                ui.small(tr!(model.same_name_parts_share_their_origins));
                                ui.horizontal(|ui| {
                                    ui.label("HVA");
                                    let width = ui.available_width().min(240.);
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.options3d.hva)
                                            .char_limit(256)
                                            .hint_text(tr!(
                                                model.leave_blank_match_hva_automatically
                                            ))
                                            .desired_width(width),
                                    );
                                });
                            }
                            ui.horizontal(|ui| {
                                ui.label("VPL");
                                let width = ui.available_width().min(240.);
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.options3d.vpl)
                                        .char_limit(256)
                                        .hint_text("voxels.vpl")
                                        .desired_width(width),
                                );
                            });
                            reload |= ui.button(tr!(model.reload_model)).clicked();
                        });
                    if let Some(error) = &self.error {
                        ui.colored_label(crate::ui_theme::ERROR, error);
                    }
                    let Some(view) = &mut self.view3d else {
                        ui.label(if self.request_id.is_some() {
                            tr!(model.preparing_live_3d_geometry)
                        } else {
                            tr!(model.model_not_ready_adjust_dependencies_reload)
                        });
                        return;
                    };
                    let inspection = inspection.as_mut().unwrap();
                    if game_active && !aircraft_context && view.game_ground_ui(ui) {
                        view.fit_dirty = true;
                    }
                    egui::CollapsingHeader::new(tr!(model.camera_presets_background))
                        .id_salt("model-camera-presets")
                        .show(ui, |ui| {
                            // Secondary overlays belong with the background, not in
                            // the always-visible camera row: English compact layouts
                            // otherwise spend another whole row on these two toggles.
                            ui.horizontal_wrapped(|ui| {
                                crate::ui_theme::check(
                                    ui,
                                    &mut inspection.grid,
                                    tr!(model.ground_grid),
                                );
                                crate::ui_theme::check(ui, &mut inspection.axes, tr!(model.axes));
                            });
                            ui.horizontal_wrapped(|ui| {
                                for (preset, label) in [
                                    (Preset::Front, tr!(model.front)),
                                    (Preset::Back, tr!(model.back)),
                                    (Preset::Left, tr!(model.left)),
                                    (Preset::Right, tr!(model.right)),
                                    (Preset::Top, tr!(model.top)),
                                ] {
                                    if ui.button(label).clicked() {
                                        let preset = match preset {
                                            Preset::Front => CameraPreset::Front,
                                            Preset::Back => CameraPreset::Back,
                                            Preset::Left => CameraPreset::Left,
                                            Preset::Right => CameraPreset::Right,
                                            _ => CameraPreset::Top,
                                        };
                                        let _ = view.inspection_camera_command(
                                            &CameraOp::Preset { preset },
                                            false,
                                        );
                                    }
                                }
                                ui.label(tr!(model.background));
                                ui.selectable_value(
                                    &mut inspection.background_rgba,
                                    [0.055, 0.065, 0.08, 1.],
                                    tr!(model.dark),
                                );
                                ui.selectable_value(
                                    &mut inspection.background_rgba,
                                    [0.85, 0.87, 0.9, 1.],
                                    tr!(model.light),
                                );
                                ui.selectable_value(
                                    &mut inspection.background_rgba,
                                    [0.; 4],
                                    tr!(model.transparent),
                                );
                            });
                        });
                    egui::CollapsingHeader::new(tr!(model.parts_inspection_lighting))
                        .id_salt("model-parts-lighting")
                        .show(ui, |ui| {
                            // Slider is itself a non-wrapping horizontal child Ui
                            // (rail + DragValue + label). Putting several in an outer
                            // horizontal_wrapped row lets the last child grow beyond
                            // its remaining width before that row can wrap it. Give
                            // each composite its own row inside the bounded inspector.
                            if !is_model {
                                let mut yaw = view.turret_yaw;
                                let mut pitch = view.barrel_pitch;
                                ui.add(
                                    egui::Slider::new(&mut yaw, -180. ..=180.)
                                        .text(tr!(model.turret_yaw)),
                                );
                                ui.add(
                                    egui::Slider::new(&mut pitch, -45. ..=75.)
                                        .text(tr!(model.barrel_pitch)),
                                );
                                let _ = view.inspection_voxel_pose(view.frame, yaw, pitch);
                            }
                            let mut remap_enabled = view.remap_enabled;
                            let mut hsv = view.remap;
                            ui.horizontal_wrapped(|ui| {
                                crate::ui_theme::check(
                                    ui,
                                    &mut remap_enabled,
                                    tr!(model.team_color_inspection),
                                );
                            });
                            ui.add_enabled_ui(remap_enabled, |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    for (value, label) in hsv.iter_mut().zip(["H", "S", "V"]) {
                                        ui.add(
                                            egui::DragValue::new(value)
                                                .range(0..=255)
                                                .prefix(label),
                                        );
                                    }
                                });
                            });
                            view.inspection_remap(remap_enabled, hsv);
                            ui.add_enabled_ui(inspection.style == InspectionStyle::Studio, |ui| {
                                ui.add(
                                    egui::Slider::new(
                                        &mut inspection.light_angle_degrees,
                                        -180. ..=180.,
                                    )
                                    .text(tr!(model.light_direction)),
                                );
                                ui.add(
                                    egui::Slider::new(&mut inspection.light_intensity, 0. ..=2.)
                                        .text(tr!(model.main_light_intensity)),
                                );
                                ui.add(
                                    egui::Slider::new(&mut inspection.ambient, 0. ..=1.)
                                        .text(tr!(model.ambient_light)),
                                );
                            });
                            if game_active {
                                if view.game_parts_ui(ui) {
                                    self.playing = false;
                                    self.presented_at = Instant::now();
                                }
                                return;
                            }
                            let mut part_change = None;
                            for (index, part) in view.scene.parts.iter().enumerate() {
                                let details = if let Some(model) = &view.scene.model {
                                    let instance = &model.instances[index];
                                    let mesh = &model.model.meshes[instance.mesh].primitives
                                        [instance.primitive];
                                    tr!(
                                        model.vertices_vertices_triangles_triangles,
                                        vertices = mesh.positions.len(),
                                        triangles = mesh.indices.len() / 3,
                                    )
                                } else {
                                    tr!(
                                        model.vertices_vertices_triangles_triangles,
                                        vertices = part.vertices.len(),
                                        triangles = part.indices.len() / 3,
                                    )
                                };
                                let mut visible = view.visible[index];
                                if crate::ui_theme::check(ui, &mut visible, &part.name)
                                    .on_hover_text(details)
                                    .changed()
                                {
                                    part_change = Some((index, visible));
                                }
                            }
                            if let Some((index, visible)) = part_change {
                                let _ = view.inspection_part(index, visible);
                            }
                        });
                    egui::CollapsingHeader::new(tr!(model.model_sources_diagnostics))
                        .id_salt("model-diagnostics")
                        .show(ui, |ui| {
                            ui.label(&view.scene.name);
                            ui.small(if game_active {
                                tr!(model.inspects_art_declaration_named_parts_does)
                            } else if is_model {
                                tr!(model.glb_materials_nodes)
                            } else {
                                tr!(model.live_geometry_inspection_not_pixel_exact)
                            });
                            ui.label(&view.scene.source);
                            if let Some(model) = &view.scene.model {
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
                                    bytes = view.scene.geometry_bytes,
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
                                            texture.name,
                                            texture.image.width,
                                            texture.image.height,
                                            texture.source
                                        ));
                                    }
                                }
                            } else {
                                ui.label(tr!(
                                    model.parts_parts_voxels_voxels_bytes_bytes,
                                    parts = view.scene.parts.len(),
                                    voxels = view.scene.voxel_count,
                                    bytes = view.scene.geometry_bytes,
                                ));
                            }
                            for dependency in &view.scene.dependencies {
                                ui.label(tr!(
                                    model.name_source_bytes_bytes,
                                    name = dependency.name,
                                    source = dependency.source,
                                    bytes = dependency.bytes,
                                ));
                            }
                            for warning in &view.scene.warnings {
                                ui.colored_label(theme::ACCENT, warning.to_string());
                            }
                        });
                    // Preserve a small scroll tail so fractional line/layout
                    // rounding cannot clip the last diagnostic above the canvas.
                    ui.add_space(4.);
                });
        }
        #[cfg(test)]
        ui.ctx().data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("asset-preview-3d-layout-rects"),
                LayoutRects3d {
                    preview: preview_rect,
                    inspector: inspector_rect,
                },
            )
        });
        let ui = &mut panes.canvas;
        if let (Some(view), Some(settings)) = (&mut self.view3d, inspection.as_ref())
            && Some(settings) != original_inspection.as_ref()
            && let Err(error) = view.publish_inspection_settings(settings)
        {
            self.error = Some(format!("{error:#}"));
        }
        if let Some(active) = model_mode {
            self.set_game_model_mode(active);
        }
        if request_game {
            self.request_game_model();
        }
        if reload {
            let configuration = self.scene_dependency_configuration();
            if let Err(error) = self.reload_scene_dependencies(&configuration) {
                self.error = Some(format!("{error:#}"));
            }
        }
        if let Some(operation) = voxel_operation
            && let Err(error) = self.publish_voxel_playback(&operation)
        {
            self.error = Some(format!("{error:#}"));
        }
        // Inspector actions can start or cancel the request in this frame.
        let game_model_pending = self.game_model_pending();
        let placement_error = self.active_aircraft_placement_error();
        let (aircraft_pose, model_shadows) = self.aircraft_frame_state();
        let Some(view) = &mut self.view3d else {
            self.canvas_rect = None;
            return;
        };
        let size = ui.available_size().max(egui::vec2(1., 1.));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        self.canvas_rect = Some(rect);
        ui.painter()
            .rect_filled(rect, 0., egui::Color32::from_rgb(20, 24, 30));
        if view.background[3] == 0. && self.preferences.checkerboard {
            let painter = ui.painter_at(rect);
            let step = 24.;
            for y in 0..(rect.height() / step).ceil() as usize {
                for x in 0..(rect.width() / step).ceil() as usize {
                    if (x + y) % 2 == 0 {
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                rect.min + egui::vec2(x as f32 * step, y as f32 * step),
                                egui::vec2(step, step),
                            )
                            .intersect(rect),
                            0.,
                            theme::BACKGROUND,
                        );
                    }
                }
            }
        }
        if let Some(error) = placement_error {
            if self.pending_export3d.take().is_some() {
                self.export_status = Some(error.clone());
            }
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                error,
                egui::FontId::proportional(14.),
                crate::ui_theme::ERROR,
            );
            return;
        }
        let Some(current_bounds) = view.frame_bounds_with_aircraft(aircraft_pose, model_shadows)
        else {
            if self.pending_export3d.take().is_some() {
                self.export_status = Some(tr!(model.no_visible_geometry_cannot_export_3d).into());
            }
            let mut empty_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("preview3d-empty-state")
                    .max_rect(rect)
                    .layout(egui::Layout::centered_and_justified(
                        egui::Direction::TopDown,
                    )),
            );
            empty_ui.label(
                egui::RichText::new(tr!(model.no_visible_geometry_parts))
                    .size(16.)
                    .color(egui::Color32::GRAY),
            );
            return;
        };
        let swept_bounds = view.animation_bounds(aircraft_pose, model_shadows);
        let bounds = swept_bounds.unwrap_or(current_bounds);
        let aspect = (rect.width() / rect.height().max(1.)).clamp(0.01, 100.);
        if view.auto_fit
            && (view.fit_dirty
                || (view.last_aspect - aspect).abs() > 0.0001
                || view.last_fit_bounds != Some(bounds))
        {
            view.camera.fit(bounds, aspect);
            view.fit_dirty = false;
            view.last_aspect = aspect;
            view.last_fit_bounds = Some(bounds);
        }
        if response.hovered() || response.dragged() {
            let delta = ui.input(|i| i.pointer.delta());
            let shift = ui.input(|i| i.modifiers.shift);
            if response.dragged_by(egui::PointerButton::Secondary)
                || (response.dragged_by(egui::PointerButton::Primary) && shift)
            {
                let _ = view.inspection_camera_command(
                    &CameraOp::Pan {
                        delta_points: [delta.x, delta.y],
                        viewport_height_points: rect.height(),
                    },
                    false,
                );
            } else if response.dragged_by(egui::PointerButton::Primary) {
                // Orbit moves the camera around the model; invert horizontal
                // input so the visible model surface follows the pointer.
                let _ = view.inspection_camera_command(
                    &CameraOp::Orbit {
                        delta_radians: [-delta.x * 0.008, delta.y * 0.008],
                    },
                    false,
                );
            }
            let scroll = if response.hovered() {
                ui.input_mut(|i| {
                    let y = i.smooth_scroll_delta.y;
                    i.smooth_scroll_delta.y = 0.;
                    y
                })
            } else {
                0.
            };
            if scroll != 0. {
                // egui reports point deltas; camera consumes normalized wheel units.
                let _ = view.inspection_camera_command(
                    &CameraOp::Zoom {
                        scroll_units: (scroll * 0.03).clamp(-100., 100.),
                    },
                    false,
                );
            }
            if response.double_clicked() {
                view.auto_fit = true;
                view.fit_dirty = true;
                view.camera.fit(bounds, aspect);
            }
            if !ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::F)) {
                view.auto_fit = true;
                view.fit_dirty = true;
                view.camera.fit(bounds, aspect);
            }
        }
        // A fit command during an unbounded GLB animation frames this pose
        // once. Persistently fitting changing pose bounds would chase motion.
        if self.playing && view.scene.model.is_some() && swept_bounds.is_none() {
            view.auto_fit = false;
        }
        let Some(renderer) = &self.renderer3d else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                self.renderer3d_error
                    .as_deref()
                    .unwrap_or_else(|| tr!(model.value_3d_viewport_not_connected_gpu)),
                egui::FontId::proportional(16.),
                egui::Color32::GRAY,
            );
            return;
        };
        let ppp = ui.ctx().pixels_per_point();
        let angle = view.light_angle.to_radians();
        let frame = Frame3d {
            scene: view.scene.clone(),
            view_projection: view.camera.matrix(aspect, bounds),
            eye: view.camera.position(),
            frame_index: view.frame,
            model_clip: view.model_clip,
            model_seconds: view.model_seconds,
            model_shadows,
            model_game_frames: view.active_game().map(|game| game.frames.clone()),
            model_ground_pose: view
                .active_game()
                .and_then(|game| game.ground_enabled.then_some(game.ground_pose)),
            model_aircraft_pose: aircraft_pose,
            visible: view
                .active_game()
                .map_or_else(|| view.visible.clone(), |game| game.visible.clone()),
            style: view.style,
            remap: view.remap_enabled.then_some(view.remap),
            grid: view.grid,
            axes: view.axes,
            background: view.background,
            size: [
                (rect.width() * ppp).round().max(1.) as u32,
                (rect.height() * ppp).round().max(1.) as u32,
            ],
            turret_yaw: view.turret_yaw.to_radians(),
            barrel_pitch: view.barrel_pitch.to_radians(),
            light_direction: [angle.cos() * 0.75, angle.sin() * 0.75, 0.65],
            light_intensity: view.light_intensity,
            ambient: view.ambient,
        };
        let frame = Arc::new(frame);

        let automated_export = self.pending_export3d.take().filter(|_| !game_model_pending);
        if export || automated_export.is_some() {
            self.playing = false;
            let stem = view
                .scene
                .name
                .rsplit_once('.')
                .map_or(view.scene.name.as_str(), |(stem, _)| stem);
            if let Some(path) = automated_export.or_else(|| {
                rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name(format!("{stem}-view.png"))
                    .save_file()
            }) {
                let result = (|| -> Result<()> {
                    let device = self
                        .device3d
                        .clone()
                        .context(tr!(model.value_3d_gpu_not_connected))?;
                    let (draw, ticket) = renderer
                        .callback_with_readback(rect, frame.clone())
                        .map_err(anyhow::Error::msg)?;
                    self.exporter.start3d(ui.ctx(), device, ticket, path)?;
                    self.export_draw3d = Some((ui.ctx().cumulative_frame_nr(), draw));
                    Ok(())
                })();
                if let Err(error) = result {
                    self.export_status = Some(tr!(common.export_failed, error = error));
                }
            }
        }
        ui.painter().add(egui::Shape::Callback(
            self.export_draw3d
                .as_ref()
                .map(|(_, callback)| {
                    // Freeze capture pixels, but place the composite in the final
                    // layout's viewport when egui repeats this frame's pass.
                    let mut draw = callback.clone();
                    draw.rect = rect;
                    draw
                })
                .unwrap_or_else(|| renderer.callback(rect, frame)),
        ));
        if let Some(error) = renderer.last_error() {
            ui.painter().text(
                rect.center_top() + egui::vec2(0., 12.),
                egui::Align2::CENTER_TOP,
                error,
                egui::FontId::proportional(14.),
                crate::ui_theme::ERROR,
            );
        }
    }
}
