//! P7 opt-in native probes. Register as a child of video to keep view fields private.
use super::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Default)]
struct Targets {
    labels: BTreeMap<String, egui::Pos2>,
    movie_mesh: bool,
}

#[derive(Clone)]
struct Click {
    point: egui::Pos2,
    step: u8,
    playing: bool,
}

fn targets_id() -> egui::Id {
    egui::Id::unique("p7-native-video-targets")
}

fn click_id() -> egui::Id {
    egui::Id::unique("p7-native-video-click")
}

fn observe_shape(
    shape: &egui::epaint::Shape,
    clip: egui::Rect,
    movie_texture: Option<egui::TextureId>,
    targets: &mut Targets,
) {
    match shape {
        egui::epaint::Shape::Text(text) => {
            let point = text.pos + text.galley.rect.center().to_vec2();
            if clip.contains(point) {
                targets.labels.insert(text.galley.text().to_owned(), point);
            }
        }
        egui::epaint::Shape::Mesh(mesh)
            if movie_texture == Some(mesh.texture_id) && clip.intersects(mesh.calc_bounds()) =>
        {
            targets.movie_mesh = true;
        }
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                observe_shape(shape, clip, movie_texture, targets);
            }
        }
        _ => {}
    }
}

fn fit_movie(canvas: egui::Rect, width: u32, height: u32) -> egui::Rect {
    let size = egui::vec2(width as f32, height as f32);
    let scale = (canvas.width() / size.x).min(canvas.height() / size.y);
    egui::Rect::from_center_size(canvas.center(), size * scale)
}

fn sample_grid(
    image: &egui::ColorImage,
    viewport: egui::Rect,
    fitted: egui::Rect,
) -> Result<Vec<[u8; 4]>> {
    ensure!(
        viewport.contains_rect(fitted) && fitted.width() >= 16. && fitted.height() >= 16.,
        "Movie rectangle is outside the native screenshot"
    );
    let [width, height] = image.resolution();
    ensure!(width > 0 && height > 0, "Empty native screenshot");
    let mut pixels = Vec::with_capacity(128);
    for row in 0..8 {
        for column in 0..16 {
            let point = fitted.min
                + egui::vec2(
                    fitted.width() * (column as f32 + 0.5) / 16.,
                    fitted.height() * (row as f32 + 0.5) / 8.,
                );
            let x = ((point.x - viewport.left()) * width as f32 / viewport.width()) as usize;
            let y = ((point.y - viewport.top()) * height as f32 / viewport.height()) as usize;
            ensure!(x < width && y < height, "Movie sample outside screenshot");
            pixels.push(image.pixels()[y * width + x].to_array());
        }
    }
    Ok(pixels)
}

impl Browser {
    pub(crate) fn smoke_video_ui(&self, ctx: &egui::Context, layer: egui::LayerId) {
        let mut targets = Targets::default();
        let movie_texture = self.smoke_video_texture();
        let popups = ctx.memory(|memory| {
            memory
                .layer_ids()
                .filter(|layer| layer.order == egui::Order::Foreground)
                .collect::<Vec<_>>()
        });
        ctx.graphics(|graphics| {
            for layer in std::iter::once(layer).chain(popups) {
                if let Some(list) = graphics.get(layer) {
                    for entry in list.all_entries() {
                        observe_shape(&entry.shape, entry.clip_rect, movie_texture, &mut targets);
                    }
                }
            }
        });
        ctx.data_mut(|data| data.insert_temp(targets_id(), targets));
    }

    pub(crate) fn smoke_video_input(&self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(mut click) = ctx.data(|data| data.get_temp::<Click>(click_id())) else {
            return;
        };
        if click.step >= 3 {
            ctx.data_mut(|data| data.remove::<Click>(click_id()));
            return;
        }
        let playing = self
            .video_view
            .as_ref()
            .is_some_and(|view| view.state().playing);
        if !Self::smoke_video_transport_allowed(ctx, playing) {
            input
                .events
                .push(egui::Event::PointerMoved(egui::pos2(-1000., -1000.)));
            input.events.push(egui::Event::PointerButton {
                pos: egui::pos2(-1000., -1000.),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: egui::Modifiers::NONE,
            });
            ctx.data_mut(|data| data.remove::<Click>(click_id()));
            return;
        }
        input.events.push(match click.step {
            0 => egui::Event::PointerMoved(click.point),
            step => egui::Event::PointerButton {
                pos: click.point,
                button: egui::PointerButton::Primary,
                pressed: step == 1,
                modifiers: egui::Modifiers::NONE,
            },
        });
        click.step += 1;
        ctx.data_mut(|data| data.insert_temp(click_id(), click));
        ctx.request_repaint();
    }

