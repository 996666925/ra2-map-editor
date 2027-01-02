//! Controls and read-only diagnostics for the map analysis panel.
use super::{
    Analysis, Layer, Pick,
    draw::{GOAL_COLOR, START_COLOR},
};
mod pickers;
use crate::{editing::Editor, i18n::tr, map::MapScene, ui_theme as theme};
use eframe::egui;
use ra2_map_scene::navigation::{Endpoint, Grid, Outcome, Profile, Reason, edge};
use std::collections::BTreeMap;
use vera20k_core::util::direction::DIRECTION_DELTAS;

#[derive(Default)]
pub(super) struct Panel {
    filter: String,
    search_open: bool,
    coordinate_open: [bool; 2],
    coordinates: [String; 2],
}

fn profile_name(profile: Profile) -> &'static str {
    match profile {
        Profile::Infantry => tr!(editing.infantry),
        Profile::Track => tr!(analysis.track),
        Profile::Wheel => tr!(analysis.wheel),
        Profile::Naval => tr!(analysis.naval),
        Profile::Amphibious => tr!(analysis.amphibious),
    }
}

fn reason_label(reason: Reason) -> &'static str {
    match reason {
        Reason::Open => tr!(analysis.reason_open),
        Reason::Outside => tr!(analysis.reason_outside),
        Reason::Water => tr!(analysis.reason_water),
        Reason::Land => tr!(analysis.reason_land),
        Reason::Terrain => tr!(analysis.reason_terrain),
        Reason::Tree => tr!(analysis.reason_tree),
        Reason::Building => tr!(analysis.reason_building),
        Reason::Wall => tr!(analysis.reason_wall),
        Reason::Overlay => tr!(analysis.reason_overlay),
        Reason::Conditional => tr!(analysis.reason_conditional),
        Reason::Unknown => tr!(analysis.reason_unknown),
        Reason::Slope => tr!(analysis.reason_slope),
        Reason::Bridge => tr!(analysis.reason_bridge),
        Reason::Corner => tr!(analysis.reason_corner),
        Reason::Tunnel => tr!(analysis.reason_tunnel),
    }
}

fn outcome_label(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Reached => tr!(analysis.reached),
        Outcome::BlockedStart => tr!(analysis.blocked_start),
        Outcome::BlockedGoal => tr!(analysis.blocked_goal),
        Outcome::MissingLayer => tr!(analysis.missing_layer),
        Outcome::Disconnected => tr!(analysis.disconnected),
        Outcome::Indeterminate => tr!(analysis.indeterminate),
    }
}

fn coordinates(at: Endpoint) -> String {
    let [x, y] = at.cell;
    let layer = if at.deck {
        tr!(analysis.upper)
    } else {
        tr!(analysis.lower)
    };
    format!("{x},{y} · {layer}")
}

fn parse_cell(text: &str) -> Option<[u16; 2]> {
    let (x, y) = text.trim().split_once([',', '，'])?;
    Some([x.trim().parse().ok()?, y.trim().parse().ok()?])
}

fn direct(start: Endpoint, goal: Endpoint) -> f64 {
    let [x, y] = start.cell;
    f64::from(x.abs_diff(goal.cell[0])).hypot(f64::from(y.abs_diff(goal.cell[1])))
}

fn length_text(length: Option<u64>) -> String {
    length.map_or_else(
        || tr!(analysis.no_length).to_owned(),
        |m| tr!(analysis.length, cells = format!("{:.1}", m as f64 / 1000.)),
    )
}

const ROW_HEIGHT: f32 = 25.;
const MUTED_LABEL: egui::Color32 = egui::Color32::from_gray(173);

fn field_width(ui: &egui::Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = [
        tr!(analysis.movement),
        tr!(analysis.unit),
        tr!(analysis.pick_layer),
        tr!(analysis.opacity_short),
    ]
    .into_iter()
    .map(|label| {
        ui.painter()
            .layout_no_wrap(label.to_owned(), font.clone(), MUTED_LABEL)
            .size()
            .x
    })
    .fold(0., f32::max);
    width.ceil() + 2.
}

// The interactive widget carries the accessible name for the whole field.
fn field_caption(ui: &mut egui::Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(field_width(ui), ROW_HEIGHT),
        egui::Sense::hover(),
    );
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        title,
        egui::TextStyle::Body.resolve(ui.style()),
        MUTED_LABEL,
    );
}

