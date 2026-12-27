use super::*;
use crate::ui_theme as theme;
use egui::Key;

impl Pen {
    fn tools() -> [(Self, &'static str, Key); 7] {
        [
            (Self::Brush, tr!(terrain.sketch_brush), Key::B),
            (Self::Line, tr!(terrain.sketch_line), Key::L),
            (Self::Rect, tr!(terrain.sketch_rect), Key::R),
            (Self::Outline, tr!(terrain.sketch_outline), Key::P),
            (Self::Fill, tr!(terrain.sketch_fill), Key::G),
            (Self::Erase, tr!(common.erase), Key::E),
            (Self::Sample, tr!(terrain.sketch_sample), Key::I),
        ]
    }
    fn supports(self, kind: Kind) -> bool {
        kind.layer() != Layer::Roads || matches!(self, Self::Line | Self::Erase | Self::Sample)
    }
}
impl SketchState {
    fn save_hint(&self, label: &str) -> String {
        match &self.file {
            Some((path, _)) => format!("{label}\n{}", path.display()),
            None => label.to_owned(),
        }
    }
    pub(super) fn report(&mut self, result: Result<()>, ok: &str) {
        self.error = result.is_err();
        self.message = match result {
            Ok(()) => ok.to_owned(),
            Err(e) => format!("{e:#}"),
        };
    }
    pub(crate) fn shortcuts(&mut self, ctx: &egui::Context, undo: bool, redo: bool, cancel: bool) {
        if cancel {
            self.cancel();
        } else if undo || redo {
            self.history(redo);
        } else if !self.drawing() {
            ctx.input_mut(|i| {
                for (tool, _, key) in Pen::tools() {
                    if tool.supports(self.kind) && i.consume_key(egui::Modifiers::NONE, key) {
                        self.pen = tool;
                    }
                }
                if self.uses_radius() && i.consume_key(egui::Modifiers::NONE, Key::OpenBracket) {
                    self.radius = self.radius.saturating_sub(1);
                }
                if self.uses_radius() && i.consume_key(egui::Modifiers::NONE, Key::CloseBracket) {
                    self.radius = (self.radius + 1).min(24);
                }
            });
        }
    }
    pub fn status(&self, ui: &mut egui::Ui, cell: Option<Cell>, terrain: Option<(u8, Option<u8>)>) {
        ui.horizontal(|ui| {
            {
                let tool = Pen::tools()
                    .into_iter()
                    .find(|t| t.0 == self.pen)
                    .unwrap()
                    .1;
                let color = self.draft.palette.color(self.kind);
                swatch(ui, color);
                let mut name = self.draft.palette.description(self.kind);
                if self.kind.layer() == Layer::Ground {
                    let surface = self.draft.palette.surface(self.kind).label();
                    if self.draft.palette.name(self.kind) != surface {
                        name.push_str(&format!(" · {surface}"));
                    }
                }
                ui.label(format!("{name}  ·  {tool}"));
                if let Some(at) = cell {
                    ui.separator();
                    ui.monospace(format!("X {:03}   Y {:03}", at[0], at[1]));
                    if let Some((original, slope)) = terrain {
                        let target = self
                            .target_height(at, original)
                            .unwrap_or(i16::from(original));
                        let text = if target == i16::from(original) {
                            format!("Z {original}")
                        } else {
                            format!("Z {original} → {target}")
                        };
                        if (0..=127).contains(&target) {
                            ui.monospace(text);
                        } else {
                            ui.colored_label(Color32::LIGHT_RED, text);
                        }
                        if let Some(s) = slope.filter(|&s| s != 0) {
                            let [n, e, b, w] = ra2_map_scene::flatten_tools::RAMPS[usize::from(s)]
                                .map(|h| u16::from(h) + u16::from(original));
                            ui.monospace(format!("↑{n}  →{e}  ↓{b}  ←{w}"));
                        }
                    }
                    if let Some(k) = self.at(at) {
                        ui.weak(self.draft.palette.description(k));
                    }
                }
            }
            ui.separator();
            let (text, color) = if !self.message.is_empty() {
                (
                    self.message.as_str(),
                    if self.error {
                        Color32::LIGHT_RED
                    } else {
                        theme::GREEN
                    },
                )
            } else {
                (tr!(terrain.sketch_short_controls), theme::MUTED)
            };
            ui.add(egui::Label::new(egui::RichText::new(text).color(color)).truncate())
                .on_hover_text(if self.message.is_empty() {
                    tr!(terrain.sketch_controls)
                } else {
                    text
                });
        });
    }