    pub(crate) fn smoke_video_input_pending(ctx: &egui::Context) -> bool {
        ctx.data(|data| data.get_temp::<Click>(click_id()).is_some())
    }

    pub(crate) fn smoke_video_click(&self, ctx: &egui::Context, label: &str) -> bool {
        if Self::smoke_video_input_pending(ctx) {
            return false;
        }
        let point = ctx
            .data(|data| data.get_temp::<Targets>(targets_id()))
            .and_then(|targets| targets.labels.get(label).copied());
        let Some(point) = point else { return false };
        let playing = self
            .video_view
            .as_ref()
            .is_some_and(|view| view.state().playing);
        ctx.data_mut(|data| {
            data.insert_temp(
                click_id(),
                Click {
                    point,
                    step: 0,
                    playing,
                },
            )
        });
        ctx.request_repaint();
        true
    }

    /// Same guard as audio smoke. Production toggle may call this after polling,
    /// to prevent a queued Pause from becoming Play at an EOF boundary.
    pub(super) fn smoke_video_transport_allowed(ctx: &egui::Context, playing: bool) -> bool {
        ctx.data(|data| data.get_temp::<Click>(click_id()))
            .is_none_or(|click| click.playing == playing)
    }

    /// Configure only an already paused load, before any scripted Play. Zero
    /// gain stays safe even if the window stalls while playback is running.
    pub(crate) fn smoke_video_silent(&mut self) -> Result<()> {
        let mut state = self
            .video_view
            .as_ref()
            .context("Movie view missing")?
            .state_mut();
        let view = &mut *state;
        ensure!(!view.playing, "Movie must load paused");
        view.volume = 0.;
        if let Some(output) = &view.output {
            output.volume(0.);
        }
        Ok(())
    }

    /// Invoke exactly the seek operation used by the production frame slider.
    pub(crate) fn smoke_video_seek(&mut self, frame: usize) -> Result<()> {
        let mut state = self
            .video_view
            .as_ref()
            .context("Movie view missing")?
            .state_mut();
        let view = &mut *state;
        ensure!(
            !view.playing && frame < view.info.frame_count,
            "Invalid paused movie seek"
        );
        view.seek(frame)
    }

    pub(crate) fn smoke_video_output_release_probe(&self) -> Option<Box<dyn Fn() -> bool>> {
        self.video_view
            .as_ref()?
            .state()
            .output
            .as_ref()
            .map(|output| output.smoke_release_probe())
    }

    pub(crate) fn smoke_video_texture(&self) -> Option<egui::TextureId> {
        self.video_view
            .as_ref()?
            .state()
            .texture
            .as_ref()
            .map(|texture| texture.id())
    }

    pub(crate) fn smoke_video_textures_released(
        ctx: &egui::Context,
        textures: &[egui::TextureId],
    ) -> bool {
        let manager = ctx.tex_manager();
        let manager = manager.read();
        textures.iter().all(|id| manager.meta(*id).is_none())
    }

