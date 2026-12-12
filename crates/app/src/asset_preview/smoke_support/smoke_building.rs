//! Opt-in published GAPOWR fresh-snapshot acceptance. Child of `placed_objects`.
//! No alternate executor: requests use the normal isolated process and compositor.
use super::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Weak};

#[derive(Clone, Default)]
struct Targets(BTreeMap<String, egui::Pos2>);
#[derive(Clone)]
struct Click {
    point: egui::Pos2,
    step: u8,
}
fn targets_id() -> egui::Id {
    egui::Id::unique("building-smoke-targets")
}
fn click_id() -> egui::Id {
    egui::Id::unique("building-smoke-click")
}
fn observe(shape: &egui::epaint::Shape, clip: egui::Rect, targets: &mut Targets) {
    match shape {
        egui::epaint::Shape::Text(text) => {
            let point = text.pos + text.galley.rect.center().to_vec2();
            if clip.contains(point) {
                targets.0.insert(text.galley.text().to_owned(), point);
            }
        }
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                observe(shape, clip, targets);
            }
        }
        _ => {}
    }
}
fn rgba_hash(bytes: &[u8]) -> String {
    let hash = bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
    });
    format!("{hash:016x}")
}

impl Browser {
    pub(crate) fn smoke_building_start(&mut self, ctx: &egui::Context) -> Result<()> {
        let scene = self
            .current_scene()
            .context("Building smoke needs a published map")?;
        let index = scene
            .entries
            .iter()
            .position(|entry| {
                entry.section == "Structures"
                    && entry.kind.eq_ignore_ascii_case("GAPOWR")
                    && entry.activity_available
                    && scene.visual.has_building_activity_pose(entry.owner)
            })
            .context("Published map needs a GAPOWR with ART activity and a building template")?;
        self.enter_placed_mode(ctx)?;
        let view = self
            .placed_view
            .as_mut()
            .context("Building placed view missing")?;
        view.selected = Some(index);
        view.section = Some("Structures".into());
        view.query = "GAPOWR".into();
        self.preferences.checkerboard = false;
        self.request_placed();
        Ok(())
    }

    // Only manual seeks use direct state setup. Enable and rewind are real UI clicks.
    pub(crate) fn smoke_building_seek(&mut self, tick: u32) -> Result<()> {
        let view = self.placed_view.as_mut().context("Building view missing")?;
        ensure!(
            view.timeline.enabled && !view.timeline.playing(),
            "Building timeline is not manually enabled"
        );
        ensure!(
            tick <= ra2_map_assets::building_animation_clock::MAX_BUILDING_ANIMATION_TICKS,
            "Building smoke tick out of range"
        );
        view.timeline.tick = tick;
        view.timeline.stop();
        self.request_placed();
        Ok(())
    }

    pub(crate) fn smoke_building_ui(&self, ctx: &egui::Context, layer: egui::LayerId) {
        let mut targets = Targets::default();
        ctx.graphics(|graphics| {
            if let Some(list) = graphics.get(layer) {
                for entry in list.all_entries() {
                    observe(&entry.shape, entry.clip_rect, &mut targets);
                }
            }
        });
        ctx.data_mut(|data| data.insert_temp(targets_id(), targets));
    }
    pub(crate) fn smoke_building_click(&self, ctx: &egui::Context, label: &str) -> bool {
        if Self::smoke_building_input_pending(ctx) {
            return false;
        }
        let point = ctx
            .data(|data| data.get_temp::<Targets>(targets_id()))
            .and_then(|targets| targets.0.get(label).copied());
        let Some(point) = point else { return false };
        ctx.data_mut(|data| data.insert_temp(click_id(), Click { point, step: 0 }));
        ctx.request_repaint();
        true
    }
    pub(crate) fn smoke_building_has_target(ctx: &egui::Context, label: &str) -> bool {
        ctx.data(|data| data.get_temp::<Targets>(targets_id()))
            .is_some_and(|targets| targets.0.contains_key(label))
    }

