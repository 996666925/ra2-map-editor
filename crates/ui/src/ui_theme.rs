use crate::i18n::tr;
use eframe::egui::{self, Color32, FontId, Pos2, Rect, RichText, Stroke, Vec2};
use egui::class::HasClasses as _;
use egui::theme::{DefaultStyle, StyleProvider};
use egui::widget_style::{ButtonStyle, CheckboxStyle, StyleArgs, TextEditStyle, WidgetState};

mod chrome;
pub use chrome::*;

// Ordered by elevation. Keep the frame and panes neutral so the colors of
// materials, map overlays and mission markers remain easy to distinguish.
pub const BACKGROUND: Color32 = Color32::from_gray(22);
pub const CHROME: Color32 = Color32::from_gray(31);
pub const TAB_BAR: Color32 = Color32::from_gray(38);
pub const INPUT: Color32 = Color32::from_gray(43);
pub const PANEL: Color32 = Color32::from_gray(48);
pub const SURFACE: Color32 = Color32::from_gray(57);
pub const HOVER: Color32 = Color32::from_gray(69);
pub const BORDER: Color32 = Color32::from_gray(78);
pub const TEXT: Color32 = Color32::from_gray(195);
pub const MUTED: Color32 = Color32::from_gray(151);
pub const ACCENT: Color32 = Color32::from_rgb(158, 173, 244);
pub const NAV_SELECTED: Color32 = Color32::from_rgb(52, 56, 72);
pub const SELECTED: Color32 = Color32::from_rgb(70, 80, 110);
pub const ACTIVE: Color32 = Color32::from_rgb(92, 109, 169);
pub const PRIMARY: Color32 = Color32::from_rgb(77, 116, 190);
pub const ICON: Color32 = Color32::from_rgb(189, 193, 220);
pub const PINK: Color32 = Color32::from_rgb(251, 160, 179);
pub const GREEN: Color32 = Color32::from_rgb(147, 217, 166);
pub const BLUE: Color32 = Color32::from_rgb(148, 202, 242);
pub const MINT: Color32 = Color32::from_rgb(138, 215, 200);
pub const WARNING: Color32 = Color32::from_rgb(240, 193, 118);
pub const ERROR: Color32 = Color32::from_rgb(250, 142, 142);

pub fn install(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut style = (*ctx.global_style()).clone();
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(12.));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(12.));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(13.));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, FontId::monospace(12.));
    style.spacing.item_spacing = egui::vec2(5., 4.);
    style.spacing.button_padding = egui::vec2(6., 2.);
    style.spacing.interact_size = egui::vec2(23., 21.);
    style.spacing.text_edit_width = 180.;
    style.spacing.combo_width = 180.;
    style.spacing.slider_width = 115.;
    style.spacing.window_margin = egui::Margin::same(12);
    style.spacing.menu_margin = egui::Margin::same(5);
    style.spacing.scroll.bar_width = 7.;
    style.spacing.scroll.floating_width = 6.;
    style.spacing.scroll.dormant_handle_opacity = 0.22;
    style.spacing.scroll.active_handle_opacity = 0.32;
    style.spacing.scroll.interact_handle_opacity = 0.60;
    style.spacing.icon_width = 13.;
    style.spacing.icon_width_inner = 9.;
    style.spacing.indent = 16.;
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = BACKGROUND;
    v.text_edit_bg_color = Some(INPUT);
    v.faint_bg_color = SURFACE;
    v.code.bg_color = SURFACE;
    v.weak_text_color = Some(MUTED);
    v.selection.bg_fill = SELECTED;
    v.selection.stroke = Stroke::new(1., ACCENT);
    v.hyperlink_color = BLUE;
    v.warn_fg_color = WARNING;
    v.error_fg_color = ERROR;
    v.window_stroke = Stroke::new(1., Color32::from_gray(25));
    v.window_corner_radius = 4.into();
    v.menu_corner_radius = 3.into();
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 7],
        blur: 24,
        spread: 2,
        color: Color32::from_black_alpha(105),
    };
    v.collapsing_header_frame = true;
    for widget in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        widget.corner_radius = 3.into();
        widget.expansion = 0.;
        widget.bg_stroke = Stroke::new(1., Color32::from_gray(34));
        widget.fg_stroke = Stroke::new(1.3, TEXT);
    }
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.weak_bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., TAB_BAR);
    v.widgets.inactive.bg_fill = Color32::from_gray(95);
    v.widgets.inactive.weak_bg_fill = SURFACE;
    v.widgets.hovered.bg_fill = Color32::from_gray(115);
    v.widgets.hovered.weak_bg_fill = Color32::from_gray(77);
    v.widgets.hovered.bg_stroke = Stroke::new(1., Color32::from_gray(100));
    v.widgets.hovered.fg_stroke = Stroke::new(1.3, Color32::WHITE);
    v.widgets.active.bg_fill = ACTIVE;
    v.widgets.active.weak_bg_fill = SELECTED;
    v.widgets.active.bg_stroke = Stroke::new(1., ACCENT);
    v.widgets.active.fg_stroke = Stroke::new(1.3, Color32::WHITE);
    v.widgets.open = v.widgets.hovered;
    v.widgets.open.weak_bg_fill = TAB_BAR;
    v.widgets.open.bg_stroke = Stroke::NONE;
    v.window_highlight_topmost = true;
    style.visuals = v;
    ctx.set_global_style(style);
    ctx.add_widget_theme::<ButtonStyle>(EditorButtons);
    ctx.add_widget_theme::<TextEditStyle>(EditorInputs);
    ctx.add_widget_theme::<CheckboxStyle>(EditorCheckboxes);
}

