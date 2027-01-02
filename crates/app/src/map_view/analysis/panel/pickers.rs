use super::*;

impl Analysis {
    pub(super) fn movement(&mut self, ui: &mut egui::Ui, scene: &MapScene) {
        let before = self.options.clone();
        ui.add_enabled_ui(!self.sampling, |ui| {
            ui.horizontal(|ui| {
                field_caption(ui, tr!(analysis.movement));
                egui::ComboBox::from_id_salt("profile")
                    .width(ui.available_width())
                    .truncate()
                    .selected_text(profile_name(self.options.profile))
                    .show_ui(ui, |ui| {
                        for profile in [
                            Profile::Infantry,
                            Profile::Track,
                            Profile::Wheel,
                            Profile::Naval,
                            Profile::Amphibious,
                        ] {
                            if ui
                                .selectable_value(
                                    &mut self.options.profile,
                                    profile,
                                    profile_name(profile),
                                )
                                .changed()
                            {
                                self.options.unit = None;
                            }
                        }
                    })
                    .response
                    .accessible_name(tr!(analysis.movement));
            });
        });

        ui.horizontal(|ui| {
            field_caption(ui, tr!(analysis.unit));
            let label = if self.sampling {
                tr!(analysis.cancel_sample)
            } else {
                tr!(analysis.pick_unit)
            };
            if self.sampling {
                if ui
                    .add_sized([ui.available_width(), ROW_HEIGHT], egui::Button::new(label))
                    .clicked()
                {
                    self.finish_sample();
                }
                return;
            }
            let short = tr!(analysis.sample_short);
            let title = if ui.available_width() >= 184. {
                short
            } else {
                ""
            };
            let width = theme::icon_button_width(ui, title, 28.);
            let combo_width = (ui.available_width() - width - ui.spacing().item_spacing.x).max(26.);
            self.unit_picker(ui, scene, combo_width);
            let sample = ui
                .add_enabled_ui(self.grid.is_some(), |ui| {
                    theme::button_with_height(
                        ui,
                        theme::Icon::Pick,
                        title,
                        width,
                        ROW_HEIGHT,
                        false,
                    )
                })
                .inner;
            if sample
                .accessible_name(label)
                .on_hover_text(tr!(analysis.pick_unit_hint))
                .clicked()
            {
                self.pick_unit();
            }
        });
        if self.options != before {
            self.invalidate();
            ui.ctx().request_repaint();
        }
    }

