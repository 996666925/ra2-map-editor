//! Fixed-size workspace glyphs and shared controls. The same vector paths
//! are used in dock headers, search fields and the start screen at any DPI.
use super::*;

#[derive(Clone, Copy)]
pub enum Glyph {
    Map,
    Assets,
    Hierarchy,
    Inspector,
    Canvas,
    Search,
    New,
    Random,
    Settings,
    Folder,
    Agent,
    Collapse,
    Expand,
}

impl Glyph {
    pub fn atom(self, color: Color32) -> egui::Atom<'static> {
        egui::Atom::paint(Vec2::splat(16.), move |ui, args| {
            self.paint(&ui.painter_at(args.rect), args.rect.center(), color);
        })
    }

    pub fn paint(self, p: &egui::Painter, center: Pos2, color: Color32) {
        let point = |x: f32, y: f32| center + egui::vec2(x - 8., y - 8.);
        let stroke = Stroke::new(1.35, color);
        let line = |x, y, a, b| {
            p.line_segment([point(x, y), point(a, b)], stroke);
        };
        let outline = |x, y, a, b| {
            p.rect_stroke(
                Rect::from_min_max(point(x, y), point(a, b)),
                1.4,
                stroke,
                egui::StrokeKind::Middle,
            );
        };
        match self {
            Self::Map => {
                for (x, y, end_y) in [(1.5, 4., 2.), (6., 2., 4.), (10., 4., 2.)] {
                    line(x, y, x, y + 10.);
                    let right = if x == 6. { 10. } else { x + 4.5 };
                    line(x, y, right, end_y);
                    line(x, y + 10., right, end_y + 10.);
                }
                line(14.5, 2., 14.5, 12.);
            }
            Self::Assets => {
                for x in [2., 9.] {
                    for y in [2., 9.] {
                        outline(x, y, x + 5., y + 5.);
                    }
                }
            }
            Self::Hierarchy => {
                outline(1.5, 1.5, 6., 5.5);
                line(3.75, 6., 3.75, 12.5);
                for y in [6.5, 12.5] {
                    line(3.75, y, 9., y);
                    outline(9., y - 1.75, 14.5, y + 1.75);
                }
            }
            Self::Inspector => {
                outline(1.5, 2., 14.5, 14.);
                line(2., 5.5, 14., 5.5);
                outline(4., 8., 7., 11.5);
                line(9., 9.8, 12., 9.8);
            }
            Self::Canvas => {
                outline(1.5, 2., 14.5, 14.);
                line(5., 2., 5., 14.);
                line(5., 10., 14., 10.);
            }
            Self::Settings => {
                for (y, x) in [(3., 6.), (8., 11.), (13., 5.)] {
                    line(1.5, y, x - 2., y);
                    line(x + 2., y, 14.5, y);
                    p.circle_stroke(point(x, y), 1.65, stroke);
                }
            }
            Self::Search => {
                p.circle_stroke(point(6.8, 6.8), 4.4, stroke);
                line(10., 10., 14., 14.);
            }
            Self::New => {
                outline(2.5, 1.5, 13.5, 14.5);
                line(5., 8., 11., 8.);
                line(8., 5., 8., 11.);
            }
            Self::Random => {
                outline(1.5, 1.5, 14.5, 14.5);
                for v in [5., 8., 11.] {
                    p.circle_filled(point(v, v), 1., color);
                }
            }
            Self::Collapse | Self::Expand => {
                outline(5., 1.5, 14.5, 11.);
                p.rect_filled(
                    Rect::from_min_max(point(1.5, 5.), point(11., 14.5)),
                    1.,
                    PANEL,
                );
                outline(1.5, 5., 11., 14.5);
                line(3.5, 9.75, 9., 9.75);
                if matches!(self, Self::Expand) {
                    line(6.25, 7., 6.25, 12.5);
                }
            }
            Self::Agent => {
                line(8., 1., 8., 4.);
                outline(2., 4., 14., 13.);
                for x in [5.5, 10.5] {
                    line(x, 7.5, x, 9.5);
                }
            }
            Self::Folder => {
                icon(
                    p,
                    Rect::from_center_size(center, Vec2::splat(16.)),
                    Icon::Folder,
                    color,
                );
            }
        }
    }
}