struct EditorInputs;
impl StyleProvider<TextEditStyle> for EditorInputs {
    fn style(&mut self, args: &StyleArgs<'_>) -> TextEditStyle {
        let mut style: TextEditStyle = DefaultStyle.style(args);
        style.hint_text_color = MUTED;
        style.prefix_suffix_color = TEXT;
        let frame = &mut style.atom_layout.frame;
        frame.fill = if args.has_class("editor-search") {
            TAB_BAR
        } else {
            INPUT
        };
        frame.corner_radius = 4.into();
        frame.stroke = Stroke::new(
            1.,
            match args.state {
                WidgetState::Active => ACCENT,
                WidgetState::Hovered => BORDER,
                _ if args.has_class("editor-search") => Color32::from_gray(65),
                _ => Color32::from_gray(30),
            },
        );
        style
    }
}

// Retain the native checkbox's hit testing, keyboard and accessibility semantics.
struct EditorCheckboxes;
impl StyleProvider<CheckboxStyle> for EditorCheckboxes {
    fn style(&mut self, args: &StyleArgs<'_>) -> CheckboxStyle {
        let mut style: CheckboxStyle = DefaultStyle.style(args);
        style.check_stroke = Stroke::new(1.9, Color32::WHITE);
        style.checkbox_frame.corner_radius = 3.into();
        style.checkbox_size = 13.;
        style.checkbox_frame.stroke = Stroke::new(1., CHROME);
        if args.has_class("checked") {
            style.checkbox_frame.fill = ACTIVE;
        }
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
    layer_visibility_row(ui, visible, label, false, "")
}

pub fn layer_visibility_row(
    ui: &mut egui::Ui,
    visible: &mut bool,
    label: &str,
    active: bool,
    detail: &str,
) -> egui::Response {
    let text = RichText::new(label).color(if active {
        ACCENT
    } else if *visible {
        TEXT
    } else {
        MUTED
    });
    let label_row = (text, egui::Atom::grow());
    let checkbox = if detail.is_empty() {
        egui::Checkbox::new(visible, label_row)
    } else {
        egui::Checkbox::new(
            visible,
            (label_row, RichText::new(detail).size(11.).color(MUTED)),
        )
    };
    let response = ui
        .add_sized(
            [ui.available_width(), ui.spacing().interact_size.y],
            checkbox.with_class("layer-visibility"),
        )
        .accessible_name(label);
    let p = ui.painter().with_clip_rect(response.rect);
    let center = response.rect.left_center() + egui::vec2(10., 0.);
    let color = if response.hovered() || response.has_focus() {
        Color32::WHITE
    } else if *visible {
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
        let frame = &mut style.atom_layout.frame;
        let selected = args.classes.has_class(&egui::Button::CLASS_SELECTED);
        if args.has_class("editor-close") {
            frame.corner_radius = 3.into();
            frame.stroke = Stroke::NONE;
            frame.fill = match args.state {
                WidgetState::Hovered | WidgetState::Active => HOVER,
                _ => Color32::TRANSPARENT,
            };
            style.atom_layout.text_style.color = match args.state {
                WidgetState::Hovered | WidgetState::Active => Color32::WHITE,
                _ => MUTED,
            };
        }
        if args.has_class("editor-danger") {
            frame.corner_radius = 4.into();
            frame.stroke = Stroke::NONE;
            frame.fill = match args.state {
                WidgetState::Hovered => ERROR.gamma_multiply(0.82),
                WidgetState::Active => ERROR.gamma_multiply(0.64),
                _ => ERROR.gamma_multiply(0.70),
            };
            style.atom_layout.text_style.color = Color32::WHITE;
        }
        if selected {
            style.atom_layout.text_style.color = Color32::WHITE;
            frame.fill = if args.state == WidgetState::Hovered {
                ACTIVE
            } else {
                SELECTED
            };
        }
        // Combo boxes and DragValue use ButtonStyle outside text-entry mode.
        if args.classes.has_class(&egui::ComboBox::CLASS)
            || args.classes.has_class(&egui::DragValue::CLASS)
        {
            frame.fill = INPUT;
            frame.stroke = Stroke::new(
                1.,
                match args.state {
                    WidgetState::Active => ACCENT,
                    WidgetState::Hovered => BORDER,
                    _ => CHROME,
                },
            );
            frame.corner_radius = 4.into();
        }
        if args.has_class("editor-row") {
            frame.corner_radius = 0.into();
            frame.stroke = Stroke::NONE;
        }
        if args.has_class("editor-tab") {
            frame.corner_radius = 3.into();
            frame.fill = match (selected, args.state) {
                (true, _) => SELECTED,
                (false, WidgetState::Hovered | WidgetState::Active) => HOVER,
                _ => Color32::TRANSPARENT,
            };
            frame.stroke = Stroke::NONE;
        }
        if args.has_class("editor-page") {
            frame.corner_radius = egui::CornerRadius {
                nw: 4,
                ne: 4,
                ..Default::default()
            };
            frame.stroke = Stroke::NONE;
            frame.fill = match (selected, args.state) {
                (true, _) => PANEL,
                (false, WidgetState::Hovered | WidgetState::Active) => SURFACE,
                _ => CHROME,
            };
        }
        if args.has_class("editor-primary") {
            frame.fill = match args.state {
                WidgetState::Hovered => Color32::from_rgb(92, 133, 215),
                WidgetState::Active => Color32::from_rgb(61, 97, 163),
                _ => PRIMARY,
            };
            frame.stroke = Stroke::NONE;
            style.atom_layout.text_style.color = Color32::WHITE;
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

/// In-pane navigation uses the same raised edge as dock tabs.
pub fn navigation_tab(
    ui: &mut egui::Ui,
    text: &str,
    active: bool,
    enabled: bool,
) -> egui::Response {
    ui.add_enabled(enabled, workspace_tab(text, active))
}

pub fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .inner_margin(egui::Margin::symmetric(6, 5))
}

/// Keep dialogs usable after a resize, including with remembered window sizes.
pub fn window<'a>(ctx: &egui::Context, title: &str, id: &str, size: Vec2) -> egui::Window<'a> {
    let bounds = ctx.content_rect().shrink(12.);
    let max = (bounds.size() - egui::vec2(26., 54.)).max(egui::vec2(240., 160.));
    let size = size.min(max);
    egui::Window::new(title)
        .id(egui::Id::unique(id))
        .frame(window_frame(ctx))
        .collapsible(false)
        .default_size(size)
        .min_size(egui::vec2(320., 180.).min(size))
        .max_size(max)
        .default_pos(bounds.center() - (size + egui::vec2(24., 48.)) * 0.5)
        .constrain_to(bounds)
}

/// Keep every floating editor window on the same surface with a slightly
/// stronger edge than the docked panes. This also gives remembered windows a
/// predictable inset when their content size changes between releases.
pub fn window_frame(ctx: &egui::Context) -> egui::Frame {
    egui::Frame::window(&ctx.global_style())
        .fill(PANEL)
        .stroke(Stroke::new(1., Color32::from_gray(58)))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(14, 12))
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
    let response = dialog(ctx, id).show(ctx, content);
    if previous_size != Some(response.response.rect.size()) {
        ctx.request_repaint();
    }
    response
}

pub fn dialog(ctx: &egui::Context, id: egui::Id) -> egui::Modal {
    egui::Modal::new(id)
        .frame(window_frame(ctx))
        .backdrop_color(Color32::from_black_alpha(145))
}

pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
        .with_class("editor-primary")
        .min_size(egui::vec2(86., 27.))
}

/// A destructive action should remain visually distinct from ordinary
/// secondary actions, especially in confirmation dialogs.
pub fn danger(text: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
        .with_class("editor-danger")
        .min_size(egui::vec2(86., 27.))
}

/// Shared title row for custom modals. Native `Window`s already provide their
/// own title bar, while `Modal`s need the same close affordance explicitly.
pub fn modal_header(
    ui: &mut egui::Ui,
    glyph: Glyph,
    title: &str,
    close_label: impl Into<String>,
) -> bool {
    let mut close = false;
    egui::Frame::new()
        .fill(CHROME)
        .stroke(Stroke::new(1., TAB_BAR))
        .inner_margin(egui::Margin::symmetric(10, 5))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                panel_title(ui, glyph, title);
                right_to_left(ui, |ui| {
                    if close_button(ui, close_label).clicked() {
                        close = true;
                    }
                });
            });
        });
    close
}