    fn unit_picker(&mut self, ui: &mut egui::Ui, scene: &MapScene, width: f32) {
        let grid = self
            .grid
            .as_deref()
            .filter(|g| g.profile == self.options.profile);
        let current = self
            .options
            .unit
            .as_deref()
            .or_else(|| grid?.unit_id.as_deref());
        let selected = current.map_or_else(
            || {
                if grid.is_some() {
                    tr!(analysis.generic)
                } else if self.busy {
                    tr!(analysis.busy)
                } else {
                    tr!(analysis.unit)
                }
                .to_owned()
            },
            |id| scene.catalog.object_label(id).into_owned(),
        );
        let mut change = None;
        let popup = ui
            .add_enabled_ui(grid.is_some(), |ui| {
                egui::ComboBox::from_id_salt("unit")
                    .width(width)
                    .height(280.)
                    .truncate()
                    .selected_text(selected.as_str())
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        let Some(grid) = grid else { return };
                        ui.set_width(
                            ui.available_width()
                                .max(240.)
                                .min(ui.ctx().content_rect().width() - 32.),
                        );
                        let search = ui
                            .add_sized(
                                [ui.available_width(), 23.],
                                theme::search(&mut self.panel.filter, tr!(analysis.search_unit)),
                            )
                            .accessible_name(tr!(analysis.search_unit));
                        if !self.panel.search_open {
                            search.request_focus();
                        }
                        let query = self.panel.filter.trim();
                        let mut matched = false;
                        for unit in grid.units.iter().filter(|u| {
                            if query.is_empty() {
                                u.profile == self.options.profile
                            } else {
                                scene.catalog.object_matches(&u.id, query)
                            }
                        }) {
                            let name = scene.catalog.object_label(&unit.id);
                            let label = if unit.profile == self.options.profile {
                                name.into_owned()
                            } else {
                                format!("{name} · {}", profile_name(unit.profile))
                            };
                            let submit = !matched
                                && !query.is_empty()
                                && search.lost_focus()
                                && ui.input(|i| i.key_pressed(egui::Key::Enter));
                            matched = true;
                            if ui
                                .add_sized(
                                    [ui.available_width(), 22.],
                                    theme::catalog_row(label.as_str(), current == Some(&unit.id)),
                                )
                                .on_hover_text(label.as_str())
                                .clicked()
                                || submit
                            {
                                change = Some(unit.clone());
                                ui.close();
                                break;
                            }
                        }
                        if !matched {
                            ui.weak(tr!(common.no_matching_resources));
                        }
                    })
            })
            .inner;
        popup
            .response
            .accessible_name(tr!(analysis.unit))
            .on_hover_text(selected.as_str());
        self.panel.search_open = popup.inner.is_some() && change.is_none();
        if !self.panel.search_open {
            self.panel.filter.clear();
        }
        if let Some(unit) = change {
            self.options.profile = unit.profile;
            self.options.unit = Some(unit.id);
        }
    }

    pub(super) fn point_row(&mut self, ui: &mut egui::Ui, editor: &Editor, start: bool) {
        let (point, label, at, color) = if start {
            ("A", tr!(analysis.start), self.start, START_COLOR)
        } else {
            ("B", tr!(analysis.goal), self.goal, GOAL_COLOR)
        };
        let active = self.repicking.unwrap_or(self.start.is_none()) == start
            && (self.goal.is_none() || self.repicking.is_some());
        let text = at.map_or_else(
            || tr!(analysis.from_list).to_owned(),
            |at| {
                let [x, y] = at.cell;
                if at.deck {
                    format!("{x},{y} · {}", tr!(analysis.upper))
                } else {
                    format!("{x},{y}")
                }
            },
        );
        ui.push_id(("analysis-endpoint", point), |ui| {
            ui.horizontal(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(egui::Vec2::splat(20.), egui::Sense::hover());
                let p = ui.painter();
                let filled = active || at.is_some();
                p.circle(
                    rect.center(),
                    9.,
                    if filled { color } else { theme::TAB_BAR },
                    egui::Stroke::new(1., color),
                );
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    point,
                    egui::FontId::proportional(12.),
                    if filled { theme::BACKGROUND } else { color },
                );
                let gap = ui.spacing().item_spacing.x;
                let width = if at.is_some() {
                    ui.available_width() - 74. - 2. * gap
                } else {
                    ui.available_width()
                };
                let mut change = None;
                let popup = egui::ComboBox::from_id_salt("point")
                    .width(width.max(32.))
                    .height(290.)
                    .selected_text(text.as_str())
                    .truncate()
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show_ui(ui, |ui| {
                        ui.set_width(216_f32.min(ui.ctx().content_rect().width() - 32.));
                        change = self.point_picker(ui, editor, start, point);
                        if change.is_some() {
                            ui.close();
                        }
                    });
                let hint = at.map_or_else(|| text.clone(), coordinates);
                popup
                    .response
                    .accessible_name(label)
                    .on_hover_text(format!("{label} · {hint}"));
                let index = usize::from(!start);
                self.panel.coordinate_open[index] = popup.inner.is_some() && change.is_none();
                if !self.panel.coordinate_open[index] {
                    self.panel.coordinates[index].clear();
                }
                if let Some(endpoint) = change {
                    if start {
                        self.set_start(endpoint)
                    } else {
                        self.set_goal(endpoint)
                    }
                    ui.ctx().request_repaint();
                }
                if at.is_some() {
                    let replacing = self.repicking == Some(start);
                    let title = if replacing {
                        tr!(analysis.cancel_repick)
                    } else {
                        tr!(analysis.repick)
                    };
                    if ui
                        .add_sized(
                            [46., 23.],
                            egui::Button::selectable(replacing, title).truncate(),
                        )
                        .on_hover_text(title)
                        .clicked()
                    {
                        self.repick(start);
                    }
                    let icon = egui::Atom::paint(egui::Vec2::splat(16.), |ui, args| {
                        let p = ui.painter();
                        let c = args.rect.center();
                        let stroke = egui::Stroke::new(1.3, theme::ICON);
                        p.circle_stroke(c, 5., stroke);
                        p.circle_filled(c, 1.6, theme::ICON);
                        for axis in [egui::Vec2::X, egui::Vec2::Y] {
                            for sign in [-1., 1.] {
                                p.line_segment(
                                    [c + axis * (4. * sign), c + axis * (7. * sign)],
                                    stroke,
                                );
                            }
                        }
                    });
                    if ui
                        .add_sized([28., 23.], egui::Button::new(icon))
                        .accessible_name(format!("{} {point}", tr!(analysis.locate)))
                        .on_hover_text(format!("{} · {label}", tr!(analysis.locate)))
                        .clicked()
                    {
                        self.focus = at;
                    }
                }
            });
        });
    }

    fn point_picker(
        &mut self,
        ui: &mut egui::Ui,
        editor: &Editor,
        start: bool,
        point: &str,
    ) -> Option<Endpoint> {
        let doc = editor.document()?;
        let Some(grid) = self.grid.as_ref() else {
            ui.weak(if self.busy {
                tr!(analysis.busy)
            } else {
                tr!(analysis.waiting)
            });
            return None;
        };
        let endpoint = |cell, high: Option<bool>| Endpoint {
            cell,
            deck: match self.pick {
                Pick::Ground => false,
                Pick::Deck => true,
                Pick::Auto => {
                    high.unwrap_or_else(|| grid.node(Endpoint { cell, deck: true }).is_some())
                }
            },
        };
        let valid_layer = |at: Endpoint| !at.deck || grid.node(at).is_some();
        let input = &mut self.panel.coordinates[usize::from(!start)];
        let mut submit = false;
        ui.horizontal(|ui| {
            let edit = ui
                .add(
                    egui::TextEdit::singleline(input)
                        .hint_text("X,Y")
                        .desired_width(122.)
                        .char_limit(16),
                )
                .accessible_name("X,Y");
            if !self.panel.coordinate_open[usize::from(!start)] {
                edit.request_focus();
            }
            submit = (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                || ui.button(tr!(analysis.set, point = point)).clicked();
        });
        let valid = parse_cell(input).filter(|&cell| doc.contains_cell(cell));
        if let Some(cell) = valid {
            let at = endpoint(cell, None);
            if !valid_layer(at) {
                ui.colored_label(theme::WARNING, tr!(analysis.no_deck));
            } else if submit {
                return Some(at);
            }
        } else if !input.trim().is_empty() {
            ui.colored_label(theme::WARNING, tr!(analysis.invalid));
        }
        if let Some(record) = editor.selected.and_then(|id| editor.records().get(&id))
            && let Some(cell) = record.cell().filter(|&cell| doc.contains_cell(cell))
        {
            let layer = matches!(record.section.as_str(), "Units" | "Infantry")
                .then(|| ra2_map_scene::visual::object_on_bridge(record));
            let at = endpoint(cell, layer);
            if ui
                .add_enabled(valid_layer(at), egui::Button::new(tr!(analysis.current)))
                .on_disabled_hover_text(tr!(analysis.no_deck))
                .clicked()
            {
                return Some(at);
            }
        }
        ui.separator();
        ui.weak(tr!(common.waypoints));
        // Use the editor's start classification. A high mission waypoint is
        // not a player start just because it follows another waypoint.
        let mut points = BTreeMap::new();
        for marker in editor.marker_geometry().iter().filter(|m| m.waypoint) {
            let Some(index) = editor
                .records()
                .get(&marker.id)
                .and_then(|r| r.key.parse::<u32>().ok())
            else {
                continue;
            };
            let (cell, _) = points
                .entry(index)
                .or_insert((Some(marker.cell), marker.player_start));
            if *cell != Some(marker.cell) {
                *cell = None;
            }
        }
        if points.is_empty() {
            ui.weak(tr!(common.none));
        }
        for (index, (cell, player)) in points {
            let Some(cell) = cell else {
                ui.colored_label(theme::WARNING, tr!(analysis.conflict, index = index));
                continue;
            };
            let title = if player {
                tr!(analysis.player, number = index)
            } else {
                tr!(common.waypoint_number, start = index)
            };
            let text = format!("{title} · {},{}", cell[0], cell[1]);
            let at = endpoint(cell, None);
            if ui
                .add_enabled(
                    doc.contains_cell(cell) && valid_layer(at),
                    theme::catalog_row(text, false),
                )
                .on_disabled_hover_text(if valid_layer(at) {
                    tr!(analysis.invalid)
                } else {
                    tr!(analysis.no_deck)
                })
                .clicked()
            {
                return Some(at);
            }
        }
        None
    }
}
