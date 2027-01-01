use super::*;

fn title(event: bool, row: &[String]) -> String {
    let opcode = row[0].parse().unwrap_or(-1);
    let name = if opcode == 0 {
        tr!(triggers.classic_empty)
    } else {
        schema::opcode(event, opcode).map_or(tr!(common.raw_id), |s| crate::i18n::text(s.name))
    };
    format!("{} {name}", row[0])
}

fn blank(event: bool) -> Vec<String> {
    if event {
        vec!["0".into(); 3]
    } else {
        mission::action(0, "0")
    }
}

fn move_button(ui: &mut Ui, r: Rect, up: bool, enabled: bool) -> egui::Response {
    at(ui, r, |ui| {
        if !enabled {
            ui.disable();
        }
        let response = ui.add_sized(r.size(), egui::Button::new(()));
        // Center the triangle itself, independent of the font's baseline.
        let color = ui.style().interact(&response).fg_stroke.color;
        ui.painter().add(egui::Shape::rotated_triangle(
            Rect::from_center_size(response.rect.center(), vec2(9., 6.)),
            if up { std::f32::consts::PI } else { 0. },
            color,
        ));
        response.accessible_name(if up { "▲" } else { "▼" })
    })
}

pub(super) fn instructions(
    ui: &mut Ui,
    g: Grid,
    event: bool,
    value: &mut String,
    state: &mut logic::LogicState,
    doc: &MapDocument,
    scene: &MapScene,
) -> Option<Command> {
    // On short windows shrink the lists first, keeping the controls full sized.
    // Reserve two complete parameter rows before starting the action group.
    let event_height = (114. - (363. - g.height) * 0.4).max(91.);
    let action_y = 100. + event_height;
    let (y, h, heading, kind, list) = if event {
        (
            92.,
            event_height,
            tr!(triggers.classic_events),
            tr!(triggers.classic_event_type),
            tr!(triggers.classic_event_list),
        )
    } else {
        (
            action_y,
            g.height - action_y - 5.,
            tr!(triggers.classic_actions),
            tr!(triggers.classic_action_type),
            tr!(triggers.classic_action_list),
        )
    };
    g.caption(ui, y + 12., kind);
    let mut rows = match mission::decode_list(value, event) {
        Ok(rows) => rows,
        Err(_) if value.trim().is_empty() => Vec::new(),
        Err(error) => {
            g.group(ui, y, heading, |_| {});
            at(ui, g.rect(69., y + 12., 360., 14.), |ui| {
                ui.label(error.to_string());
            });
            at(ui, g.rect(13., y + 30., 416., h - 35.), |ui| {
                ui.add_sized(ui.available_size(), egui::TextEdit::multiline(value))
                    .accessible_name(tr!(common.raw_text_including_count));
            });
            return None;
        }
    };
    let slot = usize::from(!event);
    let selected = &mut state.selected[slot];
    *selected = (*selected).min(rows.len().saturating_sub(1));
    let checked = &mut state.checked[slot];
    checked.retain(|&i| i < rows.len());
    let indices = logic::selected_indices(checked, *selected, rows.len());
    let active = !rows.is_empty();
    let before = rows.clone();
    let mut command = None;
    let mut focus = false;
    let mut moved = None;

    let text = rows
        .get(*selected)
        .map(|r| title(event, r))
        .unwrap_or_default();
    let mut types: Vec<_> = schema::opcodes(event).collect();
    types.sort_by_key(|spec| spec.id);
    let choices = std::iter::once((0, format!("0 {}", tr!(triggers.classic_empty)))).chain(
        types
            .into_iter()
            .map(|s| (s.id, format!("{} {}", s.id, crate::i18n::text(s.name)))),
    );
    if let Some(code) = combo(ui, g.field(y + 12.), kind, &text, choices, true) {
        let row = schema::row(event, code).unwrap_or_else(|| blank(event));
        if !active {
            rows.push(row);
        } else if rows[*selected][0].parse::<i32>().ok() != Some(code) {
            rows[*selected] = row;
        }
    }
    if button(
        ui,
        g.column(y + 12., 0, 3),
        tr!(triggers.classic_add),
        rows.len() < 40,
    )
    .clicked()
    {
        rows.push(blank(event));
        *selected = rows.len() - 1;
        focus = true;
    }
    if button(
        ui,
        g.column(y + 12., 1, 3),
        tr!(common.copy),
        active && rows.len() + indices.len() <= 40,
    )
    .clicked()
    {
        let copies: Vec<_> = indices.iter().map(|&i| rows[i].clone()).collect();
        *selected = rows.len();
        rows.extend(copies);
        focus = true;
    }
    if button(ui, g.column(y + 12., 2, 3), tr!(common.delete), active).clicked() {
        for &i in indices.iter().rev() {
            rows.remove(i);
        }
        *selected = (*selected).min(rows.len().saturating_sub(1));
        focus = true;
    }
    // Keep enough room for the list title and three full-sized buttons on narrow windows.
    let top = y + 28.;
    let list_width = 110_f32.max(158. / g.dx);
    let param_x = 13. + list_width + 4.;
    let param_width = 277. - param_x;
    let gap = 3. / g.dx;
    let arrow = 15_f32.max(CONTROL_HEIGHT / g.dx);
    let split_width = 29_f32.max(36. / g.dx);
    let down_x = 13. + list_width - arrow;
    let up_x = down_x - gap - arrow;
    let split_x = up_x - gap - split_width;
    g.label(ui, 13., top, split_x - gap - 13., list);
    if !event {
        if button(
            ui,
            g.rect(split_x, top, split_width, 14.),
            tr!(triggers.classic_split),
            active,
        )
        .on_hover_text(tr!(triggers.classic_split_action))
        .clicked()
        {
            command = Some(Command::Split(indices.clone()));
        }
        let up = move_button(
            ui,
            g.rect(up_x, top, arrow, 14.),
            true,
            indices.first().is_some_and(|&i| i > 0),
        )
        .on_hover_text(tr!(common.move_up))
        .clicked();
        let down = move_button(
            ui,
            g.rect(down_x, top, arrow, 14.),
            false,
            indices.last().is_some_and(|&i| i + 1 < rows.len()),
        )
        .on_hover_text(tr!(common.move_down))
        .clicked();
        if up || down {
            let delta = if up { -1 } else { 1 };
            let mut order = indices;
            if down {
                order.reverse();
            }
            for &i in &order {
                rows.swap(i, i.saturating_add_signed(delta));
            }
            *selected = (*selected).saturating_add_signed(delta).min(rows.len() - 1);
            *checked = order
                .into_iter()
                .map(|i| i.saturating_add_signed(delta))
                .collect();
            moved = if up { checked.first() } else { checked.last() }.copied();
        }
    }
    if focus {
        checked.clear();
    }
    let parameters = rows
        .get(*selected)
        .and_then(|row| schema::opcode(event, row[0].parse().ok()?))
        .map_or(0, |spec| spec.parameters.len());
    let bottom = (y + h - 5.).max(top + parameters.max(2) as f32 * 32. - 2.);
    if bottom > g.height {
        ui.expand_to_include_rect(g.rect(6., y, 433., bottom - y + 5.));
    }
    g.group(ui, y, heading, |_| {});
    pane(
        ui,
        g.rect(13., top + 16., list_width, bottom - top - 16.),
        "list",
        |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            for (i, row) in rows.iter().enumerate() {
                let name = format!("[{i}] {}", title(event, row));
                let on = if checked.is_empty() {
                    i == *selected
                } else {
                    checked.contains(&i)
                };
                let res = ui
                    .add_sized(
                        [ui.available_width(), CONTROL_HEIGHT],
                        ui_theme::catalog_row(&name, on),
                    )
                    .accessible_name(&name)
                    .on_hover_text(&name);
                if res.clicked() {
                    let modifiers = ui.input(|i| i.modifiers);
                    if modifiers.shift {
                        *checked = ((*selected).min(i)..=(*selected).max(i)).collect();
                    } else if modifiers.command || modifiers.ctrl {
                        if checked.is_empty() {
                            checked.insert(*selected);
                        }
                        if !checked.insert(i) {
                            checked.remove(&i);
                        }
                    } else {
                        checked.clear();
                    }
                    *selected = if checked.is_empty() || checked.contains(&i) {
                        i
                    } else {
                        *checked.first().unwrap()
                    };
                }
                if (focus && i == *selected) || moved == Some(i) {
                    res.scroll_to_me(None);
                }
            }
        },
    );
    let mut hint = String::new();
    if let Some(row) = rows.get_mut(*selected) {
        let code = row[0].parse::<i32>().unwrap_or(-1);
        if let Some(spec) = schema::opcode(event, code) {
            hint = crate::i18n::text(spec.hint).to_string();
            if row[1].parse::<i32>().ok() == Some(spec.parameter_type) {
                for (i, param) in spec.parameters.iter().enumerate() {
                    let Some(token) = row.get_mut(param.index) else {
                        continue;
                    };
                    let yy = top + 32. * i as f32;
                    let label = crate::i18n::text(param.label);
                    let pick = forms::Pick {
                        key: if event { "Events" } else { "Actions" }.into(),
                        row: Some(*selected),
                        index: param.index,
                        kind: param.kind,
                    };
                    let target = match param.kind {
                        P::Reference(kind) if !token.is_empty() && token != "<none>" => Some((
                            tr!(common.open_referenced_definition),
                            Command::Open(kind, token.clone()),
                        )),
                        P::Waypoint { letters } => Some((
                            tr!(triggers.locate_waypoint),
                            schema::waypoint_index(token, letters)
                                .map_or(Command::Pick(pick), Command::Locate),
                        )),
                        P::Type(_) | P::Cell128 => {
                            Some((tr!(mission.pick_map), Command::Pick(pick)))
                        }
                        _ => None,
                    };
                    g.label(
                        ui,
                        param_x,
                        yy,
                        if target.is_some() {
                            param_width - arrow - gap
                        } else {
                            param_width
                        },
                        label,
                    );
                    if let Some((help, action)) = target
                        && button(ui, g.rect(277. - arrow, yy, arrow, 14.), "→", true)
                            .on_hover_text(help)
                            .clicked()
                    {
                        command = Some(action);
                    }
                    let choices = choices::get(ui.ctx(), param.kind, doc, scene);
                    let key = match param.kind {
                        P::Csf => "Csf",
                        P::Eva => "Eva",
                        P::Sound => "Sound",
                        P::Theme => "Theme",
                        _ => "",
                    };
                    let options = scene
                        .mission_resources
                        .choices
                        .get(key)
                        .map_or(choices.as_slice(), Vec::as_slice);
                    editable(
                        ui,
                        g.rect(param_x, yy + 16., param_width, 14.),
                        label,
                        token,
                        options,
                    );
                    if let Some(error) = schema::parameter_error(doc, param.kind, token) {
                        hint.push_str(&format!("\n\n{label}  {error}"));
                    }
                }
            } else {
                hint = tr!(mission.parameter_type_differs_verified_schema).into();
                if g.button(
                    ui,
                    param_x,
                    top + 16.,
                    param_width,
                    tr!(common.reset_standard_parameters),
                    true,
                ) {
                    *row = schema::row(event, code).unwrap();
                }
            }
        } else if code != 0 {
            hint = tr!(mission.unknown_extension_instruction_all_original).into();
        }
    }
    pane(ui, g.rect(283., top, 151., bottom - top), "hint", |ui| {
        ui.add(egui::Label::new(hint).wrap().selectable(true));
    });
    if rows != before {
        *value = mission::encode_list(&rows);
    }
    command
}

