use super::*;
use crate::{
    camera::MapCamera,
    flat_view::{draw_texture, points, position},
};
use egui::{Painter, Rect, Stroke as Border};

impl SketchState {
    pub fn draw_navigator(&mut self, painter: &Painter, rect: Rect, bounds: Rect) {
        if let Some(texture) = self.texture(painter.ctx()) {
            let camera = MapCamera {
                center: bounds.center(),
                zoom: rect.width() / bounds.width(),
            };
            draw_texture(painter, rect, &camera, texture, Color32::WHITE);
        }
    }
    // One texel per occupied grid position. Pan and zoom project a single
    // textured quad, including for large imported outlines.
    fn texture(&mut self, ctx: &egui::Context) -> Option<&egui::TextureHandle> {
        if self.is_empty() {
            return None;
        }
        if self
            .texture
            .as_ref()
            .is_none_or(|(layers, _)| *layers != self.visible)
        {
            let roads: Vec<_> = self
                .draft
                .roads
                .iter()
                .flat_map(|r| cell_line(r.start, r.end).into_iter().map(|at| (at, r.kind)))
                .collect();
            let size = self
                .draft
                .paint
                .keys()
                .map(|&(_, at)| at)
                .chain(roads.iter().map(|&(at, _)| at))
                .fold([1, 1], |[w, h], [x, y]| {
                    [w.max(x as usize + 1), h.max(y as usize + 1)]
                });
            let mut image = egui::ColorImage::filled(size, Color32::TRANSPARENT);
            let mut put = |[x, y]: Cell, kind: Kind| {
                if self.visible[kind.layer() as usize] {
                    image[(x as usize, y as usize)] = self.draft.palette.color(kind);
                }
            };
            // Match the eyedropper's layer order even when notes cross roads.
            for layer in Layer::ALL {
                if layer == Layer::Roads {
                    for &(at, kind) in &roads {
                        put(at, kind);
                    }
                } else {
                    for (&(_, at), &kind) in self
                        .draft
                        .paint
                        .range((layer, [0, 0])..=(layer, [u16::MAX; 2]))
                    {
                        put(at, kind);
                    }
                }
            }
            self.texture = Some((
                self.visible,
                ctx.load_texture("sketch", image, egui::TextureOptions::NEAREST),
            ));
        }
        self.texture.as_ref().map(|(_, texture)| texture)
    }
}

impl Editor {
    pub(crate) fn draw_sketch(
        &mut self,
        painter: &Painter,
        rect: Rect,
        camera: &MapCamera,
        bounds: Rect,
        at: Option<Cell>,
    ) {
        let Some(doc) = &self.session.document else {
            return;
        };
        let s = &mut self.sketch;
        let world = camera.world_rect(rect);
        if let Some(image) = &s.reference
            && image.show
        {
            let dest = Rect::from_min_size(
                rect.min + (bounds.min - world.min) * camera.zoom,
                bounds.size() * camera.zoom,
            );
            painter.image(
                image.texture.id(),
                dest,
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                Color32::WHITE.gamma_multiply(image.opacity),
            );
        }
        let tint = Color32::WHITE.gamma_multiply(s.opacity);
        if let Some(texture) = s.texture(painter.ctx()) {
            draw_texture(painter, rect, camera, texture, tint);
        }
        let mut hovered = BTreeSet::new();
        if let Some(at) = at
            && !s.drawing()
        {
            if s.uses_radius() {
                s.dab(doc, at, &mut hovered);
            } else {
                hovered.insert(at);
            }
        }
        let cells = s.stroke.as_ref().map_or(&hovered, |s| &s.cells);
        let color = if s.pen == Pen::Erase {
            Color32::LIGHT_RED
        } else {
            s.draft.palette.color(s.kind)
        };
        let mut mesh = egui::Mesh::default();
        let visible = world.expand(32.);
        for &cell in cells {
            if !visible.contains(position(cell)) {
                continue;
            }
            let index = mesh.vertices.len() as u32;
            for p in points(cell, rect, camera) {
                mesh.colored_vertex(
                    p,
                    color.gamma_multiply(if s.drawing() { 0.78 } else { 0.42 }),
                );
            }
            mesh.indices
                .extend([index, index + 1, index + 2, index + 2, index + 3, index]);
        }
        if !mesh.is_empty() {
            painter.add(egui::Shape::mesh(mesh));
        }
        if s.visible[Layer::Roads as usize] && s.opacity > 0. {
            // Keep the two landing points legible even when a road crosses the span.
            let landing = |at, kind| {
                if visible.contains(position(at)) {
                    let p = rect.min + (position(at) - world.min) * camera.zoom;
                    painter.circle(
                        p,
                        (camera.zoom * 5.).clamp(3., 6.),
                        s.draft.palette.color(kind).gamma_multiply(s.opacity),
                        Border::new(1.5, Color32::BLACK.gamma_multiply(s.opacity)),
                    );
                }
            };
            for road in &s.draft.roads {
                if matches!(road.kind, Kind::Bridge(_)) {
                    landing(road.start, road.kind);
                    landing(road.end, road.kind);
                }
            }
            if matches!(s.kind, Kind::Bridge(_))
                && s.pen == Pen::Line
                && let Some(stroke) = &s.stroke
            {
                landing(stroke.start, s.kind);
                landing(stroke.last, s.kind);
            }
        }
        if s.pen == Pen::Outline
            && let Some(stroke) = &s.stroke
        {
            let screen = |c| rect.min + (position(c) - world.min) * camera.zoom;
            painter.line_segment(
                [screen(stroke.start), screen(stroke.last)],
                Border::new(1.5, Color32::WHITE),
            );
        }
        if let Some(at) = at {
            painter.add(egui::Shape::closed_line(
                points(at, rect, camera).to_vec(),
                Border::new(1.6, Color32::WHITE),
            ));
        }
        if !s.visible[s.kind.layer() as usize] && s.pen != Pen::Sample {
            caption(painter, rect, tr!(terrain.sketch_hidden));
        }
    }
}
fn caption(painter: &Painter, rect: Rect, text: &str) {
    MarkerLabels::caption(
        painter,
        rect.shrink(10.),
        egui::Align2::LEFT_BOTTOM,
        text,
        Color32::YELLOW,
    );
}
