//! Frame navigation and a pixel-exact, full-canvas image viewport.
use super::*;

pub(super) struct CanvasImage {
    pub canvas: [u32; 2],
    pub image: [u32; 2],
    pub offset: [i32; 2],
    pub empty: bool,
    pub clip_to_canvas: bool,
}

impl Browser {
    pub(super) fn preview(&mut self, ui: &mut egui::Ui) {
        if self
            .selection
            .as_ref()
            .is_some_and(|s| s.kind == AssetKind::Video)
        {
            self.preview_video(ui);
            return;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|s| matches!(s.kind, AssetKind::Audio | AssetKind::SoundBag))
        {
            self.preview_audio(ui);
            return;
        }
        if self.mode.placed().is_some() {
            self.preview_placed(ui);
            return;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|s| matches!(s.kind, AssetKind::Vxl | AssetKind::Model))
        {
            self.preview3d(ui);
            return;
        }
        if let Some(message) = self.vehicle_empty_message() {
            self.canvas_rect = None;
            ui.centered_and_justified(|ui| {
                ui.label(message);
            });
            return;
        }
        let has_format_controls = self.selection.as_ref().is_some_and(|s| {
            matches!(s.kind, AssetKind::Pcx | AssetKind::Picture | AssetKind::Tmp)
        });
        if self.displayed.is_none() && self.request_id.is_none() && !has_format_controls {
            self.empty_image(ui);
            return;
        }
        let mut panes = layout::preview_panes(ui, "image", self.selection.as_ref());
        if let Some(settings) = panes.settings.as_mut() {
            egui::ScrollArea::vertical()
                .id_salt("asset-preview-inspector")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysVisible)
                .auto_shrink([false, false])
                .show(settings, |ui| self.inspector(ui));
        }
        let ui = &mut panes.canvas;
        if self.displayed.is_some() {
            self.canvas(ui);
        } else {
            self.empty_image(ui);
        }
    }

    fn empty_image(&mut self, ui: &mut egui::Ui) {
        self.canvas_rect = None;
        if self.error.is_some() || self.notice.is_some() {
            ui.add_space((ui.available_height() * 0.45 - 70.).max(0.));
            ui.vertical_centered(|ui| {
                ui.set_max_width(ui.available_width().min(440.));
                self.image_diagnostics(ui);
            });
        } else {
            ui.centered_and_justified(|ui| {
                ui.label(if self.request_id.is_some() {
                    tr!(common.loading_game_assets)
                } else {
                    tr!(preview.select_asset_left_open_filename)
                });
            });
        }
    }

    fn format_controls(&mut self, ui: &mut egui::Ui) {
        let Some(selection) = self.selection.as_ref() else {
            return;
        };
        let kind = selection.kind;
        if !matches!(kind, AssetKind::Pcx | AssetKind::Picture | AssetKind::Tmp) {
            return;
        }
        let before = self.image_settings();
        ui.horizontal_wrapped(|ui| match kind {
            AssetKind::Pcx => {
                crate::ui_theme::check(
                    ui,
                    &mut self.options.pcx_color_key,
                    tr!(preview.preview_color_key_exact_rgb_magenta),
                );
            }
            AssetKind::Picture => {
                ui.label(tr!(preview.image_view));
                for (view, label) in [
                    (PictureView::Color, tr!(preview.original_image)),
                    (PictureView::MaskRed, tr!(preview.mask_r)),
                    (PictureView::MaskGreen, tr!(preview.mask_g)),
                    (PictureView::MaskBlue, tr!(preview.mask_b)),
                    (PictureView::MaskAlpha, tr!(preview.mask)),
                ] {
                    ui.selectable_value(&mut self.options.picture_view, view, label);
                }
            }
            AssetKind::Tmp => {
                crate::ui_theme::check(
                    ui,
                    &mut self.options.tmp_template,
                    tr!(preview.whole_template),
                );
                crate::ui_theme::check(ui, &mut self.options.tmp_depth, tr!(preview.depth_data));
            }
            _ => {}
        });
        let note = match kind {
            AssetKind::Pcx => tr!(preview.preview_color_key_does_not_simulate),
            AssetKind::Picture => match self.options.picture_view {
                PictureView::Color => {
                    tr!(preview.composited_source_frames_preserve_file_alpha)
                }
                PictureView::MaskRed => tr!(preview.r_128_marks_team_color_takes),
                PictureView::MaskGreen => tr!(preview.g_128_r_128_marks_unlit),
                PictureView::MaskBlue => tr!(preview.b_data_inspection_channel_does_not),
                PictureView::MaskAlpha => tr!(preview.mask_own_alpha_not_main),
            },
            AssetKind::Tmp if self.options.tmp_depth => {
                tr!(preview.decoded_z_byte_grayscale_0_black)
            }
            _ => "",
        };
        layout::status_line(ui, note);
        self.finish_image_settings(before);
    }

    fn image_diagnostics(&mut self, ui: &mut egui::Ui) {
        if let Some(notice) = &self.notice {
            ui.colored_label(theme::ACCENT, tr!(preview.format_information));
            ui.label(notice);
        }
        if let Some(error) = &self.error {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.colored_label(crate::ui_theme::ERROR, tr!(preview.cannot_preview_asset));
                    egui::ScrollArea::vertical()
                        .id_salt("preview-error")
                        .max_height(90.)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(error).wrap());
                        });
                });
            if ui.button(tr!(common.retry_selected_asset)).clicked() {
                if self.mode.infantry().is_some() {
                    self.request_object();
                } else if let Some(selection) = self.selection.clone() {
                    self.submit(
                        PreviewAction::Decode(selection),
                        false,
                        self.displayed.is_some(),
                    );
                } else if let Some(source) = self.source.clone() {
                    self.mount(source, true);
                }
            }
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        self.format_controls(ui);
        if self.displayed.is_some() {
            self.image_diagnostics(ui);
        }
        let Some(metadata) = self
            .displayed
            .as_ref()
            .map(|displayed| &displayed.metadata)
            .or_else(|| self.request_id.and(self.pending_image_metadata.as_ref()))
        else {
            return;
        };
        if self.selection.is_none() {
            ui.heading(&metadata.name);
        }
        theme::section(ui, tr!(preview.image_details), metadata.kind.label());
        let [width, height] = metadata.canvas_size;
        theme::field(ui, tr!(preview.canvas_size), format!("{width} × {height}"));
        let [width, height] = metadata.actual_size;
        theme::field(ui, tr!(preview.image_size), format!("{width} × {height}"));
        let [x, y] = metadata.offset;
        theme::field(ui, tr!(preview.image_offset), format!("{x}, {y}"));
        ui.separator();

        let busy = self.request_id.is_some();
        let requested = self.selection.as_ref().map_or(metadata.index, |s| s.index);
        let mut next_frame = None;
        let mut playing = self.playing;
        let mut fps = self.preferences.fps;
        let mut native_timing = self.preferences.native_timing;
        let whole_template = metadata.kind == AssetKind::Tmp && self.options.tmp_template;
        let max = metadata.count.saturating_sub(1);
        if self.mode.infantry().is_some() {
            ui.small(tr!(
                object_preview.shp_file_frame_index_max_zero,
                index = metadata.index,
                max = max
            ));
        } else {
            ui.add_enabled_ui(!whole_template && self.displayed.is_some(), |ui| {
                ui.horizontal(|ui| {
                    let frame_label = ui.strong(if metadata.kind == AssetKind::Tmp {
                        tr!(common.subtile)
                    } else {
                        tr!(common.frame)
                    });
                    theme::right_to_left(ui, |ui| {
                        ui.weak(format!("/ {max}"));
                        let mut index = requested;
                        if ui
                            .add(egui::DragValue::new(&mut index).range(0..=max))
                            .labelled_by(frame_label.id)
                            .changed()
                        {
                            next_frame = Some(nearest_index(&metadata.available_indices, index));
                            playing = false;
                        }
                    });
                });
                ui.columns_const(|[left, right]| {
                    for (ui, label, step) in [
                        (left, tr!(common.previous_frame), -1),
                        (right, tr!(common.next_frame), 1),
                    ] {
                        let target = neighbor(&metadata.available_indices, requested, step, false);
                        if ui
                            .add_enabled(target.is_some(), egui::Button::new(label))
                            .clicked()
                        {
                            next_frame = target;
                            playing = false;
                        }
                    }
                });
                if metadata.kind.can_play() {
                    ui.columns_const(|[left, right]| {
                        let play = if self.playing {
                            tr!(common.pause)
                        } else {
                            tr!(common.play)
                        };
                        if left
                            .add_enabled(
                                metadata.available_indices.len() > 1,
                                egui::Button::new(play),
                            )
                            .clicked()
                        {
                            playing = !self.playing;
                        }
                        right.add_enabled(
                            metadata.kind != AssetKind::Picture || !native_timing,
                            egui::DragValue::new(&mut fps)
                                .range(1. ..=30.)
                                .suffix(" fps"),
                        );
                    });
                    if metadata.kind == AssetKind::Picture {
                        crate::ui_theme::check(
                            ui,
                            &mut native_timing,
                            tr!(preview.file_timing_10_ms_minimum),
                        );
                    }
                }
            });
        }
        if metadata.kind == AssetKind::Tmp {
            // Reserve the note even in single-tile mode: changing the template
            // option must not move the view/export controls under the pointer.
            layout::status_line(
                ui,
                if whole_template {
                    tr!(preview.whole_template_mode_shows_all_available)
                } else {
                    ""
                },
            );
        }
        ui.separator();
        let zoom = self.camera.zoom() * ui.ctx().pixels_per_point() * 100.;
        theme::section(ui, tr!(preview.view_zoom), &format!("{zoom:.0}%"));
        ui.columns_const(|[left, right]| {
            if left
                .button(tr!(common.fit_view))
                .on_hover_text(tr!(model.drag_pan_scroll_zoom_double_click))
                .clicked()
            {
                self.camera.reset_fit();
            }
            if right.button("1:1").clicked() {
                self.camera.one_to_one(right.ctx().pixels_per_point());
            }
        });
        ui.add_space(4.);
        let exporting = ui
            .add_enabled(
                self.displayed.is_some() && !busy && self.error.is_none() && !self.exporter.busy(),
                egui::Button::new(tr!(common.export_png))
                    .min_size(egui::vec2(ui.available_width(), 28.)),
            )
            .on_hover_text(tr!(preview.exports_current_image_mask_channel_depth))
            .clicked();
        if exporting {
            playing = false;
        }
        let status = if busy || self.error.is_some() {
            tr!(
                preview.showing_frame_index_requested_frame_not,
                index = metadata.index
            )
        } else if self.exporter.busy() {
            tr!(common.exporting).into()
        } else {
            self.export_status.clone().unwrap_or_default()
        };
        layout::status_line(ui, &status);
        if let Some(displayed) = &self.displayed {
            if displayed.metadata.empty {
                ui.colored_label(
                    theme::ACCENT,
                    tr!(preview.empty_frame_showing_transparent_canvas),
                );
            }
            if exporting
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name(export_filename(&displayed.metadata))
                    .save_file()
            {
                let origin = if metadata.kind == AssetKind::Shp {
                    metadata.offset
                } else {
                    [0, 0]
                };
                self.export_status = None;
                if let Err(error) = self.exporter.start(
                    ui.ctx(),
                    displayed.image.clone(),
                    displayed.canvas,
                    origin,
                    path,
                ) {
                    self.export_status =
                        Some(tr!(common.export_failed, error = format!("{error:#}")));
                }
            }
        }
        egui::CollapsingHeader::new(tr!(common.source_palette))
            .id_salt("preview-source-palette")
            .show(ui, |ui| {
                ui.add(egui::Label::new(tr!(common.source, source = metadata.source)).wrap());
                ui.label(tr!(
                    preview.resolved_file_name,
                    name = metadata.resolved_name
                ));
                ui.label(tr!(preview.palette_value, arg0 = metadata.palette));
                if let Some(ms) = metadata.frame_duration_ms {
                    ui.label(tr!(preview.file_frame_duration_ms_ms, ms = ms));
                }
                if !metadata.view_note.is_empty() {
                    ui.small(metadata.view_note.as_str());
                }
                ui.add(
                    egui::Label::new(tr!(
                        preview.palette_source_source,
                        source = metadata.palette_source
                    ))
                    .wrap(),
                );
                if self.mode.infantry().is_some() {
                    ui.small(tr!(preview.infantry_shp_action_frame_current_map));
                } else {
                    ui.small(tr!(preview.raw_file_preview_art_sequences_building));
                }
            });
        self.publish_image_playing(playing && next_frame.is_none());
        let _ = self.publish_image_timing(fps, native_timing);
        if let Some(index) = next_frame {
            self.frame(index);
        }
    }

    pub(super) fn canvas(&mut self, ui: &mut egui::Ui) {
        let Some(displayed) = &self.displayed else {
            return;
        };
        let texture = displayed.texture.clone();
        let canvas = displayed.canvas;
        let size = [displayed.image.info.width, displayed.image.info.height];
        let offset = if displayed.metadata.kind == AssetKind::Shp {
            displayed.metadata.offset
        } else {
            [0, 0]
        };
        let empty = displayed.metadata.empty;
        self.image_canvas(ui, &texture, canvas, size, offset, empty);
    }

    pub(super) fn image_canvas(
        &mut self,
        ui: &mut egui::Ui,
        texture: &egui::TextureHandle,
        canvas: [u32; 2],
        image: [u32; 2],
        offset: [i32; 2],
        empty: bool,
    ) {
        self.project_image_canvas(
            ui,
            texture,
            CanvasImage {
                canvas,
                image,
                offset,
                empty,
                clip_to_canvas: true,
            },
        );
    }

    pub(super) fn project_image_canvas(
        &mut self,
        ui: &mut egui::Ui,
        texture: &egui::TextureHandle,
        projection: CanvasImage,
    ) {
        let CanvasImage {
            canvas,
            image,
            offset,
            empty,
            clip_to_canvas,
        } = projection;
        let size = ui.available_size().max(egui::vec2(1., 1.));
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::drag());
        self.canvas_rect = Some(rect);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0, theme::PANEL);
        if self.preferences.checkerboard {
            let step = 20.;
            for y in 0..(rect.height() / step).ceil() as usize {
                for x in 0..(rect.width() / step).ceil() as usize {
                    if (x + y) % 2 == 0 {
                        painter.rect_filled(
                            egui::Rect::from_min_size(
                                rect.min + egui::vec2(x as f32 * step, y as f32 * step),
                                egui::vec2(step, step),
                            )
                            .intersect(rect),
                            0,
                            theme::TAB_BAR,
                        );
                    }
                }
            }
        }
        let image_size = egui::vec2(canvas[0].max(1) as f32, canvas[1].max(1) as f32);
        self.camera.view(size, image_size);
        if response.double_clicked() {
            self.camera.reset_fit();
        }
        self.camera.pan(response.drag_delta());
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if let Some(pointer) = response.hover_pos() {
                self.camera
                    .zoom_at((scroll * 0.003).exp(), pointer - rect.center());
            }
        }
        let (zoom, pan) = self.camera.view(size, image_size);
        let bounds = egui::Rect::from_center_size(rect.center() + pan, image_size * zoom);
        painter.rect_stroke(
            bounds,
            0,
            egui::Stroke::new(1., theme::BORDER),
            egui::StrokeKind::Outside,
        );
        if !empty {
            let min = bounds.min + egui::vec2(offset[0] as f32, offset[1] as f32) * zoom;
            let size = egui::vec2(image[0] as f32, image[1] as f32) * zoom;
            painter
                .with_clip_rect(if clip_to_canvas {
                    rect.intersect(bounds)
                } else {
                    rect
                })
                .image(
                    texture.id(),
                    egui::Rect::from_min_size(min, size),
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    egui::Color32::WHITE,
                );
        }
    }
}