fn segments<T: Copy + Eq, const N: usize>(
    ui: &mut egui::Ui,
    selected: T,
    items: [(T, &'static str, &'static str); N],
) -> T {
    let mut value = selected;
    egui::Frame::new()
        .fill(theme::TAB_BAR)
        .inner_margin(2)
        .corner_radius(5)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                ui.spacing_mut().button_padding.x = 2.;
                let width = (ui.available_width() + 2.) / N as f32 - 2.;
                for (item, label, hint) in items {
                    if ui
                        .add_sized(
                            [width, ROW_HEIGHT - 2.],
                            theme::tab(label, selected == item).truncate(),
                        )
                        .on_hover_text(hint)
                        .clicked()
                    {
                        value = item;
                    }
                }
            });
        });
    value
}

fn legend(ui: &mut egui::Ui, reach: bool) -> egui::Response {
    // Keep each mark with its label and the two reachability states together.
    let items = [
        ("╱", tr!(analysis.legend_blocked), theme::ERROR),
        ("▲", tr!(analysis.legend_condition), theme::WARNING),
        (
            "?",
            tr!(analysis.legend_uncertain),
            egui::Color32::from_rgb(212, 165, 255),
        ),
        ("■", tr!(analysis.legend_reached), theme::MINT),
        ("◆", tr!(analysis.legend_disconnected), theme::MUTED),
    ];
    let items = &items[..if reach { 5 } else { 3 }];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().interact_size.y = 17.;
        ui.spacing_mut().item_spacing = egui::vec2(16., 2.);
        let labels: Vec<_> = items
            .iter()
            .map(|&(symbol, label, color)| {
                let mut job = egui::text::LayoutJob::default();
                job.append(
                    symbol,
                    0.,
                    egui::TextFormat::simple(egui::FontId::proportional(11.), color),
                );
                job.append(
                    label,
                    4.,
                    egui::TextFormat::simple(egui::FontId::proportional(11.), theme::TEXT),
                );
                ui.fonts_mut(|fonts| fonts.layout_job(job))
            })
            .collect();
        let width: f32 = labels.iter().map(|label| label.size().x).sum();
        let gap = ((ui.available_width() - width - 2.) / (labels.len() - 1) as f32).floor();
        let split = reach && gap < 7.;
        if !split {
            ui.spacing_mut().item_spacing.x = gap.clamp(5., 18.);
        }
        for (index, label) in labels.into_iter().enumerate() {
            if split && index == 3 {
                ui.end_row();
            }
            ui.add(egui::Label::new(label).extend());
        }
    })
    .response
}

impl Analysis {
    pub(in crate::map_view) fn measuring(&self) -> bool {
        self.picking && !self.sample_only
    }

