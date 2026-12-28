//! Region identities survive renaming, recoloring and changes to the art brief.
use super::*;
use crate::ui_theme as theme;

const NAME_LIMIT: usize = 24;
const DETAIL_LIMIT: usize = 240;
const BRIEF_LIMIT: usize = 1000;
const CUSTOM_LIMIT: usize = 64;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", content = "value", rename_all = "snake_case")]
pub(super) enum Elevation {
    #[default]
    Keep,
    Fixed(u8),
    Relative(i8),
}
impl Elevation {
    pub(super) fn target(self, original: u8) -> i16 {
        match self {
            Self::Keep => original.into(),
            Self::Fixed(h) => h.into(),
            Self::Relative(d) => i16::from(original) + i16::from(d),
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Keep => tr!(terrain.sketch_keep),
            Self::Fixed(_) => tr!(terrain.sketch_fixed),
            Self::Relative(_) => tr!(terrain.sketch_relative),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Surface {
    Land,
    Water,
}
impl Surface {
    fn preset(kind: Kind) -> Self {
        if kind == Kind::Water {
            Self::Water
        } else {
            Self::Land
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Water => tr!(terrain.sketch_water),
            Self::Land => tr!(terrain.sketch_land),
        }
    }
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Style {
    #[serde(skip_serializing_if = "Option::is_none")]
    surface: Option<Surface>,
    elevation: Elevation,
    name: String,
    detail: String,
    color: Option<[u8; 3]>,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct GroundPalette {
    water: Style,
    land: Style,
    plateau: Style,
    height: Style,
    custom: BTreeMap<u32, Style>,
    pub(super) brief: String,
}

impl GroundPalette {
    pub(super) fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(super) fn valid(&self) -> bool {
        self.custom.len() <= CUSTOM_LIMIT
            && self.brief.chars().count() <= BRIEF_LIMIT
            && self
                .custom
                .values()
                .all(|s| !s.name.is_empty() && s.color.is_some())
            && [&self.water, &self.land, &self.plateau, &self.height]
                .into_iter()
                .chain(self.custom.values())
                .all(|s| {
                    !matches!(
                        s.elevation,
                        Elevation::Fixed(128..) | Elevation::Relative(-128)
                    ) && s.detail.chars().count() <= DETAIL_LIMIT
                        && s.name.trim() == s.name
                        && s.name.chars().count() <= NAME_LIMIT
                        && !s.name.chars().any(char::is_control)
                })
    }

    fn style(&self, kind: Kind) -> Option<&Style> {
        match kind {
            Kind::Custom(id) => self.custom.get(&id),
            Kind::Water => Some(&self.water),
            Kind::Land => Some(&self.land),
            Kind::Plateau => Some(&self.plateau),
            Kind::Height(_) => Some(&self.height),
            _ => None,
        }
    }

    pub(super) fn contains(&self, kind: Kind) -> bool {
        !matches!(kind, Kind::Custom(id) if !self.custom.contains_key(&id))
    }
    pub(super) fn choices(&self, level: u8) -> impl Iterator<Item = Kind> + '_ {
        Kind::choices(level)
            .into_iter()
            .chain(self.custom.keys().copied().map(Kind::Custom))
    }
    pub(super) fn detail(&self, kind: Kind) -> &str {
        self.style(kind).map_or("", |s| s.detail.as_str())
    }
    pub(super) fn hint(&self, kind: Kind) -> &str {
        match self.detail(kind) {
            "" => kind.hint(),
            detail => detail,
        }
    }

    pub(super) fn name(&self, kind: Kind) -> &str {
        self.style(kind)
            .map(|v| v.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| kind.label())
    }

    pub(super) fn color(&self, kind: Kind) -> Color32 {
        match self.style(kind).and_then(|s| s.color) {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => kind.color(),
        }
    }

    pub(super) fn surface(&self, kind: Kind) -> Surface {
        self.style(kind)
            .and_then(|s| s.surface)
            .unwrap_or_else(|| Surface::preset(kind))
    }
    pub(super) fn elevation(&self, kind: Kind) -> Elevation {
        if let Kind::Height(h) = kind {
            Elevation::Fixed(h)
        } else {
            self.style(kind).map(|s| s.elevation).unwrap_or_default()
        }
    }
    pub(super) fn description(&self, kind: Kind) -> String {
        let name = self.name(kind);
        match kind {
            Kind::Height(level) => format!("{name} {level}"),
            _ => match self.elevation(kind) {
                Elevation::Keep => name.to_owned(),
                Elevation::Fixed(h) => format!("{name} ={h}"),
                Elevation::Relative(d) => format!("{name} {d:+}"),
            },
        }
    }
}

#[derive(Default)]
struct Row {
    surface: Option<Surface>,
    elevation: Elevation,
    name: String,
    hex: String,
    detail: String,
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn rgb(kind: Kind) -> [u8; 3] {
    let c = kind.color();
    [c.r(), c.g(), c.b()]
}

impl Row {
    fn from_style(style: &Style) -> Self {
        Self {
            surface: style.surface,
            elevation: style.elevation,
            name: style.name.clone(),
            detail: style.detail.clone(),
            hex: style.color.map(hex).unwrap_or_default(),
        }
    }

    fn style(&self) -> Option<Style> {
        let raw = self.hex.trim();
        let color = if raw.is_empty() {
            None
        } else {
            let digits = raw.strip_prefix('#').unwrap_or(raw);
            if digits.len() != 6 || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let [_, r, g, b] = u32::from_str_radix(digits, 16).ok()?.to_be_bytes();
            Some([r, g, b])
        };
        Some(Style {
            surface: self.surface,
            elevation: self.elevation,
            name: self.name.trim().to_owned(),
            detail: self.detail.trim().to_owned(),
            color,
        })
    }

    fn show(&mut self, ui: &mut egui::Ui, kind: Kind, width: f32, used: bool) -> bool {
        let custom = matches!(kind, Kind::Custom(_));
        let label = match kind {
            Kind::Custom(id) => format!("#{id}"),
            _ => kind.label().to_owned(),
        };
        ui.weak(&label);
        ui.add_sized(
            [width * 0.36, 26.],
            egui::TextEdit::singleline(&mut self.name)
                .hint_text(kind.label())
                .char_limit(NAME_LIMIT)
                .desired_width(width * 0.36),
        )
        .accessible_name(format!("{} {}", label, tr!(fields.display_name)));
        ui.allocate_ui_with_layout(
            egui::vec2(132., 26.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let mut color = self
                    .style()
                    .and_then(|s| s.color)
                    .unwrap_or_else(|| rgb(kind));
                if ui.color_edit_button_srgb(&mut color).changed() {
                    self.hex = hex(color);
                }
                let invalid = self.style().is_none();
                let mut text = egui::TextEdit::singleline(&mut self.hex)
                    .font(egui::TextStyle::Monospace)
                    .hint_text(hex(rgb(kind)))
                    .desired_width(88.);
                if invalid {
                    text = text.text_color(crate::ui_theme::ERROR);
                }
                ui.add_sized([88., 26.], text)
                    .accessible_name(format!("{label} HEX"));
            },
        );
        let default = Surface::preset(kind);
        let mut surface = self.surface.unwrap_or(default);
        egui::ComboBox::from_id_salt(("surface", kind))
            .width(76.)
            .selected_text(surface.label())
            .show_ui(ui, |ui| {
                for choice in [Surface::Land, Surface::Water] {
                    if ui
                        .selectable_value(&mut surface, choice, choice.label())
                        .clicked()
                    {
                        self.surface = (choice != default).then_some(choice);
                    }
                }
            })
            .response
            .accessible_name(format!("{label} {}", tr!(common.type_label)));
        ui.add_sized(
            [width * 0.64, 26.],
            egui::TextEdit::singleline(&mut self.detail)
                .hint_text(tr!(terrain.sketch_detail_hint))
                .char_limit(DETAIL_LIMIT)
                .desired_width(width * 0.64),
        )
        .accessible_name(format!("{} {}", label, tr!(terrain.sketch_detail)));
        ui.allocate_ui_with_layout(
            egui::vec2(154., 26.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                if let Kind::Height(h) = kind {
                    ui.weak(format!("{} {h}", tr!(terrain.sketch_fixed)))
                        .on_hover_text(tr!(terrain.sketch_height_hint));
                    return;
                }
                egui::ComboBox::from_id_salt(("elevation", kind))
                    .width(86.)
                    .selected_text(self.elevation.label())
                    .show_ui(ui, |ui| {
                        for mode in [Elevation::Keep, Elevation::Fixed(0), Elevation::Relative(0)] {
                            let active = std::mem::discriminant(&self.elevation)
                                == std::mem::discriminant(&mode);
                            if ui.selectable_label(active, mode.label()).clicked() && !active {
                                self.elevation = mode;
                            }
                        }
                        ui.separator();
                        for (label, delta) in [
                            (tr!(terrain.sketch_peak), 4),
                            (tr!(terrain.sketch_basin), -4),
                        ] {
                            if ui.button(label).clicked() {
                                self.elevation = Elevation::Relative(delta);
                                ui.close();
                            }
                        }
                    })
                    .response
                    .accessible_name(format!("{label} {}", tr!(common.height)));
                match &mut self.elevation {
                    Elevation::Fixed(h) => {
                        ui.add(egui::DragValue::new(h).range(0..=127));
                    }
                    Elevation::Relative(d) => {
                        ui.add(egui::DragValue::new(d).range(-127..=127));
                    }
                    Elevation::Keep => {}
                }
            },
        );
        let remove = if custom {
            ui.add_enabled(
                !used,
                egui::Button::new(tr!(common.delete)).min_size(egui::vec2(54., 26.)),
            )
            .on_disabled_hover_text(tr!(terrain.sketch_style_height))
            .clicked()
        } else {
            if ui
                .add_enabled(
                    self.surface.is_some()
                        || self.elevation != Elevation::Keep
                        || !self.hex.is_empty()
                        || !self.name.is_empty()
                        || !self.detail.is_empty(),
                    egui::Button::new(tr!(common.reset)).min_size(egui::vec2(54., 26.)),
                )
                .clicked()
            {
                *self = Self::default();
            }
            false
        };
        ui.end_row();
        remove
    }
}

pub(super) struct PaletteEditor {
    rows: Vec<(Kind, Row)>,
    used: BTreeSet<Kind>,
    brief: String,
    next: u32,
    scroll: bool,
}

impl PaletteEditor {
    pub(super) fn new(draft: &Draft, level: u8) -> Self {
        let p = &draft.palette;
        Self {
            used: draft
                .paint
                .values()
                .copied()
                .filter(|k| matches!(k, Kind::Custom(_)))
                .collect(),
            rows: p
                .choices(level)
                .filter_map(|k| p.style(k).map(|s| (k, Row::from_style(s))))
                .collect(),
            brief: p.brief.clone(),
            next: p
                .custom
                .keys()
                .next_back()
                .copied()
                .unwrap_or(0)
                .saturating_add(1),
            scroll: false,
        }
    }
    fn add(&mut self) {
        while self.rows.iter().any(|(k, _)| *k == Kind::Custom(self.next)) {
            self.next = self.next.wrapping_add(1);
        }
        let id = self.next;
        self.next = id.wrapping_add(1);
        let c = Color32::from(egui::ecolor::Hsva::new(
            (id as f32 * 0.618034 + 0.28).fract(),
            0.57,
            0.92,
            1.,
        ));
        self.rows.push((
            Kind::Custom(id),
            Row {
                hex: hex([c.r(), c.g(), c.b()]),
                ..Default::default()
            },
        ));
        self.scroll = true;
    }
    fn value(&self) -> Option<GroundPalette> {
        let mut p = GroundPalette {
            brief: self.brief.trim().to_owned(),
            ..Default::default()
        };
        for (k, r) in &self.rows {
            let dest = match *k {
                Kind::Water => &mut p.water,
                Kind::Land => &mut p.land,
                Kind::Height(_) => &mut p.height,
                Kind::Plateau => &mut p.plateau,
                Kind::Custom(id) => p.custom.entry(id).or_default(),
                _ => return None,
            };
            *dest = r.style()?;
        }
        p.valid().then_some(p)
    }
}

impl SketchState {
    pub fn palette_dialog(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.palette_editor else {
            return;
        };
        let mut applied = None;
        let mut cancel = false;
        let mut close = false;
        let dialog = theme::modal(ctx, "sketch-ground-palette", |ui| {
            let width = (ctx.content_rect().width() - 64.).clamp(540., 980.);
            ui.set_width(width);
            close = theme::modal_header(
                ui,
                theme::Glyph::Settings,
                tr!(terrain.sketch_customize),
                tr!(common.close),
            );
            ui.add_space(5.);
            ui.weak(tr!(terrain.sketch_style_hint));
            ui.add_space(8.);
            let mut remove = None;
            let scroll = std::mem::take(&mut editor.scroll);
            egui::ScrollArea::both()
                .max_height((ctx.content_rect().height() - 310.).clamp(100., 370.))
                .show(ui, |ui| {
                    egui::Grid::new("sketch-region-rows")
                        .min_col_width(0.)
                        .spacing(egui::vec2(9., 7.))
                        .show(ui, |ui| {
                            for title in [
                                tr!(terrain.sketch_ground),
                                tr!(fields.display_name),
                                tr!(fields.color),
                                tr!(common.type_label),
                                tr!(terrain.sketch_detail),
                                tr!(common.height),
                                "",
                            ] {
                                ui.weak(title);
                            }
                            ui.end_row();
                            let last = editor.rows.len() - 1;
                            for (i, (kind, row)) in editor.rows.iter_mut().enumerate() {
                                let used = editor.used.contains(kind);
                                if row.show(ui, *kind, (width - 496.).max(232.), used) {
                                    remove = Some(i);
                                }
                                if scroll && i == last {
                                    ui.scroll_to_cursor(Some(egui::Align::BOTTOM));
                                }
                            }
                        });
                });
            if let Some(i) = remove {
                editor.rows.remove(i);
            }
            ui.add_space(6.);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        editor.rows.len() < 4 + CUSTOM_LIMIT,
                        egui::Button::new(tr!(terrain.sketch_add_region)),
                    )
                    .clicked()
                {
                    editor.add();
                }
                if ui.button(tr!(layout.restore_default_value)).clicked() {
                    for (_, r) in editor.rows.iter_mut().take(4) {
                        *r = Row::default();
                    }
                }
            });
            ui.add_space(6.);
            ui.strong(tr!(terrain.sketch_brief));
            egui::ScrollArea::vertical()
                .id_salt("sketch-brief")
                .max_height(84.)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut editor.brief)
                            .desired_rows(2)
                            .desired_width(width)
                            .char_limit(BRIEF_LIMIT)
                            .hint_text(tr!(terrain.sketch_brief_hint)),
                    )
                    .accessible_name(tr!(terrain.sketch_brief));
                });
            let value = editor.value();
            theme::dialog_footer(ui, |ui| {
                ui.horizontal(|ui| {
                    if let Some(p) = &value {
                        let mut colors = BTreeSet::new();
                        if p.choices(self.level)
                            .any(|k| !colors.insert(p.color(k).to_array()))
                        {
                            ui.colored_label(theme::WARNING, tr!(terrain.sketch_duplicate));
                        } else {
                            ui.weak(tr!(terrain.sketch_style_height));
                        }
                    } else {
                        ui.colored_label(crate::ui_theme::ERROR, tr!(terrain.sketch_style_invalid));
                    }
                    theme::right_to_left(ui, |ui| {
                        if ui
                            .add_enabled(
                                value.is_some(),
                                theme::primary(tr!(terrain.sketch_style_apply)),
                            )
                            .clicked()
                        {
                            applied = value;
                        }
                        cancel = ui.button(tr!(common.cancel)).clicked();
                    });
                });
            });
        });
        if close || cancel || dialog.should_close() {
            self.palette_editor = None;
        } else if let Some(palette) = applied {
            let added = palette
                .custom
                .keys()
                .rev()
                .find(|id| !self.draft.palette.custom.contains_key(id))
                .copied();
            self.palette_editor = None;
            self.record_with_palette([], None, Some(palette));
            if let Some(id) = added {
                self.select(Kind::Custom(id));
            }
        }
    }
}
