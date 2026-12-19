use crate::i18n::tr;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use egui::class::HasClasses as _;
use egui::theme::{DefaultStyle, StyleProvider};
use egui::widget_style::{ButtonStyle, CheckboxStyle, StyleArgs, WidgetState};

// Keep chrome neutral so the map and its overlays carry the strongest colors.
pub const BACKGROUND: Color32 = Color32::from_rgb(21, 24, 28);
pub const PANEL: Color32 = Color32::from_rgb(38, 42, 47);
pub const SURFACE: Color32 = Color32::from_rgb(51, 56, 63);
pub const BORDER: Color32 = Color32::from_rgb(65, 71, 80);
pub const TEXT: Color32 = Color32::from_rgb(221, 226, 232);
pub const MUTED: Color32 = Color32::from_rgb(165, 175, 187);
pub const ACCENT: Color32 = Color32::from_rgb(115, 187, 245);
pub const GREEN: Color32 = Color32::from_rgb(132, 204, 151);
pub const BLUE: Color32 = Color32::from_rgb(151, 199, 246);
pub const WARNING: Color32 = Color32::from_rgb(247, 190, 103);
pub const TAB_BAR: Color32 = Color32::from_rgb(28, 31, 36);
const SELECTED: Color32 = Color32::from_rgb(42, 77, 109);

pub fn install(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.global_style()).clone();
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(13.));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(13.));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(15.));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, FontId::monospace(12.));
    style.spacing.item_spacing = egui::vec2(6., 4.);
    style.spacing.button_padding = egui::vec2(8., 4.);
    style.spacing.interact_size = egui::vec2(26., 24.);
    style.spacing.text_edit_width = 180.;
    style.spacing.combo_width = 180.;
    style.spacing.slider_width = 115.;
    style.spacing.window_margin = egui::Margin::same(12);
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BACKGROUND;
    v.faint_bg_color = SURFACE;
    v.code.bg_color = SURFACE;
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = SELECTED;
    v.selection.stroke = Stroke::new(1., ACCENT);
    v.hyperlink_color = BLUE;
    v.warn_fg_color = WARNING;
    v.error_fg_color = Color32::from_rgb(235, 119, 119);
    v.window_stroke = Stroke::new(1., BORDER);
    v.window_corner_radius = 3.into();
    v.menu_corner_radius = 2.into();
    for widget in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.corner_radius = 2.into();
        widget.expansion = 0.;
        widget.bg_stroke = Stroke::new(1., BORDER);
        widget.fg_stroke = Stroke::new(1.3, TEXT);
    }
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.weak_bg_fill = PANEL;
    v.widgets.inactive.bg_fill = SURFACE;
    v.widgets.inactive.weak_bg_fill = SURFACE;
    v.widgets.hovered.bg_fill = Color32::from_rgb(66, 75, 86);
    v.widgets.hovered.weak_bg_fill = v.widgets.hovered.bg_fill;
    v.widgets.hovered.bg_stroke = Stroke::new(1., MUTED);
    v.widgets.active.bg_fill = SELECTED;
    v.widgets.active.weak_bg_fill = v.widgets.active.bg_fill;
    v.widgets.active.fg_stroke = Stroke::new(1.3, Color32::WHITE);
    v.widgets.open = v.widgets.hovered;
    style.visuals = v;
    ctx.set_global_style(style);
    ctx.add_widget_theme::<ButtonStyle>(EditorButtons);
    ctx.add_widget_theme::<CheckboxStyle>(LayerVisibility);
}

// Retain the native checkbox's hit testing, keyboard and accessibility semantics.
struct LayerVisibility;
impl StyleProvider<CheckboxStyle> for LayerVisibility {
    fn style(&mut self, args: &StyleArgs<'_>) -> CheckboxStyle {
        let mut style: CheckboxStyle = DefaultStyle.style(args);
        if args.has_class("layer-visibility") {
            style.checkbox_size = 20.;
            style.checkbox_frame = egui::Frame::NONE;
            style.check_stroke = Stroke::NONE;
            style.atom_layout.gap = 6.;
            if matches!(args.state, WidgetState::Hovered | WidgetState::Active) {
                style.atom_layout.frame.fill = SURFACE;
            }
        }
        style
    }
}