/// A small isometric stack, drawn in logical coordinates like the editor icons.
pub fn mark(ui: &mut egui::Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::hover());
    let p = ui.painter_at(rect);
    let at = |x, y| rect.min + egui::vec2(x, y) * size;
    for (y, color) in [(0.73, ACTIVE), (0.5, ACCENT), (0.27, MINT)] {
        p.add(egui::Shape::convex_polygon(
            vec![
                at(0.04, y),
                at(0.5, y - 0.23),
                at(0.96, y),
                at(0.5, y + 0.23),
            ],
            color,
            Stroke::new((size / 24.).max(1.), CHROME),
        ));
    }
}

pub fn search<'a>(value: &'a mut String, hint: &str) -> egui::TextEdit<'a> {
    egui::TextEdit::singleline(value)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(0.)
        .with_class("editor-search")
        .prefix(Glyph::Search.atom(TEXT))
        .hint_text(hint.to_owned())
}

pub fn workspace_tab<'a>(label: impl egui::IntoAtoms<'a>, active: bool) -> egui::Button<'a> {
    egui::Button::selectable(active, label)
        .with_class("editor-page")
        .min_size(egui::vec2(0., 24.))
}

/// Page tabs have a persistent baseline. Tool modes and inspector tabs are
/// filled segments, so the active page remains recognizable in either mode.
pub fn page_tab(ui: &mut egui::Ui, glyph: Glyph, label: &str, active: bool) -> egui::Response {
    let color = if active { Color32::WHITE } else { MUTED };
    let text = RichText::new(label).color(color);
    let button = if ui.ctx().content_rect().width() >= 990. {
        egui::Button::selectable(
            active,
            (glyph.atom(if active { ACCENT } else { MUTED }), text),
        )
    } else {
        egui::Button::selectable(active, text)
    };
    let response = ui.add(button.fill(Color32::TRANSPARENT).stroke(Stroke::NONE));
    let rect = response.rect;
    if active || response.hovered() || response.has_focus() {
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() + 1.,
            Stroke::new(2., if active { ACCENT } else { MUTED }),
        );
    }
    response
}

pub fn action_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(TAB_BAR)
        .inner_margin(egui::Margin::symmetric(7, 3))
}

/// Group adjacent commands without adding margins or changing their hit areas.
/// Supports the right-aligned run controls as well as left-to-right tool rows.
pub fn tool_group(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    let start = ui.next_widget_position();
    let background = ui.painter().add(egui::Shape::Noop);
    add(ui);
    let end = ui.next_widget_position();
    let width = (end.x - start.x).abs() - ui.spacing().item_spacing.x;
    if width > 0. {
        let center = start + egui::vec2((end.x - start.x).signum() * width * 0.5, 0.);
        let rect = Rect::from_center_size(
            center,
            egui::vec2(width + 3., ui.spacing().interact_size.y + 3.),
        );
        ui.painter()
            .set(background, egui::Shape::rect_filled(rect, 3., CHROME));
    }
}

pub fn panel_title(ui: &mut egui::Ui, glyph: Glyph, title: &str) -> egui::Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.), egui::Sense::hover());
    glyph.paint(ui.painter(), rect.center(), ICON);
    ui.add(egui::Label::new(RichText::new(title).strong()).truncate())
}

pub fn status_dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(9.), egui::Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.2, color);
}

pub fn check<'a>(
    ui: &mut egui::Ui,
    value: &'a mut bool,
    label: impl egui::IntoAtoms<'a>,
) -> egui::Response {
    let selected = *value;
    ui.add(egui::Checkbox::new(value, label).with_class_if("checked", selected))
}
