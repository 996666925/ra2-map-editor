//! On-demand preview uses the exact surface solver used by material import.
use super::*;
use crate::{
    camera::MapCamera,
    flat_view::{points, position},
};
use ra2_map_scene::flatten_tools::{RAMPS, RegionCell};
use std::sync::mpsc;

type Surface = BTreeMap<Cell, RegionCell>;
pub(super) struct Preview {
    revision: String,
    pending: Option<mpsc::Receiver<Result<Surface>>>,
    surface: Surface,
    error: Option<String>,
    count: usize,
    cliffs: usize,
    outside: usize,
}
impl Editor {
    pub fn sketch_slope_preview(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let Some(revision) = self.sketch_revision(scene) else {
            return;
        };
        if self
            .sketch
            .slopes
            .as_ref()
            .is_some_and(|p| p.revision != revision)
        {
            self.sketch.slopes = None;
        }
        let mut enabled = self.sketch.slopes.is_some();
        if ui
            .add_enabled(
                !self.gesture_active() && self.sketch.visible[0] && self.sketch.counts[0] > 0,
                egui::Checkbox::new(&mut enabled, tr!(terrain.sketch_slope_preview)),
            )
            .on_hover_text(tr!(terrain.sketch_slope_hint))
            .changed()
        {
            if !enabled {
                self.sketch.slopes = None;
                return;
            }
            let launch = || -> Result<_> {
                let ground = self.sketch_ground(scene, &revision)?;
                let doc = self.document().context("Missing map")?.fork();
                let scene = scene.clone();
                let wake = ui.ctx().clone();
                let (tx, rx) = mpsc::channel();
                std::thread::Builder::new()
                    .name("sketch-slopes".into())
                    .spawn(move || {
                        let _ = tx.send(ground.solve(&doc, &scene));
                        wake.request_repaint();
                    })?;
                Ok(rx)
            };
            let (pending, error) = match launch() {
                Ok(rx) => (Some(rx), None),
                Err(e) => (None, Some(e.to_string())),
            };
            self.sketch.slopes = Some(Preview {
                revision,
                pending,
                error,
                surface: Default::default(),
                count: 0,
                cliffs: 0,
                outside: 0,
            });
        }
        let Some(p) = &mut self.sketch.slopes else {
            return;
        };
        if let Some(rx) = &p.pending {
            match rx.try_recv() {
                Ok(Ok(surface)) => {
                    p.count = surface.values().filter(|g| g.slope != 0).count();
                    p.cliffs = surface.values().filter(|g| g.cliff).count();
                    p.outside = surface.len().saturating_sub(self.sketch.counts[0]);
                    p.surface = surface;
                }
                Ok(Err(err)) => p.error = Some(err.to_string()),
                Err(mpsc::TryRecvError::Disconnected) => {
                    p.error = Some(tr!(terrain.sketch_unavailable).into())
                }
                Err(mpsc::TryRecvError::Empty) => {
                    ui.spinner();
                    return;
                }
            }
            p.pending = None;
        }
        if let Some(error) = &p.error {
            ui.colored_label(crate::ui_theme::ERROR, error);
        } else {
            ui.weak(tr!(
                terrain.sketch_slope_summary,
                cliffs = p.cliffs,
                slopes = p.count,
                outside = p.outside
            ))
            .on_hover_text(tr!(terrain.sketch_slope_hint));
        }
    }
    pub(crate) fn draw_sketch_slopes(
        &self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &MapCamera,
    ) {
        let Some(p) = &self.sketch.slopes else { return };
        if p.surface.is_empty() || self.sketch_revision(scene).as_deref() != Some(&p.revision) {
            return;
        }
        let world = camera.world_rect(rect).expand(32.);
        let scale = camera.zoom;
        for (&at, g) in &p.surface {
            if !world.contains(position(at)) {
                continue;
            }
            let outside = !self.sketch.draft.paint.contains_key(&(Layer::Ground, at));
            if !outside && !g.cliff && g.slope == 0 {
                continue;
            }
            let corners = points(at, rect, camera);
            let center = corners[0].lerp(corners[2], 0.5);
            if g.cliff {
                let edge = Color32::from_rgb(255, 131, 105);
                painter.add(egui::Shape::convex_polygon(
                    corners.to_vec(),
                    Color32::from_rgba_unmultiplied(182, 53, 37, 185),
                    egui::Stroke::new(1., edge),
                ));
                if scale >= 0.4 {
                    painter.line_segment(
                        [
                            corners[0].lerp(corners[1], 0.5),
                            corners[2].lerp(corners[3], 0.5),
                        ],
                        egui::Stroke::new(1.5, edge),
                    );
                }
                continue;
            }
            let color = if outside {
                Color32::from_rgb(255, 194, 90)
            } else {
                Color32::WHITE
            };
            if outside || scale < 0.42 {
                painter.add(egui::Shape::convex_polygon(
                    corners.to_vec(),
                    color.gamma_multiply(0.28),
                    egui::Stroke::new(0.8, color),
                ));
            }
            if g.slope == 0 || scale < 0.42 {
                continue;
            }
            let pattern = RAMPS[g.slope as usize];
            for (i, h) in pattern.into_iter().enumerate() {
                if h == 0 {
                    continue;
                }
                let pos = center.lerp(corners[i], 0.72);
                let radius = (scale * 2.).clamp(1.2, 3.) + f32::from(h - 1);
                painter.circle(pos, radius, color, egui::Stroke::new(1., Color32::BLACK));
            }
        }
    }
}