    pub(in crate::map_view) fn measure_action(&self) -> &'static str {
        match (self.measuring(), self.goal.is_some()) {
            (false, false) => tr!(analysis.begin),
            (false, true) => tr!(analysis.adjust),
            (true, false) => tr!(analysis.resume),
            (true, true) => tr!(analysis.keep),
        }
    }

    pub(in crate::map_view) fn panel_header(&mut self, ui: &mut egui::Ui) {
        theme::action_frame().show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.spacing_mut().interact_size.y = 30.;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                if self.picking {
                    ui.strong(tr!(analysis.title));
                } else {
                    let arrow = if self.folded { "▸" } else { "▾" };
                    let text = format!("{arrow}  {}", tr!(analysis.title));
                    if ui
                        .add(egui::Button::new(egui::RichText::new(text).strong()).frame(false))
                        .accessible_name(tr!(analysis.title))
                        .on_hover_text(self.summary())
                        .clicked()
                    {
                        self.folded = !self.folded;
                    }
                }
                theme::right_to_left(ui, |ui| {
                    if theme::close_button(ui, tr!(analysis.close))
                        .on_hover_text(tr!(analysis.close))
                        .clicked()
                    {
                        *self = Self::default();
                    }
                    let (mode, color) = if self.sampling {
                        (tr!(analysis.sampling), theme::BLUE)
                    } else if self.picking {
                        (tr!(analysis.measure_mode), theme::ACCENT)
                    } else if self.goal.is_some() {
                        (tr!(analysis.pinned), theme::MINT)
                    } else {
                        return;
                    };
                    ui.add(
                        egui::Label::new(egui::RichText::new(mode).size(11.).color(color))
                            .truncate(),
                    )
                    .on_hover_text(self.summary());
                });
            });
        });
    }

    pub(in crate::map_view) fn panel(
        &mut self,
        ui: &mut egui::Ui,
        scene: &MapScene,
        editor: &Editor,
    ) {
        egui::Frame::new()
            .inner_margin(egui::Margin {
                right: 11,
                ..egui::Margin::symmetric(7, 5)
            })
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing = egui::vec2(6., 6.);
                ui.spacing_mut().button_padding.x = 4.;
                ui.spacing_mut().interact_size.y = ROW_HEIGHT;
                self.movement(ui, scene);
                if self.sampling {
                    self.pick_layer(ui);
                    if self.sample_missed {
                        ui.colored_label(theme::WARNING, tr!(analysis.no_unit));
                    } else {
                        ui.label(tr!(analysis.pick_unit_hint));
                    }
                    self.progress(ui);
                    return;
                }
                if self.picking || self.goal.is_some() {
                    self.layers(ui);
                }
                if self.layer != Layer::Off {
                    let key = legend(ui, self.layer == Layer::Reachable);
                    if !self.picking {
                        key.on_hover_text(tr!(analysis.view_hint));
                    }
                }
                if self.picking {
                    ui.separator();
                    self.endpoint_controls(ui, editor);
                }
                self.measure_button(ui);
                if !self.open {
                    return;
                }
                self.progress(ui);
                if self.goal.is_some() || self.measuring() {
                    self.results(ui);
                }
                self.display_options(ui);
            });
    }

    fn layers(&mut self, ui: &mut egui::Ui) {
        let next = segments(
            ui,
            self.layer,
            [
                (
                    Layer::Blocked,
                    tr!(analysis.layer_blocked),
                    tr!(analysis.layer_blocked),
                ),
                (
                    Layer::Reachable,
                    tr!(analysis.layer_reached),
                    tr!(analysis.layer_reached),
                ),
                (Layer::Off, tr!(analysis.layer_off), tr!(analysis.mask_hint)),
            ],
        );
        if next == Layer::Off && self.layer != Layer::Off {
            self.hidden_layer = self.layer;
        }
        self.layer = next;
    }

    fn pick_layer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let width = field_width(ui);
            ui.allocate_ui_with_layout(
                egui::vec2(width, ROW_HEIGHT + 4.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(width);
                    ui.colored_label(MUTED_LABEL, tr!(analysis.pick_layer));
                },
            );
            self.pick = segments(
                ui,
                self.pick,
                [
                    (Pick::Auto, tr!(common.auto), tr!(common.auto)),
                    (Pick::Ground, tr!(analysis.ground), tr!(analysis.lower)),
                    (Pick::Deck, tr!(analysis.upper), tr!(analysis.upper)),
                ],
            );
        });
    }

    fn endpoint_controls(&mut self, ui: &mut egui::Ui, editor: &Editor) {
        if let Some(prompt) = self.pick_prompt() {
            let prompt = match self.repicking {
                Some(true) => tr!(analysis.pick_start_again),
                Some(false) => tr!(analysis.pick_goal_again),
                None => prompt,
            };
            let start = self.repicking.unwrap_or(self.start.is_none());
            let color = if start { START_COLOR } else { GOAL_COLOR };
            ui.horizontal(|ui| {
                ui.colored_label(color, egui::RichText::new(prompt).strong())
                    .on_hover_text(if start {
                        tr!(analysis.pick_a_hint)
                    } else {
                        tr!(analysis.pick_hint)
                    });
                theme::right_to_left(ui, |ui| {
                    ui.add(
                        egui::Label::new(egui::RichText::new(tr!(analysis.back)).small().weak())
                            .truncate(),
                    );
                });
            });
        } else {
            ui.small(tr!(analysis.drag_hint));
        }
        self.point_row(ui, editor, true);
        ui.add_enabled_ui(self.start.is_some(), |ui| self.point_row(ui, editor, false));
        self.pick_layer(ui);
        if self.start.is_some() {
            ui.horizontal(|ui| {
                let width = if self.goal.is_some() {
                    (ui.available_width() - ui.spacing().item_spacing.x) * 0.5
                } else {
                    ui.available_width()
                };
                if self.goal.is_some()
                    && ui
                        .add_sized(
                            [width, 23.],
                            egui::Button::new(tr!(analysis.swap)).frame(false),
                        )
                        .clicked()
                {
                    self.swap();
                }
                if ui
                    .add_sized(
                        [width, 23.],
                        egui::Button::new(tr!(analysis.clear)).frame(false),
                    )
                    .clicked()
                {
                    self.clear();
                }
            });
        }
    }

    fn measure_button(&mut self, ui: &mut egui::Ui) {
        let pinned = !self.picking && self.goal.is_some();
        let action = self.measure_action();
        let primary = !self.picking || self.goal.is_some();
        let button = if primary {
            theme::primary(action)
        } else {
            egui::Button::new(action)
        };
        ui.horizontal(|ui| {
            let width = if pinned {
                ui.available_width() * 0.55
            } else {
                ui.available_width()
            };
            let response = ui
                .add_sized([width, 27.], button)
                .on_hover_text(format!("F9 · {action}"));
            if response.clicked() {
                self.toggle_measure();
                ui.ctx().request_repaint();
            }
            if pinned
                && ui
                    .add_sized(
                        [ui.available_width(), 27.],
                        egui::Button::new(tr!(analysis.clear)),
                    )
                    .clicked()
            {
                self.clear();
            }
        });
    }

    fn display_options(&mut self, ui: &mut egui::Ui) {
        if let Some(grid) = &self.grid {
            if grid.unit_id.is_none() {
                let warning = if self.options.unit.is_some() {
                    tr!(analysis.unavailable)
                } else {
                    tr!(analysis.generic_hint)
                };
                ui.colored_label(theme::WARNING, warning);
            }
            if grid.incomplete {
                ui.colored_label(
                    theme::WARNING,
                    egui::RichText::new(tr!(analysis.incomplete)).small(),
                );
            }
        }
        ui.visuals_mut().collapsing_header_frame = false;
        let details = egui::CollapsingHeader::new(tr!(analysis.details))
            .id_salt("analysis-display-v2")
            .default_open(false)
            .show_unindented(ui, |ui| {
                if !self.picking {
                    self.pick_layer(ui);
                }
                ui.horizontal(|ui| {
                    field_caption(ui, tr!(analysis.opacity_short));
                    let mut percent = (self.opacity * 100.).round() as u8;
                    ui.spacing_mut().slider_width = (ui.available_width() - 45.).max(34.);
                    if ui
                        .add(
                            egui::Slider::new(&mut percent, 10..=100)
                                .suffix("%")
                                .trailing_fill(true),
                        )
                        .accessible_name(tr!(analysis.opacity))
                        .changed()
                    {
                        self.opacity = f32::from(percent) / 100.;
                    }
                });
                if ui
                    .checkbox(&mut self.options.full_map, tr!(analysis.full_map))
                    .on_hover_text(tr!(analysis.full_hint))
                    .changed()
                {
                    self.invalidate();
                }
            });
        // A manually chosen layer still filters the overlay when the controls
        // are collapsed. Keep that restriction visible next to the disclosure.
        if details.fully_closed() && !self.picking && self.pick != Pick::Auto {
            let mut rect = details.header_response.rect;
            rect.set_left(rect.right() + ui.spacing().item_spacing.x);
            rect.set_right(ui.max_rect().right());
            let layer = if self.pick == Pick::Deck {
                tr!(analysis.upper)
            } else {
                tr!(analysis.lower)
            };
            ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            )
            .add(
                egui::Label::new(egui::RichText::new(layer).small().color(theme::ACCENT))
                    .truncate(),
            )
            .on_hover_text(tr!(analysis.pick_layer));
        }
        details
            .header_response
            .on_hover_text(tr!(analysis.static_hint));
        if self.options.full_map {
            ui.colored_label(
                theme::WARNING,
                egui::RichText::new(tr!(analysis.full_hint)).small(),
            );
        }
    }

    fn progress(&mut self, ui: &mut egui::Ui) {
        if let Some(err) = &self.error {
            ui.colored_label(theme::ERROR, err);
            if ui.button(tr!(analysis.retry)).clicked() {
                self.retry();
            }
        } else if self.busy {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(14.));
                ui.small(tr!(analysis.busy));
            });
        } else if self.grid.is_none() {
            ui.weak(tr!(analysis.waiting));
        }
    }

    fn results(&mut self, ui: &mut egui::Ui) {
        let (Some(grid), Some(a), Some(b), Some(route)) =
            (&self.grid, self.start, self.target(), &self.route)
        else {
            return;
        };
        if self.drag_handle.or(self.repicking) == Some(true) && self.hover.is_some() {
            return;
        }
        let dist = direct(a, b);
        let fixed = self.goal == Some(b);
        let mut locate = None;
        theme::action_frame()
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.;
                let color = match route.outcome {
                    Outcome::Reached => theme::MINT,
                    Outcome::Indeterminate => theme::WARNING,
                    _ => theme::ERROR,
                };
                ui.horizontal_wrapped(|ui| {
                    if !fixed {
                        theme::badge(ui, tr!(analysis.preview), theme::MUTED);
                    }
                    ui.colored_label(
                        color,
                        egui::RichText::new(outcome_label(route.outcome)).strong(),
                    );
                    if route.outcome == Outcome::Reached {
                        ui.strong(length_text(route.length));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.small(tr!(analysis.straight, cells = format!("{dist:.1}")));
                    if let Some(length) = route.length
                        && dist > 0.
                    {
                        ui.small(tr!(
                            analysis.ratio,
                            multiple = format!("{:.2}", length as f64 / 1000. / dist)
                        ));
                    }
                });
                if let Some((at, reason)) = self.barrier {
                    ui.small(tr!(analysis.check));
                    let [x, y] = at.cell;
                    let text = format!(
                        "{} · {x},{y} · {}",
                        tr!(analysis.locate),
                        reason_label(reason)
                    );
                    if ui
                        .link(text)
                        .on_hover_ui(|ui| {
                            ui.label(self.hover_text(at));
                        })
                        .clicked()
                    {
                        locate = Some(at);
                    }
                }
                if !self.picking {
                    ui.small(tr!(analysis.updated));
                }
            })
            .response
            .on_hover_text(tr!(analysis.static_hint));
        if locate.is_some() {
            self.focus = locate;
        }
        if route.outcome == Outcome::Reached
            && fixed
            && (!grid.tubes.is_empty() || route.points.iter().any(|p| p.deck))
        {
            egui::CollapsingHeader::new(tr!(analysis.path_legs))
                .id_salt("analysis-path-legs")
                .show_unindented(ui, |ui| {
                    let mut found = false;
                    for (ix, &at) in route.points.iter().enumerate() {
                        let [x, y] = at.cell;
                        let label = if at.deck && (ix == 0 || !route.points[ix - 1].deck) {
                            tr!(analysis.bridge_at, point = format!("{x},{y}"))
                        } else if grid
                            .tubes
                            .get(&at)
                            .is_some_and(|tube| route.points.get(ix + 1) == Some(&tube.exit))
                        {
                            tr!(analysis.tunnel_at, point = format!("{x},{y}"))
                        } else {
                            continue;
                        };
                        found = true;
                        if ui.link(label).clicked() {
                            self.focus = Some(at);
                        }
                    }
                    if !found {
                        ui.weak(tr!(analysis.no_legs));
                    }
                });
        }
    }

    pub(in crate::map_view) fn pointer_hint(&self, at: Endpoint) -> String {
        if let Some(start) = self.hover_handle {
            let point = if start {
                tr!(analysis.start)
            } else {
                tr!(analysis.goal)
            };
            return format!(
                "{} · {}",
                tr!(analysis.drag_handle, point = point),
                coordinates(at)
            );
        }
        self.hover_text(at)
    }

    /// Keep live measurements away from the target and the route beneath it.
    /// This is painted over the canvas, so it never captures clicks or wheel input.
    pub(in crate::map_view) fn paint_prompt(
        &self,
        painter: &egui::Painter,
        rect: egui::Rect,
        pointer: Option<egui::Pos2>,
    ) -> bool {
        if !self.picking || self.hover_handle.is_some() || self.drag_handle.is_some() {
            return false;
        }
        let (prompt, color) = if self.sampling {
            (tr!(analysis.sampling), theme::BLUE)
        } else if let Some(label) = self.pick_prompt() {
            (
                label,
                if self.repicking.unwrap_or(self.start.is_none()) {
                    START_COLOR
                } else {
                    GOAL_COLOR
                },
            )
        } else {
            return false;
        };
        let mut text = prompt.to_owned();
        if let Some(at) = self.hover {
            let [x, y] = at.cell;
            let layer = if at.deck {
                tr!(analysis.upper)
            } else {
                tr!(analysis.lower)
            };
            text.push_str(&format!("    {x},{y} · {layer}"));
            if !self.sampling
                && let Some(grid) = &self.grid
            {
                let detail = match (&self.route, self.repicking) {
                    (Some(route), None | Some(false)) if route.outcome == Outcome::Reached => {
                        length_text(route.length)
                    }
                    (Some(route), None | Some(false)) => outcome_label(route.outcome).to_owned(),
                    _ => grid
                        .node(at)
                        .map_or(tr!(analysis.missing_layer), |n| reason_label(n.reason))
                        .to_owned(),
                };
                text.push_str(&format!("    {detail}"));
            }
        } else if pointer.is_some() && self.pick == Pick::Deck {
            text.push_str(&format!("    {}", tr!(analysis.no_deck)));
        }
        let label =
            painter.layout_no_wrap(text, egui::FontId::proportional(13.), egui::Color32::WHITE);
        let size = label.size() + egui::vec2(34., 14.);
        if rect.width() < size.x + 12. || rect.height() < size.y * 3. {
            return false;
        }
        let offset = egui::vec2(0., 10. + size.y * 0.5);
        let mut bounds = egui::Rect::from_center_size(rect.center_top() + offset, size);
        if pointer.is_some_and(|p| bounds.expand(34.).contains(p)) {
            bounds = egui::Rect::from_center_size(rect.center_bottom() - offset, size);
        }
        painter.rect_filled(bounds, 5., egui::Color32::from_black_alpha(208));
        painter.circle_filled(bounds.left_center() + egui::vec2(12., 0.), 4., color);
        painter.galley(
            bounds.min + egui::vec2(22., 7.),
            label,
            egui::Color32::WHITE,
        );
        true
    }

    fn hover_text(&self, at: Endpoint) -> String {
        let Some(grid) = &self.grid else {
            return tr!(analysis.waiting).to_owned();
        };
        let Some(node) = grid.node(at) else {
            return format!("{} · {}", coordinates(at), tr!(analysis.missing_layer));
        };
        let mut lines = vec![
            format!(
                "{} · {}",
                coordinates(at),
                tr!(analysis.height, level = node.height)
            ),
            reason_label(node.reason).to_owned(),
        ];
        if let Some(source) = grid.sources.get(&at) {
            lines.push(tr!(common.source, source = source));
        }
        if node.reason == Reason::Open {
            entry_lines(grid, at, &mut lines);
        }
        if let Some(search) = &self.search {
            lines.push(tr!(
                analysis.from_start,
                outcome = outcome_label(search.status(grid, at))
            ));
        }
        lines.join("\n")
    }

    fn pick_prompt(&self) -> Option<&'static str> {
        if !self.picking || self.sampling {
            return None;
        }
        if self.repicking == Some(true) || self.start.is_none() {
            Some(tr!(analysis.pick_start))
        } else if self.repicking == Some(false) || self.goal.is_none() {
            Some(tr!(analysis.pick_goal))
        } else {
            None
        }
    }

    pub(in crate::map_view) fn summary(&self) -> String {
        let unit = self
            .grid
            .as_ref()
            .and_then(|g| g.unit_id.as_deref())
            .unwrap_or_else(|| profile_name(self.options.profile));
        let message = if self.error.is_some() {
            tr!(analysis.retry)
        } else if self.sampling {
            tr!(analysis.pick_unit_hint)
        } else if self.busy {
            tr!(analysis.busy)
        } else if self.grid.is_none() {
            tr!(analysis.waiting)
        } else if let Some(label) = self.pick_prompt() {
            label
        } else if let Some(route) = &self.route {
            if route.outcome == Outcome::Reached {
                return format!("{unit} · {}", length_text(route.length));
            }
            outcome_label(route.outcome)
        } else {
            tr!(analysis.passability)
        };
        format!("{unit} · {message}")
    }
}

