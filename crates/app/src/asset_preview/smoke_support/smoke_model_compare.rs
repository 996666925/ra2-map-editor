//! Inspect a published map's GLB through the production ART Game request.
use super::*;
use ra2_map_assets::preview::model3d::{ModelPart, ModelScene3d};
use ra2_map_render::asset_preview3d::{Frame3d, Readback3d, Style3d};
use ra2_map_scene::preview_camera::{OrbitCamera, Projection};
use serde_json::{Value, json};

impl Browser {
    pub(crate) fn smoke_model_compare_game(
        &mut self,
        source: &PreviewSource,
        name: &str,
        section: &str,
        model_size: i32,
        configured: &mut bool,
    ) -> Result<Option<Value>> {
        ensure!(
            self.source.as_ref() == Some(source),
            "Game must use the published map source"
        );
        if let Some(error) = &self.error {
            anyhow::bail!("P4 comparison Game request failed: {error}");
        }
        if self.request_id.is_some() {
            return Ok(None);
        }
        let Some(view) = &mut self.view3d else {
            return Ok(None);
        };
        let model = view
            .scene
            .model
            .as_ref()
            .context("P4 comparison GLB payload missing")?;
        ensure!(
            model.name == name,
            "P4 comparison selected an unexpected GLB"
        );
        let Some(game) = &model.game else {
            self.options3d.art_section = section.into();
            self.request_game_model();
            ensure!(
                self.game_model_pending() && self.request_id.is_some(),
                "P4 comparison ART request not submitted"
            );
            return Ok(None);
        };
        ensure!(
            game.art_section.eq_ignore_ascii_case(section)
                && game.declaration.file == name
                && game.declaration.size == model_size,
            "Game ART declaration differs from the placed model"
        );
        if !*configured {
            let state = view
                .game
                .as_mut()
                .filter(|state| state.active)
                .context("Game mode inactive")?;
            ensure!(
                state.visible.len() == game.instances.len(),
                "Game instance visibility mismatch"
            );
            state.frames.fill(None);
            for (visible, instance) in state.visible.iter_mut().zip(&game.instances) {
                *visible = instance.part == ModelPart::Body;
            }
            view.grid = false;
            view.axes = false;
            view.remap_enabled = false;
            view.turret_yaw = 0.;
            view.barrel_pitch = 0.;
            view.style = Style3d::Game;
            view.camera = OrbitCamera::default();
            view.camera.set_projection(Projection::Orthographic);
            view.reset_model_fit();
            self.playing = false;
            *configured = true;
            return Ok(None);
        }
        let Some(rect) = self.canvas_rect else {
            return Ok(None);
        };
        let renderer = self
            .renderer3d
            .as_ref()
            .context("P4 Game renderer missing")?;
        if let Some(error) = renderer.last_error() {
            anyhow::bail!("P4 comparison Game renderer failed: {error}");
        }
        let state = view.active_game().context("Game mode was lost")?;
        ensure!(
            view.style == Style3d::Game
                && view.camera.projection() == Projection::Orthographic
                && !self.playing
                && !view.remap_enabled
                && !view.grid
                && !view.axes
                && !self.native3d.enabled
                && self.displayed.is_none()
                && state.frames.len() == game.parts.len()
                && state.frames.iter().all(Option::is_none)
                && state.visible.len() == game.instances.len(),
            "P4 comparison requires the static Game Body viewport"
        );
        let mut poses = Vec::new();
        for (index, (instance, &visible)) in game.instances.iter().zip(&state.visible).enumerate() {
            ensure!(
                visible == (instance.part == ModelPart::Body),
                "Unexpected Game part visibility"
            );
            if visible {
                let rest = model.game_instance_pose(index, None)?;
                ensure!(
                    rest.pose.is_none(),
                    "Game Body must use the literal rest pose"
                );
                poses.push(
                    json!({"node":instance.node,"mesh":instance.mesh,"primitive":instance.primitive,
                    "local_to_voxel":rest.local_to_voxel}),
                );
            }
        }
        ensure!(
            !poses.is_empty(),
            "P4 comparison Game Body has no visible instances"
        );
        Ok(Some(
            json!({"revision":source.revision,"theater":source.theater,
                "model":model.name,"source":model.source,"art_section":game.art_section,
                "model_size":game.declaration.size,"gltf_to_voxels":game.gltf_to_voxels,
                "pose":"body_rest","body_instances":poses,"part_frames":state.frames,
                "heading_degrees":0,"heading_policy":"ART rest axes with no instance facing rotation",
                "style":"Game","remap":false,"scene_tint":false,"rect_points":[rect.width(),rect.height()],
                "camera":{"projection":"fitted orthographic Game orbit","eye":view.camera.position(),
                    "target":view.camera.target,"span_y":view.camera.span_y,"yaw":view.camera.yaw,"pitch":view.camera.pitch}
            }),
        ))
    }

    pub(crate) fn smoke_model_compare_model(&self) -> Result<&ModelScene3d> {
        self.view3d
            .as_ref()
            .and_then(|view| view.scene.model.as_deref())
            .context("P4 calibrated capture model missing")
    }

    pub(crate) fn smoke_model_compare_readback(
        &self,
        gpu: &eframe::egui_wgpu::RenderState,
        size: [u32; 2],
        view_projection: [[f32; 4]; 4],
        remap: Option<[u8; 3]>,
    ) -> Result<Readback3d> {
        let view = self
            .view3d
            .as_ref()
            .context("P4 calibrated capture view missing")?;
        let game = view
            .active_game()
            .context("P4 calibrated capture Game state missing")?;
        let renderer = self
            .renderer3d
            .as_ref()
            .context("P4 calibrated capture renderer missing")?;
        let frame = Frame3d {
            scene: view.scene.clone(),
            view_projection,
            eye: view.camera.position(), // Game lighting uses its own native draw viewer.
            frame_index: 0,
            model_clip: None,
            model_seconds: 0.,
            model_shadows: false,
            model_game_frames: Some(game.frames.clone()),
            model_ground_pose: game.ground_enabled.then_some(game.ground_pose),
            model_aircraft_pose: None,
            visible: game.visible.clone(),
            turret_yaw: 0.,
            barrel_pitch: 0.,
            style: Style3d::Game,
            remap,
            grid: false,
            axes: false,
            background: [0.; 4],
            size,
            light_direction: [0.; 3],
            light_intensity: 0.,
            ambient: 0.,
        };
        let rect =
            egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0] as f32, size[1] as f32));
        let (callback, ticket) = renderer
            .callback_with_readback(rect, Arc::new(frame))
            .map_err(anyhow::Error::msg)?;
        let jobs = [egui::epaint::ClippedPrimitive {
            clip_rect: rect,
            primitive: egui::epaint::Primitive::Callback(callback),
        }];
        let screen = eframe::egui_wgpu::ScreenDescriptor {
            size_in_pixels: size,
            pixels_per_point: 1.,
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("P4 calibrated Game readback"),
            });
        // The same callback's prepare records the offscreen draw and copy. Its
        // paint method only composites to an egui surface, which is unnecessary
        // for this ticket. Submit directly so a discarded UI pass cannot lose it.
        let commands = gpu.renderer.write().update_buffers(
            &gpu.device,
            &gpu.queue,
            &mut encoder,
            &jobs,
            &screen,
        );
        gpu.queue
            .submit(commands.into_iter().chain([encoder.finish()]));
        Ok(ticket)
    }
}
