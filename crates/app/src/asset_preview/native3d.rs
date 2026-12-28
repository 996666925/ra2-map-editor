//! Fixed engine raster inspection shares the serial, latest-only CPU worker.
use super::scene_controls::NativeSettings as Settings;
use super::*;
use ra2_map_assets::preview::scene3d::{PartRole3d, RasterSelection3d};

#[path = "native_aircraft.rs"]
mod aircraft;

pub(super) struct NativeView {
    pub enabled: bool,
    metadata: Option<PreviewMetadata>,
    frame: usize,
    facing: u8,
    buffered: bool,
    frame_count: usize,
    remap_enabled: bool,
    remap: [u8; 3],
    free_error: Option<String>,
    pub(super) aircraft: bool,
    shadow: bool,
    aircraft_key: Option<aircraft::Key>,
}

impl Default for NativeView {
    fn default() -> Self {
        Self {
            enabled: false,
            metadata: None,
            frame: 0,
            facing: 0,
            buffered: false,
            frame_count: 1,
            remap_enabled: false,
            remap: [0, 255, 230],
            free_error: None,
            aircraft: false,
            shadow: false,
            aircraft_key: None,
        }
    }
}

fn primary_frame_count(view: &super::view3d::View3d) -> usize {
    view.scene
        .parts
        .iter()
        .filter(|part| part.role == PartRole3d::Body)
        .map(|part| part.poses.len())
        .max()
        .unwrap_or(1)
        .max(1)
}

impl NativeView {
    pub(super) fn accept(&mut self, metadata: &PreviewMetadata) {
        self.metadata = Some(metadata.clone());
        self.frame_count = metadata.count.max(1);
        self.frame = metadata.index.min(self.frame_count - 1);
    }
}

impl Browser {
    fn native_voxel_configuration(&self) -> Settings {
        Settings {
            frame: self.native3d.frame as u32,
            facing: self.native3d.facing,
            buffered: self.native3d.buffered,
            remap_enabled: self.native3d.remap_enabled,
            hsv: self.native3d.remap,
        }
    }
    // GUI sliders can replace a pending latest-only request.
    fn publish_native_voxel(&mut self, settings: &Settings) -> Result<()> {
        ensure!(
            !self.native3d.aircraft && self.native3d.enabled,
            tr!(model.raw_fixed_voxel_configuration_requires)
        );
        // The GUI also supports native-only diagnostics after a failed free
        // decode. Its last raster metadata still supplies the real frame range.
        let count = self
            .view3d
            .as_ref()
            .map(primary_frame_count)
            .unwrap_or(self.native3d.frame_count);
        ensure!(
            (settings.frame as usize) < count,
            tr!(model.frame_exceeds_actual_primary_body_hva)
        );
        self.native3d.frame = settings.frame as usize;
        self.native3d.facing = settings.facing;
        self.native3d.buffered = settings.buffered;
        self.native3d.remap_enabled = settings.remap_enabled;
        self.native3d.remap = settings.hsv;
        self.request_native3d();
        Ok(())
    }
    pub(super) fn switch_native3d(&mut self, enabled: bool) {
        if enabled && self.selection3d.is_none() {
            return;
        }
        if enabled == self.native3d.enabled {
            return;
        }
        if enabled {
            self.native3d.free_error = self.error.clone();
        }
        self.native3d.enabled = enabled;
        self.native3d.metadata = None;
        self.native3d.aircraft_key = None;
        if enabled {
            self.native3d.aircraft = self.native_aircraft_available();
            self.native3d.shadow = false;
        }
        if enabled {
            if let Some(view) = &self.view3d {
                self.native3d.frame_count = primary_frame_count(view);
                self.native3d.frame = view.frame.min(self.native3d.frame_count - 1);
                self.native3d.remap_enabled = view.remap_enabled;
                self.native3d.remap = view.remap;
            } else {
                self.native3d.frame_count = 1;
                self.native3d.frame = 0;
            }
        }
        self.cancel_primary();
        self.request_id = None;
        self.displayed = None;
        self.error = if enabled {
            None
        } else {
            self.native3d.free_error.take()
        };
        self.pause();
        self.pending_export3d = None;
        self.camera.reset_fit();
        if enabled {
            self.request_native3d();
        }
    }

