//! Shared inspection commands for the existing free 3D viewport.
use super::scene_controls::{CameraOperation as Op, Preset, Projection, Settings, Style};
use super::*;
use ra2_map_render::asset_preview3d::Style3d;
use ra2_map_scene::preview_camera::{
    OrbitCamera, Preset as NativePreset, Projection as NativeProjection,
};
use std::path::Path;

fn projection(value: Projection) -> NativeProjection {
    match value {
        Projection::Perspective => NativeProjection::Perspective,
        Projection::Orthographic => NativeProjection::Orthographic,
    }
}
impl view3d::View3d {
    pub(super) fn inspection_part(&mut self, index: usize, visible: bool) -> Result<()> {
        ensure!(
            self.active_game().is_none(),
            "ART parts use the ART inspector, not raw scene indices"
        );
        let target = self
            .visible
            .get_mut(index)
            .context("Part index exceeds actual raw scene parts")?;
        *target = visible;
        Ok(())
    }
    pub(super) fn inspection_remap(&mut self, enabled: bool, hsv: [u8; 3]) {
        self.remap_enabled = enabled;
        self.remap = hsv;
    }
    pub(super) fn inspection_voxel_pose(
        &mut self,
        frame: usize,
        yaw: f32,
        pitch: f32,
    ) -> Result<()> {
        ensure!(
            self.scene.model.is_none() && self.active_game().is_none(),
            "Voxel pose requires a raw VXL scene"
        );
        ensure!(
            frame < self.scene.frame_count,
            "Frame exceeds actual HVA frame count"
        );
        ensure!(
            yaw.is_finite()
                && (-180. ..=180.).contains(&yaw)
                && pitch.is_finite()
                && (-45. ..=75.).contains(&pitch),
            "Voxel pose angles must be finite and within GUI ranges"
        );
        self.frame = frame;
        self.turret_yaw = yaw;
        self.barrel_pitch = pitch;
        Ok(())
    }
    pub(super) fn inspection_settings(&self) -> Settings {
        Settings {
            style: match self.style {
                Style3d::Studio => Style::Studio,
                Style3d::Unlit => Style::Unlit,
                Style3d::Normals => Style::Normals,
                Style3d::Game => Style::Game,
            },
            grid: self.grid,
            axes: self.axes,
            background_rgba: self.background,
            light_angle_degrees: self.light_angle,
            light_intensity: self.light_intensity,
            ambient: self.ambient,
        }
    }
    pub(super) fn publish_inspection_settings(&mut self, settings: &Settings) -> Result<()> {
        ensure!(
            settings
                .background_rgba
                .iter()
                .all(|v| v.is_finite() && (0. ..=1.).contains(v))
                && settings.light_angle_degrees.is_finite()
                && (-180. ..=180.).contains(&settings.light_angle_degrees)
                && settings.light_intensity.is_finite()
                && (0. ..=2.).contains(&settings.light_intensity)
                && settings.ambient.is_finite()
                && (0. ..=1.).contains(&settings.ambient),
            "3D inspection settings must be finite and within GUI ranges"
        );
        ensure!(
            settings.style != Style::Game
                || if self.scene.model.is_some() {
                    self.active_game().is_some()
                } else {
                    !self.scene.vpl.is_empty()
                },
            "Game style requires a loaded ART model or voxel VPL, as in the GUI"
        );
        self.style = match settings.style {
            Style::Studio => Style3d::Studio,
            Style::Unlit => Style3d::Unlit,
            Style::Normals => Style3d::Normals,
            Style::Game => Style3d::Game,
        };
        self.grid = settings.grid;
        self.axes = settings.axes;
        self.background = settings.background_rgba;
        self.light_angle = settings.light_angle_degrees;
        self.light_intensity = settings.light_intensity;
        self.ambient = settings.ambient;
        Ok(())
    }
    pub(super) fn inspection_camera_command(&mut self, op: &Op, aircraft: bool) -> Result<()> {
        match op {
            Op::Fit => self.reset_model_fit(),
            Op::Reset => {
                self.camera = OrbitCamera::default();
                if aircraft {
                    self.aircraft_game_camera();
                }
                self.reset_model_fit();
            }
            Op::Preset { preset } => {
                self.camera.preset(match preset {
                    Preset::Game => NativePreset::Game,
                    Preset::Isometric => NativePreset::Isometric,
                    Preset::Front => NativePreset::Front,
                    Preset::Back => NativePreset::Back,
                    Preset::Left => NativePreset::Left,
                    Preset::Right => NativePreset::Right,
                    Preset::Top => NativePreset::Top,
                });
                if matches!(preset, Preset::Game) && aircraft {
                    self.aircraft_game_camera();
                }
                self.reset_model_fit();
            }
            Op::Projection { projection: p } => {
                self.camera.set_projection(projection(*p));
            }
            Op::Orbit { delta_radians } => {
                self.camera.orbit(*delta_radians);
                if *delta_radians != [0.; 2] {
                    self.auto_fit = false;
                }
            }
            Op::Pan {
                delta_points,
                viewport_height_points,
            } => {
                self.camera.pan(*delta_points, *viewport_height_points);
                if *delta_points != [0.; 2] {
                    self.auto_fit = false;
                }
            }
            Op::Zoom { scroll_units } => {
                self.camera.zoom(*scroll_units);
                if *scroll_units != 0. {
                    self.auto_fit = false;
                }
            }
        }
        Ok(())
    }
}
impl Browser {
    pub(super) fn scene_dependency_configuration(
        &self,
    ) -> super::scene_controls::SceneDependencies {
        super::scene_controls::SceneDependencies {
            companions: self.options3d.companions,
            hva: self.options3d.hva.clone(),
            vpl: self.options3d.vpl.clone(),
            model_sidecars: self.options3d.model_sidecars,
        }
    }
    pub(super) fn reload_scene_dependencies(
        &mut self,
        configuration: &super::scene_controls::SceneDependencies,
    ) -> Result<()> {
        ensure!(
            self.request_id.is_none() && !self.game_model_pending,
            "Wait for the active resource request before reloading dependencies"
        );
        let selection = self
            .selection
            .clone()
            .context("Open a raw VXL or GLB resource first")?;
        ensure!(
            matches!(selection.kind, AssetKind::Vxl | AssetKind::Model),
            "Dependency reload requires a raw VXL or GLB file"
        );
        ensure!(
            self.source.is_some(),
            "Mount resource source before dependency reload"
        );
        for (name, extension) in [(&configuration.hva, "hva"), (&configuration.vpl, "vpl")] {
            ensure!(
                name.chars().count() <= 256
                    && name.len() <= 512
                    && !name.chars().any(|c| c.is_control() || c == ':')
                    && !name.starts_with(['/', '\\'])
                    && !name.split(['/', '\\']).any(|p| matches!(p, "." | ".."))
                    && (name.is_empty()
                        || (name.trim() == name
                            && Path::new(name)
                                .extension()
                                .and_then(|v| v.to_str())
                                .is_some_and(|v| v.eq_ignore_ascii_case(extension)))),
                "Use an empty auto binding or a bounded relative {extension} resource name without traversal"
            );
        }
        self.options3d.companions = configuration.companions;
        self.options3d.hva = configuration.hva.clone();
        self.options3d.vpl = configuration.vpl.clone();
        self.options3d.model_sidecars = configuration.model_sidecars;
        self.submit_selection(selection, false);
        Ok(())
    }
}