pub fn layer_visibility(ui: &mut egui::Ui, visible: &mut bool, label: &str) -> egui::Response {
    let text = RichText::new(label).color(if *visible { TEXT } else { MUTED });
    let response = ui.add_sized(
        [ui.available_width(), ui.spacing().interact_size.y],
        egui::Checkbox::new(visible, (text, egui::Atom::grow())).with_class("layer-visibility"),
    );
    let p = ui.painter().with_clip_rect(response.rect);
    let center = response.rect.left_center() + egui::vec2(10., 0.);
    let color = if response.hovered() || response.has_focus() {
        ACCENT
    } else {
        MUTED
    };
    let stroke = Stroke::new(1.25, color);
    let at = |x, y| center + egui::vec2(x, y);
    for sign in [-1., 1.] {
        p.add(egui::epaint::CubicBezierShape::from_points_stroke(
            [
                at(-7., 0.),
                at(-3., sign * 6.),
                at(3., sign * 6.),
                at(7., 0.),
            ],
            false,
            Color32::TRANSPARENT,
            stroke,
        ));
    }
    if *visible {
        p.circle_filled(center, 2.25, color);
    } else {
        p.line_segment([at(-6., -6.), at(6., 6.)], stroke);
    }
    response
}

struct EditorButtons;
impl StyleProvider<ButtonStyle> for EditorButtons {
    fn style(&mut self, args: &StyleArgs<'_>) -> ButtonStyle {
        let mut style: ButtonStyle = DefaultStyle.style(args);
        if args.has_class("editor-primary") {
            style.atom_layout.frame.fill = match args.state {
                WidgetState::Hovered => ACCENT.gamma_multiply(1.1),
                WidgetState::Active => ACCENT.gamma_multiply(0.85),
                _ => ACCENT,
            };
            style.atom_layout.frame.stroke = Stroke::NONE;
            style.atom_layout.text_style.color = BACKGROUND;
        }
        style
    }
}
/// Keep ordinary toolbar commands transparent until hovered or selected.
pub fn toolbar_style(ui: &mut egui::Ui) {
    ui.spacing_mut().item_spacing.x = 3.;
    ui.spacing_mut().button_padding = egui::vec2(6., 3.);
    let widgets = &mut ui.visuals_mut().widgets;
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_stroke = Stroke::NONE;
    widgets.hovered.bg_stroke = Stroke::NONE;
}

/// Page navigation and library categories use a baseline, distinct from tools.
pub fn navigation_tab(
    ui: &mut egui::Ui,
    text: &str,
    active: bool,
    enabled: bool,
) -> egui::Response {
    let response = ui.add_enabled(
        enabled,
        egui::Button::selectable(
            active,
            RichText::new(text).color(if active { Color32::WHITE } else { MUTED }),
        )
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE),
    );
    if active || response.hovered() {
        let rect = response.rect;
        ui.painter().hline(
            rect.x_range(),
            rect.bottom() - 1.,
            Stroke::new(2., if active { ACCENT } else { MUTED }),
        );
    }
    response
}

pub fn panel_frame() -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(8)
}

/// Keep dialogs usable after a resize, including with remembered window sizes.
pub fn window<'a>(ctx: &egui::Context, title: &str, id: &str, size: Vec2) -> egui::Window<'a> {
    let bounds = ctx.content_rect().shrink(12.);
    let max = (bounds.size() - egui::vec2(26., 54.)).max(egui::vec2(240., 160.));
    let size = size.min(max);
    egui::Window::new(title)
        .id(egui::Id::unique(id))
        .collapsible(false)
        .default_size(size)
        .min_size(egui::vec2(320., 180.).min(size))
        .max_size(max)
        .default_pos(bounds.center() - (size + egui::vec2(24., 48.)) * 0.5)
        .constrain_to(bounds)
}

/// An anchored Area positions itself using the previous frame's size. Repaint
/// when a form changes size so it settles at the center after a viewport resize.
pub fn modal<R>(
    ctx: &egui::Context,
    id: &str,
    content: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::ModalResponse<R> {
    let id = egui::Id::unique(id);
    let previous_size = ctx.memory(|m| m.area_rect(id)).map(|r| r.size());
    let response = egui::Modal::new(id).show(ctx, content);
    if previous_size != Some(response.response.rect.size()) {
        ctx.request_repaint();
    }
    response
}

pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(BACKGROUND).strong())
        .with_class("editor-primary")
        .min_size(egui::vec2(86., 27.))
}