    fn palette(&mut self, ui: &mut egui::Ui) {
        for layer in Layer::ALL {
            ui.add_space(4.);
            let heading = egui::RichText::new(layer.label())
                .size(12.)
                .strong()
                .color(theme::MUTED);
            if layer == Layer::Ground {
                ui.horizontal(|ui| {
                    ui.label(heading);
                    theme::right_to_left(ui, |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(tr!(common.custom))
                                        .color(theme::ACCENT)
                                        .size(12.),
                                )
                                .frame(false),
                            )
                            .on_hover_text(tr!(terrain.sketch_customize))
                            .clicked()
                        {
                            self.palette_editor = Some(PaletteEditor::new(&self.draft, self.level));
                        }
                    });
                });
            } else {
                ui.label(heading);
            }
            let kinds: Vec<_> = self
                .draft
                .palette
                .choices(self.level)
                .into_iter()
                .filter(|k| k.layer() == layer && !matches!(k,Kind::Bridge(b) if *b != self.bridge))
                .collect();
            let columns = if layer == Layer::Roads { 3 } else { 2 };
            for row in kinds.chunks(columns) {
                ui.horizontal(|ui| {
                    let width = (ui.available_width()
                        - ui.spacing().item_spacing.x * (columns - 1) as f32)
                        / columns as f32;
                    let compact = layer == Layer::Roads && width < 82.;
                    let chip_size = if compact { 10. } else { 14. };
                    for &kind in row {
                        let selected = self.kind == kind;
                        let button = egui::Button::new((
                            egui::Atom::custom(
                                egui::IdSalt::new("chip"),
                                [if compact { 10. } else { 18. }, 14.],
                            ),
                            if matches!(kind, Kind::Bridge(_)) {
                                tr!(assets.bridge).to_owned()
                            } else {
                                self.draft.palette.description(kind)
                            },
                            egui::Atom::grow(),
                        ))
                        .truncate()
                        .selected(selected);
                        let button = if selected {
                            button.stroke(egui::Stroke::new(1., theme::ACCENT))
                        } else {
                            button
                        };
                        let response = ui.add_sized([width, 30.], button).on_hover_ui(|ui| {
                            ui.strong(self.draft.palette.description(kind));
                            if layer == Layer::Ground {
                                ui.weak(format!(
                                    "{} · {}",
                                    tr!(common.type_label),
                                    self.draft.palette.surface(kind).label()
                                ));
                            }
                            ui.label(self.draft.palette.hint(kind));
                        });
                        let chip = egui::Rect::from_center_size(
                            response.rect.left_center()
                                + egui::vec2(if compact { 11. } else { 15. }, 0.),
                            egui::Vec2::splat(chip_size),
                        );
                        ui.painter()
                            .rect_filled(chip, 3, self.draft.palette.color(kind));
                        if response.clicked() {
                            self.select(kind);
                        }
                    }
                });
            }
        }
        ui.add_space(5.);
        ui.separator();
        ui.add_space(4.);
        if matches!(self.kind, Kind::Bridge(_)) && self.pen == Pen::Line {
            egui::ComboBox::from_id_salt("sketch-bridge")
                .width(ui.available_width())
                .selected_text(crate::i18n::text(self.bridge.name()))
                .show_ui(ui, |ui| {
                    for bridge in BridgeKind::ALL {
                        if ui
                            .selectable_label(
                                bridge == self.bridge,
                                crate::i18n::text(bridge.name()),
                            )
                            .clicked()
                        {
                            self.select(Kind::Bridge(bridge));
                        }
                    }
                })
                .response
                .accessible_name(tr!(terrain.build_bridge));
        }
        if let Kind::Height(_) = self.kind
            && !matches!(self.pen, Pen::Erase | Pen::Sample)
        {
            ui.horizontal(|ui| {
                ui.label(tr!(common.height));
                theme::right_to_left(ui, |ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.level)
                            .range(0..=terrain_tools::MAX_TERRAIN_LEVEL),
                    )
                });
                self.kind = Kind::Height(self.level);
            });
        }
        if self.uses_radius() {
            theme::section(
                ui,
                tr!(terrain.sketch_radius),
                &format!("{} × {}", 2 * self.radius + 1, 2 * self.radius + 1),
            );
            ui.spacing_mut().slider_width = (ui.available_width() - 58.).max(40.);
            ui.add(egui::Slider::new(&mut self.radius, 0..=24))
                .on_hover_text("[   ]");
            ui.horizontal(|ui| {
                let width = half(ui);
                for (round, name) in [
                    (true, tr!(terrain.sketch_round)),
                    (false, tr!(terrain.sketch_square)),
                ] {
                    if ui
                        .add_sized([width, 25.], theme::tab(name, round == self.round))
                        .clicked()
                    {
                        self.round = round;
                    }
                }
            });
            ui.add_space(6.);
        }
        ui.weak(match self.pen {
            Pen::Outline => tr!(terrain.sketch_outline_hint),
            Pen::Fill => tr!(terrain.sketch_fill_hint),
            Pen::Sample => tr!(terrain.sketch_sample_hint),
            Pen::Erase if self.kind.layer() != Layer::Roads => tr!(terrain.sketch_erase_hint),
            _ => self.draft.palette.hint(self.kind),
        });
    }

    fn count(&self, layer: Layer) -> String {
        let n = self.counts[layer as usize];
        if layer == Layer::Roads {
            tr!(terrain.sketch_segments, arg0 = n)
        } else {
            tr!(terrain.sketch_cells, arg0 = n)
        }
    }
    pub fn inspector(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.);
        ui.add_enabled_ui(!self.drawing(), |ui| {
            theme::section(ui, tr!(terrain.sketch_layers), tr!(terrain.sketch_included));
            for layer in Layer::ALL {
                let i = layer as usize;
                if layer == Layer::Notes {
                    ui.separator();
                }
                ui.horizontal(|ui| {
                    let label =
                        egui::RichText::new(layer.label()).color(if self.kind.layer() == layer {
                            theme::ACCENT
                        } else {
                            theme::TEXT
                        });
                    if ui
                        .checkbox(&mut self.visible[i], label)
                        .on_hover_text(tr!(terrain.sketch_visible_hint))
                        .changed()
                    {
                        self.message.clear();
                    }
                    theme::right_to_left(ui, |ui| {
                        ui.weak(self.count(layer));
                    });
                });
            }
            ui.add_space(8.);
            ui.separator();
            ui.add_space(6.);
            theme::section(ui, tr!(terrain.sketch_display), "");
            for pair in [
                [
                    (&mut self.terrain, tr!(terrain.sketch_terrain)),
                    (&mut self.grid, tr!(terrain.sketch_grid)),
                ],
                [
                    (&mut self.heights, tr!(terrain.sketch_numbers)),
                    (&mut self.boundaries, tr!(terrain.sketch_boundary)),
                ],
            ] {
                ui.horizontal(|ui| {
                    let width = half(ui);
                    for (value, name) in pair {
                        ui.add_sized(
                            [width, 23.],
                            egui::Checkbox::new(value, (name, egui::Atom::grow())),
                        );
                    }
                });
            }
            ui.add_space(6.);
            opacity(ui, tr!(terrain.sketch_opacity), &mut self.opacity, 10.);
            ui.add_space(8.);
            ui.separator();
            theme::section(ui, tr!(terrain.sketch_brief), "MCP");
            if !self.draft.palette.brief.is_empty() {
                ui.label(&self.draft.palette.brief);
            }
            ui.weak(tr!(terrain.sketch_mcp_hint));
            if ui.button(tr!(terrain.sketch_edit_brief)).clicked() {
                self.palette_editor = Some(PaletteEditor::new(&self.draft, self.level));
            }
        });
    }

    fn reference_ui(&mut self, ui: &mut egui::Ui) {
        let Some(reference) = &mut self.reference else {
            ui.weak(tr!(terrain.sketch_reference_hint));
            return;
        };
        ui.checkbox(&mut reference.show, tr!(terrain.sketch_reference));
        opacity(
            ui,
            tr!(terrain.sketch_ref_opacity),
            &mut reference.opacity,
            0.,
        );
        ui.separator();
        theme::section(ui, tr!(terrain.sketch_mapping), "");
        for (n, (color, kind)) in reference.colors.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                swatch(ui, *color);
                ui.monospace(format!(
                    "#{:02X}{:02X}{:02X}",
                    color.r(),
                    color.g(),
                    color.b()
                ));
                egui::ComboBox::from_id_salt(("sketch-colors", n))
                    .width(ui.available_width().max(70.))
                    .selected_text(kind.map_or_else(
                        || tr!(terrain.sketch_ignore).to_string(),
                        |k| self.draft.palette.description(k),
                    ))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(kind, None, tr!(terrain.sketch_ignore));
                        for k in self
                            .draft
                            .palette
                            .choices(self.level)
                            .into_iter()
                            .filter(|k| k.layer() != Layer::Roads)
                        {
                            ui.selectable_value(kind, Some(k), self.draft.palette.description(k));
                        }
                    });
            });
        }
        ui.add_space(5.);
        ui.horizontal(|ui| {
            ui.label(tr!(terrain.sketch_smoothing));
            theme::right_to_left(ui, |ui| {
                ui.add(egui::DragValue::new(&mut reference.smoothing).range(0..=8))
            });
        });
        ui.horizontal(|ui| {
            ui.label(tr!(terrain.sketch_min_area));
            theme::right_to_left(ui, |ui| {
                ui.add(egui::DragValue::new(&mut reference.min_area).range(1..=500))
            });
        });
        ui.weak(tr!(terrain.sketch_trace_hint));
        let apply = ui
            .add_sized(
                [ui.available_width(), 28.],
                theme::primary(tr!(terrain.sketch_trace)),
            )
            .clicked();
        let remove = ui.small_button(tr!(terrain.sketch_remove)).clicked();
        if apply {
            let marks = reference.mapped();
            if marks.is_empty() {
                self.report(Err(anyhow::anyhow!(tr!(terrain.sketch_none_mapped))), "");
                return;
            }
            for &((layer, _), _) in &marks {
                self.visible[layer as usize] = true;
            }
            let count = marks.len();
            self.record(marks, None);
            self.report(Ok(()), &tr!(terrain.sketch_traced, arg0 = count));
        }
        if remove {
            self.reference = None;
        }
    }
}