/// Footer surface used by custom dialogs and settings windows. Keeping the
/// footer on its own surface makes the primary action easier to find and keeps
/// it separated from a scrollable form.
pub fn dialog_footer<R>(
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    egui::Frame::new()
        .fill(TAB_BAR)
        .stroke(Stroke::new(1., BORDER.gamma_multiply(0.58)))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, add_contents)
}

/// Use the same compact close affordance in custom modal headers and inline
/// editors as the native window close button.
pub fn close_button(ui: &mut egui::Ui, label: impl Into<String>) -> egui::Response {
    ui.add_sized(
        [30., 30.],
        egui::Button::new(RichText::new("×").size(18.))
            .with_class("editor-close")
            .min_size(egui::vec2(30., 30.)),
    )
    .accessible_name(label)
}

pub fn tab(text: &str, selected: bool) -> egui::Button<'_> {
    egui::Button::selectable(selected, text)
        .with_class("editor-tab")
        .min_size(egui::vec2(0., 23.))
}

pub fn page_header(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    badge: Option<(&str, Color32)>,
) {
    section_with(ui, title, |ui| {
        if let Some((text, color)) = badge {
            right_to_left(ui, |ui| self::badge(ui, text, color));
        }
    });
    if !description.is_empty() {
        ui.add(egui::Label::new(RichText::new(description).color(MUTED)).wrap());
    }
}

