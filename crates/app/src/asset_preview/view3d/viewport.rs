//! Free 3D viewport. Use one pose and one camera for drawing and PNG capture.
use super::*;
use crate::asset_preview::scene_controls::CameraOperation as CameraOp;
use ra2_map_assets::preview::model3d::ModelAircraftPose3d;
use ra2_map_render::asset_preview3d::Frame3d;

impl Browser {
    pub(super) fn draw_model_viewport(&mut self, ui: &mut egui::Ui, export: bool) {
        // The inspector may have replaced the scene or started an ART request.
        let placement_error = self.active_aircraft_placement_error();
        let (aircraft_pose, model_shadows) = self.aircraft_frame_state();
        let Some(view) = &mut self.view3d else {
            self.canvas_rect = None;
            return;
        };
        let size = ui.available_size().max(egui::vec2(1., 1.));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
        self.canvas_rect = Some(rect);

        paint_background(
            ui,
            rect,
            view.background[3] == 0. && self.preferences.checkerboard,
        );
        if let Some(error) = placement_error {
            self.reject_pending_export(&error);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                error,
                egui::FontId::proportional(14.),
                theme::ERROR,
            );
            return;
        }
        let Some(current_bounds) = view.frame_bounds_with_aircraft(aircraft_pose, model_shadows)
        else {
            self.reject_pending_export(tr!(model.no_visible_geometry_cannot_export_3d));
            show_empty_viewport(ui, rect);
            return;
        };
        let swept_bounds = view.animation_bounds(aircraft_pose, model_shadows);
        let bounds = swept_bounds.unwrap_or(current_bounds);
        let aspect = (rect.width() / rect.height().max(1.)).clamp(0.01, 100.);
        view.update_camera(ui, &response, rect, bounds, aspect);
        // Fitting each pose of an unbounded GLB clip would chase the animation.
        if self.playing && view.scene.model.is_some() && swept_bounds.is_none() {
            view.auto_fit = false;
        }

        let Some(renderer) = self.renderer3d.clone() else {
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
        let size = [
            (rect.width() * ppp).round().max(1.) as u32,
            (rect.height() * ppp).round().max(1.) as u32,
        ];
        let frame = Arc::new(view.render_frame(size, aspect, bounds, aircraft_pose, model_shadows));
        if let Err(error) = self.process_model_export(ui.ctx(), &renderer, rect, &frame, export) {
            self.export_status = Some(tr!(common.export_failed, error = error));
        }
        self.paint_model_frame(ui, &renderer, rect, frame);
    }

    fn reject_pending_export(&mut self, error: &str) {
        if self.pending_export3d.take().is_some() {
            self.export_status = Some(error.to_owned());
        }
    }

    fn process_model_export(
        &mut self,
        ctx: &egui::Context,
        renderer: &Arc<Renderer3d>,
        rect: egui::Rect,
        frame: &Arc<Frame3d>,
        export: bool,
    ) -> Result<()> {
        let automated = self
            .pending_export3d
            .take()
            .filter(|_| !self.game_model_pending());
        if !export && automated.is_none() {
            return Ok(());
        }
        self.playing = false;
        let Some(path) = automated.or_else(|| choose_export_path(&frame.scene.name)) else {
            return Ok(());
        };
        let device = self
            .device3d
            .clone()
            .context(tr!(model.value_3d_gpu_not_connected))?;
        let (draw, ticket) = renderer
            .callback_with_readback(rect, frame.clone())
            .map_err(anyhow::Error::msg)?;
        self.exporter.start3d(ctx, device, ticket, path)?;
        self.export_draw3d = Some((ctx.cumulative_frame_nr(), draw));
        Ok(())
    }

    fn paint_model_frame(
        &self,
        ui: &egui::Ui,
        renderer: &Arc<Renderer3d>,
        rect: egui::Rect,
        frame: Arc<Frame3d>,
    ) {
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
                theme::ERROR,
            );
        }
    }
}