fn swatch(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(13.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3, color);
}
fn half(ui: &egui::Ui) -> f32 {
    (ui.available_width() - ui.spacing().item_spacing.x) * 0.5
}
fn opacity(ui: &mut egui::Ui, name: &str, value: &mut f32, min: f32) {
    let mut percent = (*value * 100.).round();
    ui.label(name);
    ui.spacing_mut().slider_width = (ui.available_width() - 64.).max(40.);
    if ui
        .add(
            egui::Slider::new(&mut percent, min..=100.)
                .integer()
                .suffix("%"),
        )
        .changed()
    {
        *value = percent / 100.;
    }
}
impl Kind {
    pub(super) fn hint(self) -> &'static str {
        match self {
            Kind::Water | Kind::Land | Kind::Plateau | Kind::Custom(_) => {
                tr!(terrain.sketch_region_hint)
            }
            Kind::Height(_) => tr!(terrain.sketch_height_hint),
            Kind::Bridge(_) => tr!(terrain.sketch_bridge_hint),
            Kind::Paved | Kind::Dirt => tr!(terrain.sketch_road_hint),
            Kind::Ore | Kind::Gems => tr!(terrain.sketch_resource_hint),
            Kind::Base | Kind::Forbidden => tr!(terrain.sketch_note_hint),
        }
    }
}
impl Editor {
    pub fn sketch_palette(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        ui.add_enabled_ui(!self.sketch.drawing(), |ui| {
            ui.horizontal(|ui| {
                let width = half(ui);
                for (value, label) in [
                    (false, tr!(terrain.sketch_palette)),
                    (true, tr!(terrain.sketch_reference_tab)),
                ] {
                    if ui
                        .add_sized(
                            [width, 28.],
                            theme::tab(label, self.sketch.reference_tab == value),
                        )
                        .clicked()
                    {
                        self.sketch.reference_tab = value;
                    }
                }
            });
            if self.sketch.reference_tab {
                ui.add_space(8.);
                if ui
                    .add_sized(
                        [ui.available_width(), 28.],
                        egui::Button::new(tr!(terrain.sketch_import)),
                    )
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("PNG / JPEG", &["png", "jpg", "jpeg"])
                        .pick_file()
                {
                    let result = files::Reference::load(ui.ctx(), scene, &path)
                        .map(|image| self.sketch.reference = Some(image));
                    self.sketch.report(result, tr!(terrain.sketch_imported));
                }
                self.sketch.reference_ui(ui);
            } else {
                if ui.available_height() < 550. || ui.available_width() < 250. {
                    ui.spacing_mut().item_spacing.y = 2.;
                    ui.spacing_mut().interact_size.y = 20.;
                }
                self.sketch.palette(ui);
            }
        });
    }