    /// Presentation geometry is deliberately not a readiness signal: the
    /// loading placeholder also owns a canvas before a movie has been accepted.
    pub(crate) fn smoke_video_initialization_stage(snapshot: &Value) -> &'static str {
        if snapshot["error"].as_str().is_some()
            || snapshot["audio_error"].as_str().is_some()
            || snapshot["failed"] == true
        {
            return "failed";
        }
        if snapshot["request_pending"] == true {
            return "loading";
        }
        if snapshot["view"] != true {
            return "awaiting-view";
        }
        if !snapshot["decode_pending"].is_null()
            || !snapshot["warmup"].is_null()
            || !snapshot["future_picture"].is_null()
            || snapshot["reached"] != true
        {
            return "decoding";
        }
        if snapshot["texture"] != true
            || !snapshot["transport"]["upload_pending"].is_null()
            || snapshot["transport"]["uploaded_frame"] != snapshot["frame"]
            || snapshot["generation"].is_null()
            || snapshot["transport"]["uploaded_generation"] != snapshot["generation"]
        {
            return "uploading";
        }
        if snapshot["playing"] != false {
            return "awaiting-pause";
        }
        "ready"
    }

    fn with_video_initialization_diagnostics(&self, mut snapshot: Value) -> Value {
        let initialization = &self.video_initialization;
        let stage = Self::smoke_video_initialization_stage(&snapshot);
        snapshot["initialization"] = json!({
            "stage":stage,
            "request_id":self.request_id,
            "pending_video_request":self.pending_video_initialization(),
            "elapsed_since_submit_seconds":initialization.submitted.map(|at|at.elapsed().as_secs_f64()),
            "logic_polls":initialization.logic_polls,"ui_polls":initialization.ui_polls,
            "responses":initialization.responses,"rejected_id":initialization.rejected_id,
            "rejected_source":initialization.rejected_source,
            "scope":"Browser submission/reception only; worker open/probe state is not observed"
        });
        snapshot
    }

    pub(crate) fn smoke_video_snapshot(&self) -> Value {
        let Some(view) = &self.video_view else {
            return self.with_video_initialization_diagnostics(json!({
                "view":false,"request_pending":self.request_id.is_some(),
                "error":self.error,"canvas":self.canvas_rect.is_some()}));
        };

        let state = view.state();
        let view = &*state;
        let status = view.output.as_ref().map(|output| output.status());
        let output_queue = view.output.as_ref().map(|output| {
            let (bytes, packets, byte_limit, packet_limit) = output.smoke_queue_usage();
            json!({"retained_bytes":bytes,"packets":packets,
                "byte_limit":byte_limit,"packet_limit":packet_limit})
        });
        let mut snapshot = json!({"view":true,"name":view.name,"resolved_name":view.resolved_name,
            "source":view.source,"fallback_note":view.fallback_note,
            "format":format!("{:?}",view.info.format),
            "size":[view.info.width,view.info.height],"frames":view.info.frame_count,
            "fps":[view.info.fps_num,view.info.fps_den],"frame":view.frame,
            "audio_tracks":view.info.audio_tracks.len(),"track":view.track,"volume":view.volume,
            "audio_sample_rate":view.track.and_then(|selected| view.info.audio_tracks.iter()
                .find(|track| track.track_index == selected).map(|track| track.sample_rate)),
            "playing":view.playing,"seconds":view.seconds(),"generation":view.generation,
            "request_pending":self.request_id.is_some(),"decode_pending":view.pending,
            "warmup":view.warmup,"future_picture":view.picture.as_ref().map(|frame|frame.index),
            "batch_pcm_bytes":view.chunks.iter().map(|chunk|std::mem::size_of_val(chunk.samples.as_slice())).sum::<usize>(),
            "texture":view.texture.is_some(),"output_owner":view.output.is_some(),
            "reached":view.reached,"failed":view.failed,"error":self.error,"audio_error":view.audio_error,
            "input_bytes":view.info.input_bytes,"working_bytes":view.info.reserved_working_bytes,
            "clock":match view.clock {Clock::Wall=>"wall",Clock::Audio=>"audio",Clock::Waiting=>"waiting"},
            "device":status.map(|status|json!({"ready":status.ready,"playing":status.playing,
                "seconds":status.seconds,"finished":status.finished,"starved":status.starved,
                "pending_seconds":status.pending_seconds,
                "underruns":status.underruns,"error":status.error}))});
        snapshot["transport"] = json!({
            "ticks":view.transport_ticks,"texture_uploads":view.texture_uploads,
            "uploaded_frame":view.uploaded_frame,"uploaded_generation":view.uploaded_generation,
            "last_tick_age_seconds":view.last_tick.elapsed().as_secs_f64(),
            "upload_pending":view.upload.as_ref().map(|picture|picture.index),
            "upload_bytes":view.upload.as_ref().map_or(0, |picture|picture.rgba.len()),
            "seek_clock_held":view.seek_clock_held,"next_frame":view.next_frame
        });
        snapshot["output_identity"] = view
            .output
            .as_ref()
            .map(|output| output.smoke_identity())
            .into();
        snapshot["audio_eof"] = view.audio_eof.into();
        // The accepted final step has decoded its audio through AudioStep::Done,
        // then its last declared picture; pending presentation is also drained.
        snapshot["decoder_at_end"] = (view.next_frame == view.info.frame_count
            && view.reached
            && view.pending.is_none()
            && view.warmup.is_none()
            && view.picture.is_none()
            && view.paused_picture.is_none())
        .into();
        snapshot["batch_pcm_capacity_bytes"] = view
            .chunks
            .iter()
            .map(|chunk| chunk.samples.capacity() * size_of::<f32>())
            .sum::<usize>()
            .into();
        snapshot["batch_pcm_packets"] = view.chunks.len().into();
        snapshot["output_queue"] = output_queue.unwrap_or(Value::Null);
        self.with_video_initialization_diagnostics(snapshot)
    }

    pub(crate) fn smoke_video_ready(&self) -> Result<bool> {
        if let Some(error) = &self.error {
            anyhow::bail!("P7 video failed: {error}");
        }
        Ok(self.request_id.is_none()
            && self.video_view.as_ref().is_some_and(|view| {
                let state = view.state();
                let view = &*state;
                !view.failed
                    && !view.playing
                    && view.pending.is_none()
                    && view.warmup.is_none()
                    && view.picture.is_none()
                    && view.texture.is_some()
                    && view.upload.is_none()
                    && view.uploaded_frame == Some(view.frame)
                    && view.uploaded_generation == view.generation
                    && view.reached
            }))
    }

    pub(crate) fn smoke_video_window(
        &self,
        ctx: &egui::Context,
        image: &egui::ColorImage,
        path: &Path,
        webm_fixture: bool,
    ) -> Result<Value> {
        ensure!(
            self.smoke_video_ready()?,
            "Native capture requires settled paused movie"
        );
        ensure!(
            ctx.data(|data| data.get_temp::<Targets>(targets_id()))
                .is_some_and(|targets| targets.movie_mesh),
            "Movie texture was not painted in the production window"
        );
        let view = self
            .video_view
            .as_ref()
            .context("Movie capture lost view")?;
        let state = view.state();
        let view = &*state;
        let canvas = self.canvas_rect.context("Movie canvas missing")?;
        let fitted = fit_movie(canvas, view.info.width, view.info.height);
        let pixels = sample_grid(image, ctx.viewport_rect(), fitted)?;
        ensure!(
            pixels.iter().all(|pixel| pixel[3] == 255),
            "Movie screenshot is not opaque"
        );
        let fixture_matches = pixels
            .iter()
            .filter(|pixel| {
                pixel[..3]
                    .iter()
                    .zip([48u8, 128, 192])
                    .all(|(actual, expected)| actual.abs_diff(expected) <= 8)
            })
            .count();
        ensure!(
            !webm_fixture || fixture_matches == pixels.len(),
            "WebM native canvas differs from fixture RGB"
        );
        let rgba: Vec<_> = image
            .pixels()
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        let [width, height] = image.resolution();
        image::save_buffer(
            path,
            &rgba,
            u32::try_from(width)?,
            u32::try_from(height)?,
            image::ColorType::Rgba8,
        )?;
        Ok(
            json!({"screenshot":path,"canvas_points":[canvas.left(),canvas.top(),canvas.width(),canvas.height()],
            "movie_points":[fitted.left(),fitted.top(),fitted.width(),fitted.height()],
            "movie_samples":pixels,"webm_fixture_matches":fixture_matches,
            "pixel_check":"128 interior samples; known WebM RGB, BIK seek and rewind comparisons",
            "production_window_observed":true}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movie_fit_preserves_aspect_and_letterbox() {
        let canvas = egui::Rect::from_min_size(egui::pos2(10., 20.), egui::vec2(200., 200.));
        let fitted = fit_movie(canvas, 320, 160);
        assert_eq!(fitted.size(), egui::vec2(200., 100.));
        assert_eq!(fitted.center(), canvas.center());
        assert!(canvas.contains_rect(fitted));
    }

    #[test]
    fn movie_samples_account_for_viewport_origin_and_native_scale() {
        let viewport = egui::Rect::from_min_size(egui::pos2(20., 30.), egui::vec2(100., 50.));
        let image = egui::ColorImage::new(
            [200, 100],
            vec![egui::Color32::from_rgb(48, 128, 192); 20000],
        );
        let pixels = sample_grid(&image, viewport, viewport.shrink(2.)).unwrap();
        assert_eq!(pixels, vec![[48, 128, 192, 255]; 128]);
        assert!(sample_grid(&image, viewport, viewport.translate(egui::vec2(1., 0.))).is_err());
    }

    #[test]
    fn observed_movie_texture_release_does_not_retain_handles() {
        let ctx = egui::Context::default();
        let texture = ctx.load_texture(
            "resource-movie",
            egui::ColorImage::new([1, 1], vec![egui::Color32::BLACK]),
            egui::TextureOptions::LINEAR,
        );
        let ids = [texture.id()];
        assert!(!Browser::smoke_video_textures_released(&ctx, &ids));
        drop(texture);
        assert!(Browser::smoke_video_textures_released(&ctx, &ids));
    }
}