pub fn section_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(PANEL)
        .inner_margin(egui::Margin::symmetric(4, 2))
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

/// Only replace the underlying path when the user edits the displayed text.
pub fn path_input<'a>(value: &'a mut String, hint: &'a str) -> impl egui::Widget + 'a {
    move |ui: &mut egui::Ui| {
        let mut text = crate::labels::path(&*value);
        let response = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(f32::INFINITY)
                .hint_text(hint),
        );
        if response.changed() {
            *value = text;
        }
        response
    }
}

pub fn path_entry(ui: &mut egui::Ui, value: &mut String, hint: &str, browse: &str) -> bool {
    ui.horizontal(|ui| {
        let width = (ui.available_width() - 76.).max(100.);
        ui.add_sized([width, 24.], path_input(value, hint))
            .accessible_name(hint)
            .on_hover_text(crate::labels::path(&*value));
        ui.add_sized([68., 24.], egui::Button::new(browse))
            .clicked()
    })
    .inner
}

/// Use the full row as the hit target while keeping names aligned on the left.
pub fn catalog_row<'a>(label: impl egui::IntoAtoms<'a>, selected: bool) -> egui::Button<'a> {
    egui::Button::selectable(selected, (label, egui::Atom::grow()))
        .with_class("editor-row")
        .truncate()
}