pub fn tab(text: &str, selected: bool) -> egui::Button<'_> {
    let text = if selected {
        RichText::new(text).strong()
    } else {
        RichText::new(text)
    };
    egui::Button::new(text)
        .selected(selected)
        .min_size(egui::vec2(0., 26.))
}

pub fn page_header(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    badge: Option<(&str, Color32)>,
) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(title).size(15.).strong());
        if let Some((text, color)) = badge {
            self::badge(ui, text, color);
        }
    });
    if !description.is_empty() {
        ui.add(egui::Label::new(RichText::new(description).color(MUTED)).wrap());
    }
    ui.separator();
}

pub fn section_frame() -> egui::Frame {
    egui::Frame::new()
        .stroke(Stroke::new(1., BORDER))
        .inner_margin(8)
}

/// Right-align a single row without consuming the parent's remaining height.
pub fn right_to_left<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), ui.spacing().interact_size.y),
        egui::Layout::right_to_left(egui::Align::Center),
        add_contents,
    )
}

pub fn path_entry(ui: &mut egui::Ui, value: &mut String, hint: &str, browse: &str) -> bool {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 76.).max(100.);
        ui.add_sized(
            [width, 28.],
            egui::TextEdit::singleline(value).hint_text(hint),
        )
        .accessible_name(hint)
        .on_hover_text(value.as_str());
        ui.add_sized([68., 28.], egui::Button::new(browse))
            .clicked()
    })
    .inner
}

/// Use the full row as the hit target while keeping names aligned on the left.
pub fn catalog_row<'a>(label: impl egui::IntoAtoms<'a>, selected: bool) -> egui::Button<'a> {
    egui::Button::selectable(selected, (label, egui::Atom::grow())).truncate()
}

/// A fixed thumbnail slot keeps rows aligned even for missing or tiny images.
pub fn thumbnail(
    ui: &mut egui::Ui,
    texture: Option<&egui::TextureHandle>,
    detail: impl FnOnce() -> String,
) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(44., 40.), egui::Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 0, BACKGROUND);
    if let Some(texture) = texture {
        let size = texture.resolution_vec2();
        let scale = (40. / size.x.max(1.)).min(36. / size.y.max(1.)).min(1.);
        p.image(
            texture.id(),
            Rect::from_center_size(rect.center(), size * scale),
            Rect::from_min_max(Pos2::ZERO, egui::pos2(1., 1.)),
            Color32::WHITE,
        );
    } else {
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "—",
            FontId::proportional(14.),
            MUTED,
        );
    }
    response.on_hover_ui(|ui| {
        ui.label(detail());
    });
}
pub fn section(ui: &mut egui::Ui, title: &str, detail: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).strong().size(12.).color(TEXT));
        if !detail.is_empty() {
            right_to_left(ui, |ui| {
                ui.label(RichText::new(detail).size(10.).color(MUTED));
            });
        }
    });
    ui.add_space(2.);
}
pub fn field(ui: &mut egui::Ui, name: &str, value: impl ToString) {
    let value = value.to_string();
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).color(MUTED).size(12.));
        right_to_left(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(&value).size(12.)).truncate())
                .on_hover_text(&value);
        });
    });
}
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    ui.label(RichText::new(text).color(color).size(11.));
}