    fn sketch_file_menu(&mut self, ui: &mut egui::Ui) {
        ui.menu_button(tr!(terrain.sketch_files), |ui| {
            if ui
                .add(egui::Button::new(tr!(terrain.sketch_open)).shortcut_text("Ctrl+O"))
                .clicked()
            {
                ui.close();
                self.open_sketch_file();
            }
            if ui
                .add(egui::Button::new(tr!(terrain.sketch_save)).shortcut_text("Ctrl+S"))
                .on_hover_text(self.sketch.save_hint(tr!(terrain.sketch_save_hint)))
                .clicked()
            {
                ui.close();
                self.save_sketch(false);
            }
            if ui
                .add(egui::Button::new(tr!(terrain.sketch_save_as)).shortcut_text("Ctrl+Shift+S"))
                .clicked()
            {
                ui.close();
                self.save_sketch(true);
            }
            ui.separator();
            let layer = self.sketch.kind.layer();
            if ui
                .add_enabled(
                    self.sketch.counts[layer as usize] > 0,
                    egui::Button::new(format!(
                        "{} · {}",
                        tr!(terrain.sketch_clear_layer),
                        layer.label()
                    )),
                )
                .clicked()
            {
                ui.close();
                let keys = self
                    .sketch
                    .draft
                    .paint
                    .keys()
                    .filter(|k| k.0 == layer)
                    .map(|&key| (key, None))
                    .collect::<Vec<_>>();
                self.sketch
                    .record(keys, (layer == Layer::Roads).then(Vec::new));
            }
            if ui
                .add_enabled(
                    !self.sketch.is_empty(),
                    egui::Button::new(
                        egui::RichText::new(tr!(terrain.sketch_clear)).color(theme::WARNING),
                    ),
                )
                .clicked()
            {
                ui.close();
                self.sketch.replace(Draft {
                    palette: self.sketch.draft.palette.clone(),
                    ..Default::default()
                });
            }
        });
    }