/// A direction identifies the neighbour that the unit is coming *from*.
/// A bridge ramp may accept an approach from a different movement layer.
fn entry_lines(grid: &Grid, at: Endpoint, lines: &mut Vec<String>) {
    let labels = [
        tr!(terrain.north),
        tr!(terrain.northeast),
        tr!(terrain.east),
        tr!(terrain.southeast),
        tr!(terrain.south),
        tr!(terrain.southwest),
        tr!(terrain.west),
        tr!(terrain.northwest),
    ];
    let mut open = Vec::new();
    let mut uncertain = Vec::new();
    let mut blocked: Vec<(Reason, Vec<&str>)> = Vec::new();
    for ((dx, dy), label) in DIRECTION_DELTAS.into_iter().zip(labels) {
        let x = i32::from(at.cell[0]) + dx;
        let y = i32::from(at.cell[1]) + dy;
        let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) else {
            continue;
        };
        let decisions = [false, true].map(|deck| {
            let from = Endpoint { cell: [x, y], deck };
            grid.node(from).map(|_| edge(grid, from, at))
        });
        if decisions.contains(&Some(Reason::Open)) {
            open.push(label);
        } else if decisions
            .iter()
            .any(|r| matches!(r, Some(Reason::Unknown | Reason::Conditional)))
        {
            uncertain.push(label);
        } else {
            // If both layers block entry for different reasons, list both.
            for reason in decisions.into_iter().flatten() {
                if let Some((_, dirs)) = blocked.iter_mut().find(|(r, _)| *r == reason) {
                    if dirs.last() != Some(&label) {
                        dirs.push(label);
                    }
                } else {
                    blocked.push((reason, vec![label]));
                }
            }
        }
    }
    let dirs = if open.is_empty() {
        tr!(common.none).to_owned()
    } else {
        open.join(tr!(common.separator))
    };
    lines.push(tr!(analysis.ingress, dirs = dirs));
    if !uncertain.is_empty() {
        lines.push(tr!(
            analysis.unknown_ingress,
            dirs = uncertain.join(tr!(common.separator))
        ));
    }
    for (reason, dirs) in blocked {
        lines.push(tr!(
            analysis.blocked_from,
            dirs = dirs.join(tr!(common.separator)),
            reason = reason_label(reason)
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_toggles_preserve_unit_and_display_choices_without_stale_points() {
        let mut state = Analysis::default();
        state.toggle_layer();
        state.options.profile = Profile::Naval;
        state.options.unit = Some("DEST".into());
        state.opacity = 0.63;
        state.pick = Pick::Ground;
        state.toggle_layer();
        assert!(!state.open);
        state.toggle_measure();
        state.set_start(Endpoint {
            cell: [15, 23],
            deck: false,
        });
        state.toggle_measure();
        assert!(!state.open);
        state.toggle_layer();
        assert_eq!(state.options.profile, Profile::Naval);
        assert_eq!(state.options.unit.as_deref(), Some("DEST"));
        assert_eq!(state.opacity, 0.63);
        assert_eq!(state.pick, Pick::Ground);
        assert!(state.start.is_none() && state.goal.is_none());
        assert!(!state.picking);
    }

    #[test]
    fn repick_prompt_tracks_the_handle_without_replacing_the_route() {
        let mut state = Analysis::default();
        state.begin();
        assert_eq!(state.pick_prompt(), Some(tr!(analysis.pick_start)));
        let a = Endpoint {
            cell: [35, 35],
            deck: false,
        };
        let b = Endpoint {
            cell: [40, 35],
            deck: true,
        };
        state.set_start(a);
        assert_eq!(state.pick_prompt(), Some(tr!(analysis.pick_goal)));
        state.set_goal(b);
        assert_eq!(state.pick_prompt(), None);
        for (start, label) in [
            (true, tr!(analysis.pick_start)),
            (false, tr!(analysis.pick_goal)),
        ] {
            state.repick(start);
            assert_eq!(state.pick_prompt(), Some(label));
            state.pick_unit();
            assert_eq!(state.pick_prompt(), None);
            state.back();
            assert_eq!(state.pick_prompt(), Some(label));
            state.back();
            assert_eq!(state.pick_prompt(), None);
            assert_eq!((state.start, state.goal), (Some(a), Some(b)));
        }
    }

    #[test]
    fn reads_exact_cell_pairs_and_measures_logical_map_distance() {
        assert_eq!(parse_cell(" 42， 60 "), Some([42, 60]));
        assert_eq!(parse_cell("10,20,30"), None);
        assert_eq!(parse_cell("-1,10"), None);
        assert_eq!(parse_cell("1,65536"), None);
        let a = Endpoint {
            cell: [10, 10],
            deck: false,
        };
        let b = Endpoint {
            cell: [13, 14],
            deck: true,
        };
        assert_eq!(direct(a, b), 5.);
        assert_eq!(direct(a, Endpoint { deck: true, ..a }), 0.);
    }
}