#[derive(Clone, Copy)]
pub enum Icon {
    Select,
    Region,
    Tunnel,
    Terrain,
    Ore,
    Gem,
    Erase,
    Building,
    Move,
    Flag,
    Pick,
    Folder,
    Save,
    Undo,
    Redo,
    Play,
    Publish,
}
pub fn icon(p: &egui::Painter, rect: Rect, kind: Icon, color: Color32) {
    let r = Rect::from_center_size(rect.center(), Vec2::splat(16.));
    let at = |x: f32, y: f32| r.min + egui::vec2(x, y);
    let stroke = Stroke::new(1.4, color);
    let line = |points: &[[f32; 2]]| {
        p.add(egui::Shape::line(
            points.iter().map(|a| at(a[0], a[1])).collect(),
            stroke,
        ));
    };
    match kind {
        Icon::Select => {
            line(&[
                [3., 1.],
                [3., 14.],
                [7., 10.],
                [10., 15.],
                [12., 14.],
                [9., 9.],
                [14., 8.],
                [3., 1.],
            ]);
        }
        Icon::Terrain => {
            line(&[[1., 6.], [8., 2.], [15., 6.], [8., 10.], [1., 6.]]);
            line(&[[1., 10.], [8., 14.], [15., 10.]]);
        }
        Icon::Region => {
            for offset in [1., 6., 11.] {
                for edge in [1., 15.] {
                    line(&[[edge, offset], [edge, offset + 3.]]);
                    line(&[[offset, edge], [offset + 3., edge]]);
                }
            }
        }
        Icon::Tunnel => {
            line(&[
                [1., 14.],
                [1., 8.],
                [3., 4.],
                [6., 2.],
                [10., 2.],
                [13., 4.],
                [15., 8.],
                [15., 14.],
            ]);
            line(&[
                [4., 14.],
                [4., 9.],
                [5., 6.],
                [8., 5.],
                [11., 6.],
                [12., 9.],
                [12., 14.],
            ]);
            line(&[[1., 14.], [15., 14.]]);
        }
        Icon::Ore => {
            line(&[[1., 12.], [5., 6.], [9., 6.], [8., 13.], [1., 12.]]);
            line(&[[6., 6.], [8., 2.], [12., 3.], [15., 10.], [8., 13.]]);
            line(&[[9., 6.], [12., 3.]]);
        }
        Icon::Gem => {
            line(&[
                [2., 5.],
                [5., 2.],
                [11., 2.],
                [14., 5.],
                [8., 14.],
                [2., 5.],
                [14., 5.],
            ]);
            line(&[[5., 2.], [6., 5.], [8., 14.], [10., 5.], [11., 2.]]);
        }
        Icon::Erase => {
            line(&[
                [2., 9.],
                [9., 2.],
                [15., 8.],
                [8., 15.],
                [6., 15.],
                [2., 11.],
                [2., 9.],
            ]);
            line(&[[6., 5.], [12., 11.]]);
        }
        Icon::Building => {
            line(&[
                [2., 15.],
                [2., 6.],
                [8., 2.],
                [14., 6.],
                [14., 15.],
                [2., 15.],
            ]);
            line(&[[6., 15.], [6., 10.], [10., 10.], [10., 15.]]);
        }
        Icon::Move => {
            line(&[[8., 1.], [8., 15.]]);
            line(&[[1., 8.], [15., 8.]]);
            line(&[[5., 4.], [8., 1.], [11., 4.]]);
            line(&[[5., 12.], [8., 15.], [11., 12.]]);
            line(&[[4., 5.], [1., 8.], [4., 11.]]);
            line(&[[12., 5.], [15., 8.], [12., 11.]]);
        }
        Icon::Flag => {
            line(&[
                [3., 15.],
                [3., 2.],
                [13., 2.],
                [10., 6.],
                [13., 9.],
                [3., 9.],
            ]);
        }
        Icon::Pick => {
            line(&[
                [2., 13.],
                [3., 9.],
                [11., 1.],
                [15., 5.],
                [7., 13.],
                [2., 14.],
            ]);
            line(&[[9., 3.], [13., 7.]]);
        }
        Icon::Folder => {
            line(&[
                [1., 13.],
                [1., 3.],
                [6., 3.],
                [8., 5.],
                [15., 5.],
                [14., 13.],
                [1., 13.],
            ]);
        }
        Icon::Save => {
            line(&[
                [2., 2.],
                [12., 2.],
                [15., 5.],
                [15., 14.],
                [2., 14.],
                [2., 2.],
            ]);
            line(&[[5., 2.], [5., 6.], [11., 6.], [11., 2.]]);
            line(&[[5., 14.], [5., 9.], [12., 9.], [12., 14.]]);
        }
        Icon::Publish => {
            line(&[[2., 9.], [2., 14.], [14., 14.], [14., 9.]]);
            line(&[[4., 6.], [8., 2.], [12., 6.]]);
            line(&[[8., 2.], [8., 11.]]);
        }
        Icon::Undo => {
            line(&[[6., 2.], [2., 6.], [6., 10.]]);
            line(&[[2., 6.], [10., 6.], [14., 9.], [14., 14.]]);
        }
        Icon::Redo => {
            line(&[[10., 2.], [14., 6.], [10., 10.]]);
            line(&[[14., 6.], [6., 6.], [2., 9.], [2., 14.]]);
        }
        Icon::Play => {
            p.add(egui::Shape::convex_polygon(
                vec![at(4., 2.), at(14., 8.), at(4., 14.)],
                color,
                Stroke::NONE,
            ));
        }
    }
}
pub fn button(
    ui: &mut egui::Ui,
    kind: Icon,
    text: &str,
    width: f32,
    selected: bool,
) -> egui::Response {
    button_with_height(ui, kind, text, width, 32., selected)
}