    pub(super) fn request_native3d(&mut self) {
        if !self.native3d.enabled {
            return;
        }
        let Some(mut selection) = self.selection3d.clone() else {
            self.cancel_primary();
            self.request_id = None;
            self.displayed = None;
            self.native3d.aircraft_key = None;
            self.error = Some(tr!(model.vxl_dependencies_no_longer_valid_select).into());
            return;
        };
        // Native projection uses the committed dependency snapshot, never draft text.
        selection.attach_companions = false;
        let mut request = RasterSelection3d {
            selection,
            frame: self.native3d.frame,
            facing: self.native3d.facing,
            use_buffer: self.native3d.buffered,
            remap: self.native3d.remap_enabled.then_some(self.native3d.remap),
            aircraft: None,
        };
        if self.native3d.aircraft {
            match self.native_aircraft_request() {
                Ok(key) => {
                    request = key.request.clone();
                    self.native3d.aircraft_key = Some(key);
                }
                Err(error) => {
                    self.cancel_primary();
                    self.request_id = None;
                    self.displayed = None;
                    self.error = Some(format!("{error:#}"));
                    self.native3d.aircraft_key = None;
                    return;
                }
            }
        } else {
            self.native3d.aircraft_key = None;
        }
        // Never keep pixels from different parameters under the current controls.
        self.displayed = None;
        self.playing = false;
        self.submit(PreviewAction::VxlRaster(request), false, true);
    }

    fn cancel_native3d(&mut self) {
        self.cancel_primary();
        self.request_id = None;
        self.displayed = None;
        self.native3d.aircraft_key = None;
        self.error = Some(tr!(model.fixed_raster_request_cancelled_click_update).into());
    }