impl View3d {
    fn update_camera(
        &mut self,
        ui: &egui::Ui,
        response: &egui::Response,
        rect: egui::Rect,
        bounds: Bounds3,
        aspect: f32,
    ) {
        if self.auto_fit
            && (self.fit_dirty
                || (self.last_aspect - aspect).abs() > 0.0001
                || self.last_fit_bounds != Some(bounds))
        {
            self.camera.fit(bounds, aspect);
            self.fit_dirty = false;
            self.last_aspect = aspect;
            self.last_fit_bounds = Some(bounds);
        }

        if !response.hovered() && !response.dragged() {
            return;
        }
        let delta = ui.input(|i| i.pointer.delta());
        let shift = ui.input(|i| i.modifiers.shift);
        if response.dragged_by(egui::PointerButton::Secondary)
            || (response.dragged_by(egui::PointerButton::Primary) && shift)
        {
            self.inspection_camera_command(
                &CameraOp::Pan {
                    delta_points: [delta.x, delta.y],
                    viewport_height_points: rect.height(),
                },
                false,
            );
        } else if response.dragged_by(egui::PointerButton::Primary) {
            // Orbit moves the camera around the model; invert horizontal
            // input so the visible model surface follows the pointer.
            self.inspection_camera_command(
                &CameraOp::Orbit {
                    delta_radians: [-delta.x * 0.008, delta.y * 0.008],
                },
                false,
            );
        }

        if response.hovered() {
            let scroll = ui.input_mut(|input| std::mem::take(&mut input.smooth_scroll_delta.y));
            if scroll != 0. {
                // egui reports point deltas; camera consumes normalized wheel units.
                self.inspection_camera_command(
                    &CameraOp::Zoom {
                        scroll_units: (scroll * 0.03).clamp(-100., 100.),
                    },
                    false,
                );
            }
        }
        if response.double_clicked()
            || (!ui.ctx().egui_wants_keyboard_input() && ui.input(|i| i.key_pressed(egui::Key::F)))
        {
            self.reset_model_fit();
            self.camera.fit(bounds, aspect);
        }
    }

    fn render_frame(
        &self,
        size: [u32; 2],
        aspect: f32,
        bounds: Bounds3,
        aircraft_pose: Option<ModelAircraftPose3d>,
        model_shadows: bool,
    ) -> Frame3d {
        let game = self.active_game();
        let angle = self.light_angle.to_radians();
        Frame3d {
            scene: self.scene.clone(),
            view_projection: self.camera.matrix(aspect, bounds),
            eye: self.camera.position(),
            frame_index: self.frame,
            model_clip: self.model_clip,
            model_seconds: self.model_seconds,
            model_shadows,
            model_game_frames: game.map(|game| game.frames.clone()),
            model_ground_pose: game.and_then(|g| g.ground_enabled.then_some(g.ground_pose)),
            model_aircraft_pose: aircraft_pose,
            visible: game.map_or_else(|| self.visible.clone(), |game| game.visible.clone()),
            style: self.style,
            remap: self.remap_enabled.then_some(self.remap),
            grid: self.grid,
            axes: self.axes,
            background: self.background,
            size,
            turret_yaw: self.turret_yaw.to_radians(),
            barrel_pitch: self.barrel_pitch.to_radians(),
            light_direction: [angle.cos() * 0.75, angle.sin() * 0.75, 0.65],
            light_intensity: self.light_intensity,
            ambient: self.ambient,
        }
    }
}

fn choose_export_path(name: &str) -> Option<PathBuf> {
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    rfd::FileDialog::new()
        .add_filter("PNG", &["png"])
        .set_file_name(format!("{stem}-view.png"))
        .save_file()
}

fn paint_background(ui: &egui::Ui, rect: egui::Rect, checkerboard: bool) {
    ui.painter()
        .rect_filled(rect, 0., egui::Color32::from_rgb(20, 24, 30));

    if !checkerboard {
        return;
    }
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

fn show_empty_viewport(ui: &mut egui::Ui, rect: egui::Rect) {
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
}
