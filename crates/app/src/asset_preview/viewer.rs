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
        if self.placed_view.is_some() {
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
        let mut panes = layout::preview_panes(ui, "image");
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
            self.canvas_rect = None;
            ui.centered_and_justified(|ui| {
                ui.label(if self.request_id.is_some() {
                    tr!("正在加载真实游戏资源…")
                } else {
                    tr!("从左侧选择资源，或输入文件名打开。")
                });
            });
        }
    }

    fn format_controls(&mut self, ui: &mut egui::Ui) {
        let Some(selection) = self.selection.as_ref() else {
            return;
        };
        let kind = selection.kind;
        let before = self.options.clone();
        ui.horizontal_wrapped(|ui| match kind {
            AssetKind::Pcx => {
                ui.checkbox(
                    &mut self.options.pcx_color_key,
                    tr!("预览透明键：精确 RGB 洋红"),
                );
            }
            AssetKind::Picture => {
                ui.label(tr!("图片视图"));
                for (view, label) in [
                    (PictureView::Color, tr!("原图")),
                    (PictureView::MaskRed, tr!("遮罩 R")),
                    (PictureView::MaskGreen, tr!("遮罩 G")),
                    (PictureView::MaskBlue, tr!("遮罩 B")),
                    (PictureView::MaskAlpha, tr!("遮罩 A")),
                ] {
                    ui.selectable_value(&mut self.options.picture_view, view, label);
                }
            }
            AssetKind::Tmp => {
                ui.checkbox(&mut self.options.tmp_template, tr!("整模板"));
                ui.checkbox(&mut self.options.tmp_depth, tr!("深度数据"));
            }
            _ => {}
        });
        let note = match kind {
            AssetKind::Pcx => tr!("预览透明键不模拟游戏的 RGB565 透明规则。"),
            AssetKind::Picture => match self.options.picture_view {
                PictureView::Color => {
                    tr!("源图合成帧；保留文件 Alpha，不执行 PictureSize、阵营换色或光照。")
                }
                PictureView::MaskRed => tr!("R≥128 标记阵营色，优先于 G；此处仅显示通道灰度。"),
                PictureView::MaskGreen => tr!("G≥128 且 R<128 标记免光照；此处仅显示通道灰度。"),
                PictureView::MaskBlue => tr!("B 为数据检查通道，不参与游戏 Picture 分类。"),
                PictureView::MaskAlpha => tr!("A 为遮罩自身 Alpha，不是主图透明度。"),
            },
            AssetKind::Tmp if self.options.tmp_depth => {
                tr!("解码 Z 字节灰度：0 黑、255 白；缺省 Z 也为零，不是世界高度。")
            }
            _ => "",
        };
        if matches!(kind, AssetKind::Pcx | AssetKind::Picture | AssetKind::Tmp) {
            layout::status_line(ui, note);
        }
        if self.options != before {
            self.playing = false;
            let mut selection = self.selection.clone().unwrap();
            selection.options = self.options.clone();
            self.selection = Some(selection.clone());
            let metadata = self
                .displayed
                .take()
                .map(|displayed| displayed.metadata)
                .or_else(|| self.pending_image_metadata.clone());
            self.submit(PreviewAction::Decode(selection), false, true);
            // Retain navigation/layout metadata only; old pixels must never
            // be presented or exported as the newly requested mask/depth view.
            self.pending_image_metadata = metadata;
        }
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        self.format_controls(ui);
        if let Some(notice) = &self.notice {
            ui.colored_label(theme::ACCENT, tr!("格式说明"));
            ui.label(notice);
        }
        if let Some(error) = &self.error {
            egui::Frame::new()
                .fill(theme::SURFACE)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.colored_label(egui::Color32::LIGHT_RED, tr!("无法预览资源"));
                    if self.object_view.is_some() {
                        ui.add(egui::Label::new(error).wrap());
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt("preview-error")
                            .max_height(90.)
                            .show(ui, |ui| {
                                ui.label(error);
                            });
                    }
                });
            if ui.button(tr!("重试所选资源")).clicked() {
                if self.object_view.is_some() {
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
        let Some(metadata) = self
            .displayed
            .as_ref()
            .map(|displayed| &displayed.metadata)
            .or_else(|| self.request_id.and(self.pending_image_metadata.as_ref()))
        else {
            return;
        };
        ui.heading(&metadata.name);
        ui.small(tr!(
            "画布 {width} × {height} · 图像 {image_width} × {image_height} · 偏移 {x}, {y}",
            width = metadata.canvas_size[0],
            height = metadata.canvas_size[1],
            image_width = metadata.actual_size[0],
            image_height = metadata.actual_size[1],
            x = metadata.offset[0],
            y = metadata.offset[1]
        ));
        ui.collapsing(tr!("来源与调色板"), |ui| {
            ui.add(egui::Label::new(tr!("来源：{arg0}", arg0 = metadata.source)).wrap());
            ui.label(tr!("实际文件：{name}", name = metadata.resolved_name));
            ui.label(tr!("调色板：{arg0}", arg0 = metadata.palette));
            if let Some(ms) = metadata.frame_duration_ms {
                ui.label(tr!("文件帧时长：{ms} 毫秒", ms = ms));
            }
            if !metadata.view_note.is_empty() {
                ui.small(&metadata.view_note);
            }
            ui.add(
                egui::Label::new(tr!(
                    "调色板来源：{source}",
                    source = metadata.palette_source
                ))
                .wrap(),
            );
            if self.object_view.is_some() {
                ui.small(tr!("当前地图的步兵 SHP 动作帧，使用资源调色板。"));
            } else {
                ui.small(tr!(
                    "原始文件预览，不执行 ART 动画序列、建筑部件组合或体素渲染。"
                ));
            }
        });
        let busy = self.request_id.is_some();
        let requested = self.selection.as_ref().map_or(metadata.index, |s| s.index);
        let mut next_frame = None;
        let whole_template = metadata.kind == AssetKind::Tmp && self.options.tmp_template;
        if self.object_view.is_some() {
            ui.small(tr!(
                "SHP 文件帧：{index} / {max}（从 0 开始）",
                index = metadata.index,
                max = metadata.count.saturating_sub(1)
            ));
        } else {
            ui.add_enabled_ui(!whole_template && self.displayed.is_some(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    let frame_label = ui.label(if metadata.kind == AssetKind::Tmp {
                        tr!("子块")
                    } else {
                        tr!("帧")
                    });
                    let previous = neighbor(&metadata.available_indices, requested, -1, false);
                    if ui
                        .add_enabled(previous.is_some(), egui::Button::new(tr!("上一帧")))
                        .clicked()
                    {
                        next_frame = previous;
                        self.playing = false;
                    }
                    let mut index = requested;
                    let max = metadata.count.saturating_sub(1);
                    if ui
                        .add(egui::DragValue::new(&mut index).range(0..=max))
                        .labelled_by(frame_label.id)
                        .changed()
                    {
                        next_frame = Some(nearest_index(&metadata.available_indices, index));
                        self.playing = false;
                    }
                    ui.label(format!("/ {max}"));
                    let next = neighbor(&metadata.available_indices, requested, 1, false);
                    if ui
                        .add_enabled(next.is_some(), egui::Button::new(tr!("下一帧")))
                        .clicked()
                    {
                        next_frame = next;
                        self.playing = false;
                    }
                    if metadata.kind.can_play() {
                        if ui
                            .add_enabled(
                                metadata.available_indices.len() > 1,
                                egui::Button::new(if self.playing {
                                    tr!("暂停")
                                } else {
                                    tr!("播放")
                                }),
                            )
                            .clicked()
                        {
                            self.playing = !self.playing;
                            self.presented_at = Instant::now();
                        }
                        if metadata.kind == AssetKind::Picture {
                            ui.checkbox(
                                &mut self.preferences.native_timing,
                                tr!("文件时序（最短 10ms）"),
                            );
                        }
                        ui.add_enabled(
                            metadata.kind != AssetKind::Picture || !self.preferences.native_timing,
                            egui::DragValue::new(&mut self.preferences.fps)
                                .range(1. ..=30.)
                                .suffix(" fps"),
                        );
                    }
                });
            });
        }
        if metadata.kind == AssetKind::Tmp {
            // Reserve the note even in single-tile mode: changing the template
            // option must not move the view/export controls under the pointer.
            layout::status_line(
                ui,
                if whole_template {
                    tr!("整模板模式显示全部有效子块；逐块导航暂时禁用。")
                } else {
                    ""
                },
            );
        }
        let mut exporting = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(tr!("适应视图"))
                .on_hover_text(tr!("拖动平移 · 滚轮缩放 · 双击适应视图"))
                .clicked()
            {
                self.camera.reset_fit();
            }
            if ui.button("1:1").clicked() {
                self.camera.one_to_one(ui.ctx().pixels_per_point());
            }
            ui.label(format!(
                "{:.0}%",
                self.camera.zoom() * ui.ctx().pixels_per_point() * 100.
            ));
            if ui
                .add_enabled(
                    self.displayed.is_some()
                        && !busy
                        && self.error.is_none()
                        && !self.exporter.busy(),
                    egui::Button::new(tr!("导出 PNG…")),
                )
                .on_hover_text(tr!("导出保存当前视图：原图、遮罩通道或深度图，不含背景。"))
                .clicked()
            {
                exporting = true;
                self.playing = false;
            }
        });
        let status = if busy || self.error.is_some() {
            tr!(
                "当前显示帧 {index}（请求帧尚未就绪）",
                index = metadata.index
            )
        } else if self.exporter.busy() {
            tr!("正在导出…").into()
        } else {
            self.export_status.clone().unwrap_or_default()
        };
        layout::status_line(ui, &status);
        if let Some(displayed) = &self.displayed {
            if displayed.metadata.empty {
                ui.colored_label(theme::ACCENT, tr!("此帧为空白帧，显示透明画布。"));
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
                        Some(tr!("导出失败：{error}", error = format!("{error:#}")));
                }
            }
        }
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
        painter.rect_filled(rect, 0, theme::SURFACE);
        if self.preferences.checkerboard {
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
                            0,
                            theme::BACKGROUND,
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
            egui::Stroke::new(1., theme::MUTED),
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