fn pane(ui: &mut Ui, r: Rect, key: &str, draw: impl FnOnce(&mut Ui)) {
    ui.painter().rect_filled(r, 4., ui_theme::INPUT);
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(key)
            .max_rect(r.shrink(5.))
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(r.shrink(1.)));
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(&mut child, draw);
}

/// Move whole 8-field records, preserving legacy bytes and extension operands.
pub(super) fn split(doc: &mut MapDocument, id: &str, indices: &[usize]) -> anyhow::Result<String> {
    doc.atomic(|doc| {
        let header = doc.ini_value("Triggers", id).unwrap_or_default();
        let fields: Vec<_> = header.split(|&b| b == b',').collect();
        anyhow::ensure!(
            fields.len() >= 8,
            tr!(triggers.incomplete_trigger_header_edit_raw_data)
        );
        let raw = doc.ini_value("Actions", id).unwrap_or_default();
        let count = mission::decode_list(&String::from_utf8_lossy(&raw), false)?.len();
        anyhow::ensure!(
            !indices.is_empty() && indices.iter().all(|&i| i < count),
            tr!(mission.invalid_list_count)
        );
        let repeat = authoring::tags(doc, id)
            .first()
            .map(|tag| doc.ini_text("Tags", tag))
            .unwrap_or_default();
        let mode = repeat
            .split(',')
            .next()
            .filter(|s| matches!(*s, "0" | "1" | "2"))
            .unwrap_or("0");
        anyhow::ensure!(
            mode != "2" || indices.len() < 40,
            tr!(triggers.classic_limit)
        );
        let new = authoring::create(doc, Template::Empty)?;
        let name = [fields[2], b" #Split"].concat();
        let header = [
            fields[0], b"<none>", &name, b"1", fields[4], fields[5], fields[6], b"0",
        ]
        .join(&b',');
        doc.set_ini("Triggers", &new, Some(header))?;
        doc.set_ini("Events", &new, Some(b"1,13,0,0".to_vec()))?;
        let tag = authoring::ensure_tag(doc, &new)?;
        doc.set_ini(
            "Tags",
            &tag,
            Some([mode.as_bytes(), &name, new.as_bytes()].join(&b',')),
        )?;
        let mut original = Vec::new();
        let mut moved = Vec::new();
        let tokens: Vec<_> = raw.split(|&b| b == b',').skip(1).collect();
        for (i, row) in tokens.as_chunks::<8>().0.iter().enumerate() {
            if indices.contains(&i) {
                if moved.is_empty() {
                    original.push(mission::action(53, &new).join(",").into_bytes());
                }
                moved.push(row.join(&b','));
            } else {
                original.push(row.join(&b','));
            }
        }
        if mode == "2" {
            moved.push(mission::action(54, &new).join(",").into_bytes());
        }
        for (target, mut rows) in [(id, original), (new.as_str(), moved)] {
            rows.insert(0, rows.len().to_string().into_bytes());
            doc.set_ini("Actions", target, Some(rows.join(&b',')))?;
        }
        Ok(new)
    })
}