/// A fixed thumbnail slot keeps rows aligned even for missing or tiny images.
pub fn thumbnail(
    ui: &mut egui::Ui,
    texture: Option<&egui::TextureHandle>,
    detail: impl FnOnce() -> String,
) {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(44., 40.), egui::Sense::hover());
    let p = ui.painter().with_clip_rect(rect);
    p.rect_filled(rect, 3, TAB_BAR);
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
    section_with(ui, title, |ui| {
        if !detail.is_empty() {
            right_to_left(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(detail).size(11.).color(MUTED)).truncate())
                    .on_hover_text(detail);
            });
        }
    });
}

pub fn section_with(ui: &mut egui::Ui, title: &str, trailing: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(SURFACE)
        .inner_margin(egui::Margin::symmetric(7, 0))
        .corner_radius(0)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(12.).strong());
                trailing(ui);
            });
        });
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
    Infantry,
    Vehicle,
    Aircraft,
    Tree,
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
        Icon::Infantry => {
            p.circle_filled(at(8., 4.), 3., color);
            p.add(egui::Shape::convex_polygon(
                vec![
                    at(2., 14.),
                    at(3., 10.),
                    at(6., 8.),
                    at(10., 8.),
                    at(13., 10.),
                    at(14., 14.),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Vehicle => {
            p.rect_filled(Rect::from_min_max(at(4., 3.), at(10., 7.)), 1., color);
            line(&[[9., 5.], [15., 5.]]);
            p.rect_filled(Rect::from_min_max(at(1., 8.), at(15., 14.)), 3., color);
            for x in [4., 8., 12.] {
                p.circle_filled(at(x, 11.), 1.4, TAB_BAR);
            }
        }
        Icon::Aircraft => {
            line(&[[8., 1.], [8., 14.]]);
            line(&[[1., 10.], [8., 5.], [15., 10.]]);
            line(&[[5., 15.], [8., 12.], [11., 15.]]);
        }
        Icon::Tree => {
            line(&[[8., 9.], [8., 15.]]);
            for y in [1., 5.] {
                p.add(egui::Shape::convex_polygon(
                    vec![at(8., y), at(14., y + 7.), at(2., y + 7.)],
                    color,
                    Stroke::NONE,
                ));
            }
        }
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
            Icon::Infantry => tr!(editing.infantry),
            Icon::Vehicle => tr!(editing.vehicles),
            Icon::Aircraft => tr!(editing.aircraft),
            Icon::Tree => tr!(editing.trees_terrain_objects),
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
    } else if selected || response.hovered() {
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

#[cfg(windows)]
#[test]
fn path_input_keeps_original_until_edited() {
    use egui_kittest::kittest::Queryable as _;
    let raw = r"\\?\C:\maps\example.yrm";
    let mut h = egui_kittest::Harness::<String>::builder().build_ui_state(
        |ui, value| {
            path_entry(ui, value, "Map", "Browse");
        },
        raw.to_owned(),
    );
    h.get_by_label("Map").focus();
    h.run();
    assert_eq!(
        h.get_by_label("Map").value().as_deref(),
        Some(r"C:\maps\example.yrm")
    );
    assert_eq!(h.state(), raw);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Map").type_text("other.map");
    h.run();
    assert_eq!(h.state(), "other.map");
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
        let light_pixels = image
            .enumerate_pixels()
            .filter(|(x, y, pixel)| {
                inside.contains(eframe::egui::pos2(*x as f32, *y as f32))
                    && pixel[0] > 205
                    && pixel[1] > 205
                    && pixel[2] > 205
            })
            .count();
        assert!(
            light_pixels > 20,
            "primary button text disappeared: {light_pixels} light pixels"
        );
    }
}
