//! Common visual language for the library, outline and property editor.
use super::*;
use crate::ui_theme::{ACCENT, BLUE, GREEN, MUTED};
use egui::{Color32, Pos2, Rect, Stroke, StrokeKind, vec2};

pub(super) fn kind_label(name: &str) -> &str {
    match ComponentKind::parse(name) {
        Some(kind) => kind.label(),
        None => name,
    }
}

pub(super) fn tint(name: &str) -> Color32 {
    use ComponentKind::*;
    match ComponentKind::parse(name) {
        Some(Row | Column) => Color32::from_rgb(187, 171, 245),
        Some(Image | Bar) => GREEN,
        Some(Text | List) => BLUE,
        Some(Button) => ACCENT,
        None => MUTED,
    }
}

pub(super) fn icon(p: &egui::Painter, center: Pos2, kind: &str) {
    let color = tint(kind);
    let stroke = Stroke::new(1.45, color);
    let pt = |x, y| center + vec2(x, y);
    let line = |a, b| {
        p.line_segment([a, b], stroke);
    };
    let outline = |a, b| {
        p.rect_stroke(Rect::from_min_max(a, b), 2., stroke, StrokeKind::Inside);
    };
    use ComponentKind::*;
    match ComponentKind::parse(kind) {
        Some(Button) => {
            outline(pt(-9., -6.), pt(9., 6.));
            line(pt(-4., 0.), pt(4., 0.));
        }
        Some(Text) => {
            line(pt(-6., -6.), pt(6., -6.));
            for x in [-6., 6.] {
                line(pt(x, -6.), pt(x, -3.));
            }
            line(pt(0., -6.), pt(0., 7.));
            line(pt(-3., 7.), pt(3., 7.));
        }
        Some(Image) => {
            outline(pt(-8., -7.), pt(8., 7.));
            p.circle_filled(pt(-3., -2.), 1.5, color);
            p.add(egui::Shape::line(
                vec![
                    pt(-7., 5.),
                    pt(-3., 1.),
                    pt(0., 4.),
                    pt(4., -1.),
                    pt(7., 2.),
                ],
                stroke,
            ));
        }
        Some(Bar) => {
            outline(pt(-9., -5.), pt(9., 5.));
            p.rect_filled(Rect::from_min_max(pt(-6., -2.), pt(2., 2.)), 0., color);
        }
        Some(List) => {
            for y in [-5., 0., 5.] {
                p.circle_filled(pt(-6., y), 1.3, color);
                line(pt(-2., y), pt(7., y));
            }
        }
        Some(Row) => {
            for x in [-8., 1.] {
                outline(pt(x, -7.), pt(x + 7., 7.));
            }
        }
        Some(Column) => {
            for y in [-8., 1.] {
                outline(pt(-7., y), pt(7., y + 7.));
            }
        }
        None => {
            outline(pt(-8., -7.), pt(8., 7.));
            line(pt(-7., -2.), pt(7., -2.));
        }
    }
}

pub(super) fn badge(ui: &mut egui::Ui, text: impl Into<String>) {
    egui::Frame::new()
        .fill(crate::ui_theme::SURFACE)
        .inner_margin(egui::Margin::symmetric(6, 2))
        .corner_radius(4.)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(text.into()).size(11.).color(MUTED));
        });
}

pub(super) fn heading(ui: &mut egui::Ui, title: &str) {
    ui.label(egui::RichText::new(title).strong().size(14.));
}

pub(super) fn summary(part: &Part) -> String {
    let kind = field(part, "Type").unwrap_or("Text");
    if !part.children.is_empty() {
        return format!(
            "{} · {}",
            kind_label(kind),
            tr!(layout.child_count, count = part.children.len())
        );
    }
    let content = ["Label", "Art", "Value"]
        .into_iter()
        .find_map(|key| field(part, key).filter(|value| !value.is_empty()));
    content.map_or_else(
        || kind_label(kind).to_owned(),
        |text| format!("{} · {text}", kind_label(kind)),
    )
}

pub(super) fn clipped_text(
    painter: &egui::Painter,
    rect: Rect,
    text: impl Into<String>,
    size: f32,
    color: Color32,
) {
    let galley = painter.layout(
        text.into(),
        egui::FontId::proportional(size),
        color,
        f32::INFINITY,
    );
    painter
        .with_clip_rect(painter.clip_rect().intersect(rect))
        .galley(rect.min, galley, color);
}

pub(super) fn arrange_icon(
    p: &egui::Painter,
    center: Pos2,
    axis: usize,
    align: Option<i8>,
    enabled: bool,
) {
    let color = if enabled {
        crate::ui_theme::TEXT
    } else {
        crate::ui_theme::MUTED.gamma_multiply(0.45)
    };
    let point = |a: f32, b: f32| center + if axis == 0 { vec2(a, b) } else { vec2(b, a) };
    let stroke = Stroke::new(1.3, color);
    if let Some(align) = align {
        let edge = align as f32 * 7.;
        p.line_segment(
            [point(edge, -9.), point(edge, 9.)],
            Stroke::new(1.2, crate::ui_theme::ACCENT),
        );
        for (other, size) in [(-4., 9.), (4., 5.)] {
            let start = match align {
                -1 => -7.,
                0 => -size / 2.,
                _ => 7. - size,
            };
            p.rect_filled(
                Rect::from_two_pos(point(start, other - 2.), point(start + size, other + 2.)),
                1.,
                color,
            );
        }
    } else {
        for (pos, size) in [(-8., 3.), (-2., 4.), (6., 3.)] {
            p.rect_filled(
                Rect::from_two_pos(point(pos, -5.), point(pos + size, 5.)),
                1.,
                color,
            );
        }
        for at in [-10., 10.] {
            p.line_segment([point(at, -9.), point(at, 9.)], stroke);
        }
    }
}