    pub fn sketch_actions(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().interact_size.y = 27.;
        ui.horizontal_wrapped(|ui| {
            if self.sketch.drawing() {
                ui.disable();
            }
            self.sketch_file_menu(ui);
            if theme::button_with_height(ui, theme::Icon::Save, "", 28., 27., false)
                .on_hover_text(
                    self.sketch
                        .save_hint(&format!("{}  Ctrl+S", tr!(terrain.sketch_save))),
                )
                .clicked()
            {
                self.save_sketch(false);
            }
            ui.separator();
            for (redo, icon, label, enabled) in [
                (
                    false,
                    theme::Icon::Undo,
                    tr!(common.undo),
                    !self.sketch.undo.is_empty(),
                ),
                (
                    true,
                    theme::Icon::Redo,
                    tr!(common.redo),
                    !self.sketch.redo.is_empty(),
                ),
            ] {
                let response = ui
                    .add_enabled_ui(enabled, |ui| {
                        theme::button_with_height(ui, icon, "", 28., 27., false)
                    })
                    .inner;
                if response
                    .on_hover_text(format!("{label}  Ctrl+{}", if redo { "Y" } else { "Z" }))
                    .clicked()
                {
                    self.sketch.history(redo);
                }
            }
            ui.separator();
            for (tool, label, key) in Pen::tools() {
                if !tool.supports(self.sketch.kind) {
                    continue;
                }
                if tool == Pen::Erase {
                    ui.separator();
                }
                if ui
                    .add(
                        egui::Button::selectable(self.sketch.pen == tool, label)
                            .min_size(egui::vec2(45., 27.)),
                    )
                    .on_hover_text(format!("{label}  {key:?}"))
                    .clicked()
                {
                    self.sketch.pen = tool;
                    self.sketch.reference_tab = false;
                }
            }
            let min = theme::icon_button_width(ui, tr!(terrain.sketch_copy_agent), 92.);
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_size_before_wrap().x.max(min), 27.),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .add_enabled(
                            self.sketch.has_visible_marks(),
                            theme::primary(tr!(terrain.sketch_copy_agent)),
                        )
                        .on_hover_text(tr!(terrain.sketch_mcp_hint))
                        .on_disabled_hover_text(tr!(terrain.sketch_unavailable))
                        .clicked()
                    {
                        ui.ctx()
                            .copy_text(tr!(terrain.sketch_agent_request).to_owned());
                        self.sketch.report(Ok(()), tr!(terrain.sketch_copied));
                    }
                    if self.sketch.dirty() && ui.available_width() > 115. {
                        ui.add_space(8.);
                        ui.colored_label(theme::WARNING, tr!(terrain.sketch_dirty))
                            .on_hover_text(tr!(terrain.sketch_unsaved_hint));
                    }
                },
            );
        });
    }
}
