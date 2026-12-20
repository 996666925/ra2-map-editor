//! Split badges for mission bindings, base plans and tunnel endpoints.
use super::{
    MarkerLabels,
    paint::{self, INK},
};
use crate::ui_theme::{self, Icon};
use eframe::egui::{
    self, Color32, CornerRadius, FontId, Galley, Painter, Pos2, Rect, Shape, Stroke, StrokeKind,
    Vec2, vec2,
};
use std::sync::Arc;

const LILAC: Color32 = Color32::from_rgb(211, 169, 255);
const HEIGHT: f32 = 20.;
const TEXT_PADDING: f32 = 7.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MarkerIcon {
    Cell,
    Building,
    Infantry,
    Vehicle,
    Aircraft,
    Tunnel,
}

impl MarkerIcon {
    /// Match the same object binding on a live record and its moving preview.
    pub fn binding(record: &crate::document::Record) -> Option<(Self, String)> {
        let subject = match record.section.as_str() {
            "Structures" => Self::Building,
            "Infantry" => Self::Infantry,
            "Units" => Self::Vehicle,
            "Aircraft" => Self::Aircraft,
            _ => return None,
        };
        let col = ra2_map_document::startup_owner::tag_column(&record.section)?;
        let raw = record.value.split(|&b| b == b',').nth(col)?;
        let text = String::from_utf8_lossy(raw);
        let tag = text.trim();
        if matches!(tag, "" | "-1")
            || tag.eq_ignore_ascii_case("none")
            || tag.eq_ignore_ascii_case("<none>")
        {
            return None;
        }
        Some((subject, tag.to_owned()))
    }
}

pub struct MarkerBadge {
    pub rect: Rect,
    number: Option<Arc<Galley>>,
    text: Arc<Galley>,
}

impl MarkerBadge {
    pub fn place(
        painter: &Painter,
        labels: &mut MarkerLabels,
        anchor: Rect,
        sprite: Option<Rect>,
        number: Option<&str>,
        text: &str,
        required: bool,
    ) -> Option<Self> {
        let width = labels.viewport.width() - 4.;
        if width < 48. || labels.viewport.height() < HEIGHT + 4. {
            return None;
        }
        // Keep imported keys verbatim, including leading zeroes. Unusually long
        // strings elide on the canvas and remain complete in the hover text.
        let layout = |value: &str, max_width: f32| {
            let mut job = egui::text::LayoutJob::simple_singleline(
                value.to_owned(),
                FontId::monospace(12.),
                Color32::PLACEHOLDER,
            );
            job.wrap.max_width = max_width;
            job.wrap.max_rows = 1;
            job.wrap.break_anywhere = true;
            painter.layout_job(job)
        };
        let number = number
            .filter(|_| width >= 80.)
            .map(|n| layout(n, (width * 0.3).min(60.)));
        let tab = number.as_ref().map_or(22., |n| 28. + n.size().x);
        let fixed = tab + 2. * TEXT_PADDING;
        let text = layout(text, (width - fixed).min(150.));
        let size = vec2(fixed + text.size().x, HEIGHT);
        // Place the badge beyond the sprite first, especially for tall buildings.
        // Keep the leader attached to the actual map cell in either case.
        let rect = sprite
            .and_then(|r| labels.place_near(anchor.union(r), size))
            .or_else(|| labels.place(anchor, size, required))?;
        Some(Self { rect, number, text })
    }

    pub fn paint_tag(&self, p: &Painter, subject: MarkerIcon, hovered: bool) {
        self.paint(p, subject, if hovered { Color32::WHITE } else { LILAC });
    }

    pub fn paint(&self, p: &Painter, subject: MarkerIcon, accent: Color32) {
        let rect = self.rect;
        let mut tab = rect;
        tab.max.x -= self.text.size().x + 2. * TEXT_PADDING;
        p.rect_filled(rect.expand(1.), 5., INK);
        p.rect_filled(
            tab,
            CornerRadius {
                nw: 4,
                sw: 4,
                ne: 0,
                se: 0,
            },
            accent,
        );
        p.rect_stroke(rect, 4., Stroke::new(1.25, accent), StrokeKind::Inside);
        let icon = Rect::from_center_size(tab.left_center() + vec2(11., 0.), Vec2::splat(16.));
        symbol(p, icon, subject);
        if let Some(number) = &self.number {
            let center = tab.center() + vec2(8., 0.);
            p.galley(center - number.size() * 0.5, number.clone(), INK);
        }
        let center = rect.center() + vec2(tab.width() * 0.5, 0.);
        p.galley(
            center - self.text.size() * 0.5,
            self.text.clone(),
            Color32::WHITE,
        );
    }

    pub fn frame(p: &Painter, anchor: Rect, color: Color32) {
        paint::corners(p, anchor, color);
    }

    pub fn connect(
        &self,
        p: &Painter,
        labels: &mut MarkerLabels,
        at: Pos2,
        radius: f32,
        color: Color32,
    ) {
        let end = self.rect.clamp(at);
        if at.distance(end) > radius {
            labels.leader(p, at + (end - at).normalized() * radius, end, color);
        }
    }

    pub fn tag_pin(
        p: &Painter,
        labels: &mut MarkerLabels,
        at: Pos2,
        badge: Option<&Self>,
        hovered: bool,
    ) {
        let color = if hovered { Color32::WHITE } else { LILAC };
        let radius = if hovered { 7. } else { 5. };
        if let Some(badge) = badge {
            badge.connect(p, labels, at, radius, color);
        }
        // The open center keeps a waypoint diamond on the same cell visible.
        p.circle_stroke(at, radius, Stroke::new(3., INK));
        p.circle_stroke(at, radius, Stroke::new(1.5, color));
    }
}

fn symbol(p: &Painter, icon: Rect, subject: MarkerIcon) {
    let at = |x, y| icon.min + vec2(x, y);
    let stroke = Stroke::new(1.4, INK);
    match subject {
        MarkerIcon::Tunnel => ui_theme::icon(p, icon, Icon::Tunnel, INK),
        MarkerIcon::Building => ui_theme::icon(p, icon, Icon::Building, INK),
        MarkerIcon::Cell => {
            for x in [2., 9.] {
                for y in [2., 9.] {
                    p.rect_filled(Rect::from_min_size(at(x, y), Vec2::splat(5.)), 1., INK);
                }
            }
        }
        MarkerIcon::Infantry => {
            p.circle_filled(at(8., 5.), 3., INK);
            p.rect_filled(Rect::from_min_max(at(2., 9.), at(14., 15.)), 3., INK);
        }
        MarkerIcon::Vehicle => {
            let tracks = Rect::from_min_max(at(1., 9.), at(15., 14.));
            p.rect_stroke(tracks, 3., stroke, StrokeKind::Inside);
            p.rect_filled(Rect::from_min_max(at(3., 4.), at(10., 9.)), 1., INK);
            p.line_segment([at(9., 6.), at(15., 4.)], stroke);
        }
        MarkerIcon::Aircraft => {
            p.add(Shape::line(
                vec![at(1., 10.), at(8., 5.), at(15., 10.)],
                Stroke::new(2., INK),
            ));
            p.line_segment([at(8., 1.), at(8., 14.)], Stroke::new(2.5, INK));
            p.line_segment([at(5., 14.), at(11., 14.)], stroke);
        }
    }
}