    pub(super) fn native3d(&mut self, ui: &mut egui::Ui) {
        let mut update = false;
        let raw_before = self.native_voxel_configuration();
        let mut export = false;
        let mut cancel = false;
        let mut panes = layout::preview_panes(ui, "native-voxel", self.selection.as_ref());
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("native-voxel-inspector")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show(settings, |ui| {
                    update |= self.native_aircraft_inspector(ui);
                    let Some(selection) = &self.selection3d else {
                        return;
                    };
                    if self
                        .selection
                        .as_ref()
                        .is_none_or(|s| s.name != selection.name)
                    {
                        ui.heading(&selection.name);
                    }
                    let view = &mut self.native3d;
                    if !view.aircraft {
                        ui.small(tr!(model.fixed_raster_pinned_engine_primary_vxl));
                    }
                    if view.aircraft {
                        ui.small(tr!(model.fly_uses_secondary_facing_rocket_uses));
                    } else {
                        ui.small(tr!(model.fixed_scale_game_projection_facing_0));
                    }
                    ui.horizontal_wrapped(|ui| {
                        if !view.aircraft {
                            ui.label(tr!(common.facing));
                            update |= ui
                                .add(egui::Slider::new(&mut view.facing, 0..=255))
                                .changed();
                        }
                        let label = ui.label(tr!(model.hva_frame));
                        let last = view.frame_count.saturating_sub(1);
                        update |= ui
                            .add(egui::DragValue::new(&mut view.frame).range(0..=last))
                            .labelled_by(label.id)
                            .changed();
                        if !view.aircraft {
                            update |= crate::ui_theme::check(
                                ui,
                                &mut view.buffered,
                                tr!(model.engine_buffered_path),
                            )
                            .changed();
                        }
                        update |= ui.button(tr!(model.update_comparison)).clicked();
                    });
                    ui.horizontal_wrapped(|ui| {
                        update |= crate::ui_theme::check(
                            ui,
                            &mut view.remap_enabled,
                            tr!(model.house_remap),
                        )
                        .changed();
                    });
                    // Keep one stable row for HSV, including when remapping is off.
                    // Adding/removing it makes all following controls jump in narrow inspectors.
                    ui.add_enabled_ui(view.remap_enabled, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (name, value) in ["H", "S", "V"].into_iter().zip(&mut view.remap) {
                                ui.label(name);
                                update |=
                                    ui.add(egui::DragValue::new(value).range(0..=255)).changed();
                            }
                        });
                    });
                    if let Some(error) = &self.error {
                        ui.colored_label(crate::ui_theme::ERROR, error);
                    }
                    // Preserve only the last committed diagnostics during a parameter
                    // request. Pixels are still revoked immediately by request_native3d.
                    egui::CollapsingHeader::new(tr!(model.model_sources_diagnostics))
                        .id_salt("native-model-diagnostics")
                        .show(ui, |ui| {
                            if let Some(metadata) = &view.metadata {
                                ui.label(metadata.view_note.as_str());
                                ui.small(format!(
                                    "{} · {} · {} × {}",
                                    metadata.source,
                                    metadata.palette,
                                    metadata.canvas_size[0],
                                    metadata.canvas_size[1]
                                ));
                            }
                        });
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(tr!(common.fit_view)).clicked() {
                            self.camera.reset_fit();
                        }
                        if ui.button("1:1").clicked() {
                            self.camera.one_to_one(ui.ctx().pixels_per_point());
                        }
                        crate::ui_theme::check(
                            ui,
                            &mut self.preferences.checkerboard,
                            tr!(model.checkerboard_background),
                        );
                        export = ui
                            .add_enabled(
                                self.displayed.is_some()
                                    && !update
                                    && self.request_id.is_none()
                                    && !self.exporter.busy()
                                    && self.error.is_none(),
                                egui::Button::new(tr!(common.export_png)),
                            )
                            .clicked();
                        cancel = ui
                            .add_enabled(
                                self.request_id.is_some(),
                                egui::Button::new(tr!(model.cancel_loading)),
                            )
                            .clicked();
                    });
                    let status = if self.request_id.is_some() {
                        tr!(model.generating_fixed_game_raster).into()
                    } else if self.exporter.busy() {
                        tr!(common.exporting).into()
                    } else if view
                        .metadata
                        .as_ref()
                        .is_some_and(|metadata| metadata.empty)
                    {
                        tr!(model.current_fixed_facing_produces_empty_image).into()
                    } else {
                        self.export_status.clone().unwrap_or_default()
                    };
                    layout::status_line(ui, &status);
                    ui.small(tr!(model.drag_pan_wheel_zoom_double_click));
                });
        }
        let ui = &mut panes.canvas;
        if cancel {
            self.cancel_native3d();
        } else if update {
            if self.native3d.aircraft {
                self.request_native3d();
            } else {
                let settings = self.native_voxel_configuration();
                // Controls are a draft until the complete configuration validates.
                self.native3d.frame = raw_before.frame as usize;
                self.native3d.facing = raw_before.facing;
                self.native3d.buffered = raw_before.buffered;
                self.native3d.remap_enabled = raw_before.remap_enabled;
                self.native3d.remap = raw_before.hsv;
                if let Err(error) = self.publish_native_voxel(&settings) {
                    self.error = Some(format!("{error:#}"));
                }
            }
        }
        self.sync_native_aircraft_request();
        if export
            && let Some(displayed) = &self.displayed
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("PNG", &["png"])
                .set_file_name(export_filename(&displayed.metadata))
                .save_file()
        {
            self.export_status = None;
            if let Err(error) = self.exporter.start(
                ui.ctx(),
                displayed.image.clone(),
                displayed.canvas,
                [0, 0],
                path,
            ) {
                self.export_status = Some(tr!(common.export_failed, error = format!("{error:#}")));
            }
        }
        if self.displayed.is_some() {
            self.canvas(ui);
        } else {
            self.canvas_rect = None;
            ui.centered_and_justified(|ui| {
                ui.label(if self.request_id.is_some() {
                    tr!(model.generating_fixed_game_raster)
                } else {
                    tr!(model.fixed_game_raster_unavailable_check)
                });
            });
        }
    }
}