    pub(crate) fn smoke_building_transport(&self) -> Result<(bool, Option<u32>)> {
        ensure!(
            self.error.is_none(),
            "Building playback failed: {:?}",
            self.error
        );
        let view = self
            .placed_view
            .as_ref()
            .context("Building playback view missing")?;
        let tick = if view.request.is_none() {
            view.displayed
                .as_ref()
                .and_then(|image| image.activity.as_ref())
                .map(|frame| frame.tick)
        } else {
            None
        };
        Ok((view.timeline.playing(), tick))
    }

    pub(crate) fn smoke_building_input_pending(ctx: &egui::Context) -> bool {
        ctx.data(|data| data.get_temp::<Click>(click_id()).is_some())
    }
    pub(crate) fn smoke_building_input(&self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let Some(mut click) = ctx.data(|data| data.get_temp::<Click>(click_id())) else {
            return;
        };
        if click.step == 3 {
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

    pub(crate) fn smoke_building_probe(
        &mut self,
        tick: u32,
    ) -> Result<Option<(Value, Weak<DecodedImage>)>> {
        ensure!(
            self.error.is_none(),
            "Building preview failed: {:?}",
            self.error
        );
        let scene = self
            .current_scene()
            .context("Building published source was revoked")?;
        let view = self
            .placed_view
            .as_ref()
            .context("Building placed view disappeared")?;
        if view.request.is_some() || !view.timeline.enabled {
            return Ok(None);
        }
        let displayed = view
            .displayed
            .as_ref()
            .context("Building response has no image")?;
        let frame = displayed
            .activity
            .as_ref()
            .context("Building response is not an activity sample")?;
        let entry = view
            .selected
            .and_then(|index| scene.entries.get(index))
            .context("Building owner missing")?;
        ensure!(
            entry.kind.eq_ignore_ascii_case("GAPOWR") && entry.section == "Structures",
            "Building smoke selected another record"
        );
        ensure!(
            frame.tick == tick
                && view.timeline.tick == tick
                && displayed.image.info.index == tick as usize,
            "Building snapshot/target/image tick mismatch at {tick}"
        );
        ensure!(
            !frame.slots.is_empty()
                && frame
                    .slots
                    .iter()
                    .all(|slot| slot.sample.requested_tick == tick),
            "Building sample has no activity slots or stale slot ticks"
        );
        ensure!(
            !view.timeline.playing() && !view.suspended,
            "Building snapshot is not frozen"
        );
        ensure!(
            view.requested_owner == Some(entry.owner),
            "Building request owner mismatch"
        );
        ensure!(
            scene.activity_input.source == scene.source,
            "Building activity source identity mismatch"
        );
        let reference = view
            .reference_bounds
            .context("Building reference bounds missing")?;
        let rect = self.canvas_rect.context("Building canvas missing")?;
        ensure!(
            rect.width() > 100. && rect.height() > 100. && reference.is_positive(),
            "Building reference/canvas is empty"
        );
        let image = Arc::downgrade(&displayed.image);
        let mut probe = json!({
            "type":entry.kind,"section":entry.section,"key":entry.key,"owner":entry.owner,
            "published_revision":scene.source.revision,"source":displayed.image.info.source,
            "tick":tick,"body_frame":frame.body_frame,"damaged":frame.damaged,"slots":frame.slots,
            "draw_count":displayed.draw_count,"size":[displayed.image.info.width,displayed.image.info.height],
            "rgba_fnv1a64":rgba_hash(&displayed.image.rgba),
            "bounds":[displayed.bounds.min.x,displayed.bounds.min.y,displayed.bounds.max.x,displayed.bounds.max.y],
            "reference":[reference.min.x,reference.min.y,reference.max.x,reference.max.y],
            "canvas":[rect.min.x,rect.min.y,rect.max.x,rect.max.y],
            "production_path":"published map -> Browser timeline -> NativeExecutor/limited child -> VisualScene compositor",
            "executor_injected":false,"playing":false
        });
        let (zoom, pan) = self.camera.view(rect.size(), reference.size());
        probe["camera"] = json!({"zoom":zoom,"pan":[pan.x,pan.y]});
        Ok(Some((probe, image)))
    }

    pub(crate) fn smoke_building_export(&mut self, ctx: &egui::Context, path: &Path) -> Result<()> {
        let image = self
            .placed_view
            .as_ref()
            .and_then(|view| view.displayed.as_ref())
            .context("Building export has no committed image")?;
        self.export_status = None;
        self.exporter.start(
            ctx,
            image.image.clone(),
            [image.image.info.width, image.image.info.height],
            [0, 0],
            path.to_owned(),
        )
    }
    pub(crate) fn smoke_building_png_ready(&self, path: &Path) -> Result<bool> {
        if self.exporter.busy() {
            return Ok(false);
        }
        let image = &self
            .placed_view
            .as_ref()
            .and_then(|view| view.displayed.as_ref())
            .context("Building image disappeared during export")?
            .image;
        let png = image::open(path)
            .context("Read completed building PNG")?
            .to_rgba8();
        ensure!(
            png.dimensions() == (image.info.width, image.info.height)
                && png.as_raw() == &image.rgba,
            "Building PNG differs from frozen current RGBA"
        );
        Ok(true)
    }
    pub(crate) fn smoke_building_window(
        &mut self,
        ctx: &egui::Context,
        screenshot: &egui::ColorImage,
    ) -> Result<Value> {
        let view = self
            .placed_view
            .as_ref()
            .context("Building view missing at capture")?;
        let displayed = view
            .displayed
            .as_ref()
            .context("Building image missing at capture")?;
        let reference = view
            .reference_bounds
            .context("Building reference missing at capture")?;
        let rect = self
            .canvas_rect
            .context("Building canvas missing at capture")?;
        let (zoom, pan) = self.camera.view(rect.size(), reference.size());
        let reference_screen =
            egui::Rect::from_center_size(rect.center() + pan, reference.size() * zoom);
        let bounds = egui::Rect::from_min_size(
            reference_screen.min + (displayed.bounds.min - reference.min) * zoom,
            egui::vec2(
                displayed.image.info.width as f32,
                displayed.image.info.height as f32,
            ) * zoom,
        );
        // Current projection clips to the viewport, NOT the original reference bounds.
        let size = [
            displayed.image.info.width as usize,
            displayed.image.info.height as usize,
        ];
        let proof = super::super::smoke::smoke_nearest_opaque_window(
            &displayed.image.rgba,
            size,
            bounds,
            rect,
            ctx.pixels_per_point(),
            screenshot,
        )?;
        let background = displayed
            .image
            .rgba
            .get(..4)
            .context("Empty building RGBA")?;
        let mut foreground = displayed.image.rgba.clone();
        for pixel in foreground.as_chunks_mut::<4>().0.iter_mut() {
            if pixel == background {
                pixel[3] = 0;
            }
        }
        let foreground_proof = super::super::smoke::smoke_nearest_opaque_window(
            &foreground,
            size,
            bounds,
            rect,
            ctx.pixels_per_point(),
            screenshot,
        )?;
        Ok(json!({"all_opaque":proof,"foreground":foreground_proof,
            "png_matches_frozen_rgba":true,"reference_offset_applied":true}))
    }
    pub(crate) fn smoke_building_restore(&mut self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.remove::<Click>(click_id()));
        self.pause(); // Requests worker-side session reset; no join on the UI thread.
        self.smoke_open("gi.shp", 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_hash_observes_alpha_and_channel_changes() {
        assert_ne!(rgba_hash(&[1, 2, 3, 255]), rgba_hash(&[1, 2, 3, 0]));
        assert_ne!(rgba_hash(&[1, 2, 3, 255]), rgba_hash(&[3, 2, 1, 255]));
        assert_eq!(rgba_hash(&[]), "cbf29ce484222325");
    }
}