pub fn icon_button_width(ui: &egui::Ui, text: &str, minimum: f32) -> f32 {
    if text.is_empty() {
        return minimum;
    }
    let label = ui
        .painter()
        .layout_no_wrap(text.to_owned(), FontId::proportional(12.), TEXT);
    minimum.max(34. + label.size().x)
}

pub fn button_with_height(
    ui: &mut egui::Ui,
    kind: Icon,
    text: &str,
    width: f32,
    height: f32,
    selected: bool,
) -> egui::Response {
    // These buttons paint their own labels, so egui cannot size them for us.
    // Allow translated text to grow instead of clipping it at Chinese widths.
    let width = icon_button_width(ui, text, width);
    let name = if text.is_empty() {
        match kind {
            Icon::Undo => tr!(common.undo),
            Icon::Redo => tr!(common.redo),
            Icon::Select => tr!(common.select),
            Icon::Region => tr!(common.region),
            Icon::Tunnel => tr!(common.tunnel),
            Icon::Terrain => tr!(common.terrain),
            Icon::Ore => tr!(common.ore),
            Icon::Gem => tr!(common.gems),
            Icon::Erase => tr!(common.erase),
            Icon::Building => tr!(common.buildings),
            Icon::Flag => tr!(common.waypoints),
            Icon::Move => tr!(common.move_label),
            Icon::Pick => tr!(common.picker),
            Icon::Folder => tr!(common.open),
            Icon::Save => tr!(common.save),
            Icon::Publish => tr!(common.publish_map),
            Icon::Play => tr!(common.playtest),
        }
    } else {
        text
    };
    let response = ui
        .push_id(("icon-button", kind as u8, text), |ui| {
            ui.add_sized([width, height], egui::Button::selectable(selected, ""))
        })
        .inner;
    let color = if !ui.is_enabled() {
        MUTED
    } else if matches!(kind, Icon::Play) {
        GREEN
    } else if selected {
        Color32::WHITE
    } else {
        TEXT
    };
    let p = ui.painter().with_clip_rect(response.rect);
    icon(
        &p,
        Rect::from_center_size(
            if text.is_empty() {
                response.rect.center()
            } else {
                response.rect.left_center() + egui::vec2(14., 0.)
            },
            Vec2::splat(18.),
        ),
        kind,
        color,
    );
    if !text.is_empty() {
        p.text(
            Pos2::new(response.rect.left() + 28., response.rect.center().y),
            egui::Align2::LEFT_CENTER,
            text,
            FontId::proportional(12.),
            color,
        );
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, name)
    });
    response.accessible_name(name)
}

#[cfg(all(test, feature = "ui-test-video"))]
mod tests {
    #[test]
    fn primary_button_text_is_visible_with_the_editor_theme() {
        let rect = std::cell::Cell::new(eframe::egui::Rect::NOTHING);
        let mut harness = egui_kittest::Harness::builder()
            .with_context_setup(super::install)
            .with_render_cursor(true)
            .build_ui(|ui| {
                rect.set(ui.add(super::primary("Create map")).rect);
            });
        harness.run();
        let image = harness.render().unwrap();
        let inside = rect.get().shrink(8.);
        let dark_pixels = image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| {
                inside.contains(eframe::egui::pos2(*x as f32, *y as f32))
                    && pixel[0] < 80
                    && pixel[1] < 80
                    && pixel[2] < 80
            })
            .count();
        assert!(
            dark_pixels > 20,
            "primary button text disappeared: {dark_pixels} dark pixels"
        );
    }
}
