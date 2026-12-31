//! Live geometry viewport; orbit/pose changes never reparse or remount resources.

mod inspector;
mod viewport;

use super::*;
use ra2_map_assets::preview::scene3d::{Scene3d, Selection3d};
use ra2_map_render::asset_preview3d::{Renderer3d, Style3d, part_matrix, role_matrix};
use ra2_map_scene::preview_camera::{Bounds3, OrbitCamera, Projection};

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum SceneKind {
    Voxel,
    RawGlb,
    Art,
}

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

        let kind = self.scene_kind();
        let aircraft = self.aircraft_inspector_context().is_some();
        if aircraft && let Some(view) = &mut self.view3d {
            view.disable_ground_pose();
        }
        if kind == SceneKind::Voxel {
            self.native_raster_toggle(ui);
        }
        if self.native3d.enabled {
            self.native3d(ui);
            return;
        }

        let mut panes = layout::preview_panes(ui, "model3d", self.selection.as_ref());
        #[cfg(test)]
        record_layout(ui.ctx(), preview_rect, panes.settings.as_ref());
        let export = if let Some(settings) = &mut panes.settings {
            let actions = self.show_model_inspector(settings, kind, aircraft);
            self.apply_model_actions(&actions, aircraft);
            actions.export
        } else {
            false
        };
        self.draw_model_viewport(&mut panes.canvas, export);
    }

    fn scene_kind(&self) -> SceneKind {
        if self.view3d.as_ref().and_then(View3d::active_game).is_some() {
            SceneKind::Art
        } else if self
            .selection
            .as_ref()
            .is_some_and(|s| s.kind == AssetKind::Model)
        {
            SceneKind::RawGlb
        } else {
            SceneKind::Voxel
        }
    }

    fn native_raster_toggle(&mut self, ui: &mut egui::Ui) {
        let mut selected = self.native3d.enabled;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut selected, false, tr!(model.free_3d));
            ui.add_enabled_ui(self.selection3d.is_some(), |ui| {
                ui.selectable_value(&mut selected, true, tr!(model.fixed_game_raster));
            });
        });
        self.switch_native3d(selected);
    }
}

impl View3d {
    // An aircraft uses its own mount. A hidden ground pose must stay off
    // even when the user switches lighting styles or returns to raw geometry.
    fn disable_ground_pose(&mut self) {
        if let Some(game) = &mut self.game
            && game.ground_enabled
        {
            game.ground_enabled = false;
            self.fit_dirty = true;
        }
    }
}

#[cfg(test)]
fn record_layout(ctx: &egui::Context, preview: egui::Rect, settings: Option<&egui::Ui>) {
    ctx.data_mut(|data| {
        data.insert_temp(
            egui::Id::unique("asset-preview-3d-layout-rects"),
            LayoutRects3d {
                preview,
                inspector: settings.map_or(egui::Rect::NOTHING, egui::Ui::max_rect),
            },
        )
    });
}
