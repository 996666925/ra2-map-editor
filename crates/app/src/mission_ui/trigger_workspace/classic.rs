//! The classic layout uses FA2sp's three groups and column proportions inside
//! the same mission window and theme as the regular trigger workspace.
use super::*;
use crate::ui_theme;
use egui::{Rect, Ui, vec2};
use mission::schema::{self, ParameterKind as P};
use std::collections::BTreeSet;

mod instructions;
use instructions::instructions;

#[derive(Default)]
pub(super) struct State {
    extra: Option<Box<MissionUi>>,
    references: bool,
}

const DY: f32 = CONTROL_HEIGHT / 14.;
const HEIGHT: f32 = 363. * DY;

#[derive(Clone, Copy)]
struct Grid {
    origin: egui::Pos2,
    dx: f32,
    height: f32,
    field_x: f32,
    buttons_x: f32,
}

impl Grid {
    fn rect(self, x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(
            self.origin + vec2(x * self.dx, y * DY),
            vec2(w * self.dx, h * DY),
        )
    }

    fn field(self, y: f32) -> Rect {
        self.rect(self.field_x, y, self.buttons_x - 5. - self.field_x, 14.)
    }

    fn caption(self, ui: &mut Ui, y: f32, text: &str) {
        self.label(ui, 13., y, self.field_x - 16., text);
    }

    fn column(self, y: f32, index: usize, count: usize) -> Rect {
        let stride = (434. - self.buttons_x + 3.) / count as f32;
        self.rect(self.buttons_x + index as f32 * stride, y, stride - 3., 14.)
    }

    fn group(self, ui: &mut Ui, y: f32, text: &str, trailing: impl FnOnce(&mut Ui)) {
        let r = self.rect(0., y - 4., 445., 13.5);
        let mut header = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ui_theme::section_with(&mut header, text, trailing);
    }

    fn label(self, ui: &mut Ui, x: f32, y: f32, w: f32, text: &str) {
        at(ui, self.rect(x, y, w, 14.), |ui| {
            ui.add(egui::Label::new(text).truncate())
                .on_hover_text(text);
        });
    }

    fn button(self, ui: &mut Ui, x: f32, y: f32, w: f32, text: &str, enabled: bool) -> bool {
        button(ui, self.rect(x, y, w, 14.), text, enabled).clicked()
    }
}

fn text_width(ui: &Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::TextStyle::Body.resolve(ui.style()),
            ui_theme::TEXT,
        )
        .size()
        .x
}

fn at<T>(ui: &mut Ui, r: Rect, draw: impl FnOnce(&mut Ui) -> T) -> T {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(r)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(r.expand(1.)));
    draw(&mut child)
}

fn button(ui: &mut Ui, r: Rect, text: &str, enabled: bool) -> egui::Response {
    at(ui, r, |ui| {
        if !enabled {
            ui.disable();
        }
        ui.add_sized(r.size(), egui::Button::new(text).truncate())
    })
}

enum Command {
    Select(String),
    New,
    Copy,
    Delete,
    Place,
    Extra,
    Split(Vec<usize>),
    Open(Kind, String),
    Pick(forms::Pick),
    Locate(u32),
    Tag,
}

impl MissionUi {
    pub(in crate::mission_ui) fn classic_button(&mut self, ui: &mut Ui) {
        if self.kind != Kind::Trigger {
            return;
        }
        let label = if self.classic_layout {
            tr!(triggers.modern_layout)
        } else {
            tr!(triggers.classic_layout)
        };
        if ui.button(label).clicked() {
            self.classic_layout = !self.classic_layout;
            if !self.classic_layout {
                self.trigger.classic.extra = None;
            }
        }
    }

    pub(in crate::mission_ui) fn extra_draft(&self) -> bool {
        self.trigger
            .classic
            .extra
            .as_ref()
            .is_some_and(|form| form.dirty())
    }

    pub(in crate::mission_ui) fn finish_extra(
        &mut self,
        ctx: &egui::Context,
        editor: &mut Editor,
        scene: &MapScene,
        save: bool,
    ) {
        if let Some(extra) = &mut self.trigger.classic.extra {
            extra.finish_edit_inner(ctx, editor, scene, save);
        }
    }

    pub(in crate::mission_ui) fn show_classic(
        &mut self,
        ui: &mut Ui,
        editor: &mut Editor,
        scene: &MapScene,
    ) -> Option<Cell> {
        let mut jump = None;
        if let Some(cmd) = self.classic_panel(ui, editor, scene, false) {
            jump = self.classic_command(editor, scene, cmd);
        }
        let ctx = ui.ctx();
        if let Some(mut extra) = self.trigger.classic.extra.take() {
            if !extra.dirty() && extra.state != editor.document().unwrap().state_id {
                extra.load(editor);
            }
            let mut open = true;
            let mut cmd = None;
            ui_theme::window(
                ctx,
                tr!(triggers.classic_editor),
                "classic-trigger-extra",
                vec2(820., HEIGHT + 44.),
            )
            .open(&mut open)
            .resizable(true)
            .show(ctx, |ui| {
                control_spacing(ui);
                if self.dirty() || self.picking() {
                    ui.disable();
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(extra.can_go_back(), egui::Button::new(tr!(mission.go_back)))
                        .clicked()
                    {
                        extra.back(editor, scene);
                    }
                    mission_status(ui, &extra.message);
                });
                cmd = extra.classic_panel(ui, editor, scene, true);
            });
            match cmd {
                // Only the main form owns canvas tools and non-trigger navigation.
                Some(Command::Open(kind, id)) if kind != Kind::Trigger => {
                    self.open_parameter_definition(editor, scene, kind, id)
                }
                Some(action @ (Command::Place | Command::Pick(_))) => {
                    if extra.settle_trigger(editor, scene) {
                        self.navigate(editor, Kind::Trigger, extra.selected.clone());
                        self.trigger.logic.selected = extra.trigger.logic.selected;
                        self.classic_command(editor, scene, action);
                    }
                }
                Some(cmd) => jump = extra.classic_command(editor, scene, cmd).or(jump),
                None => {}
            }
            extra.finish_edit(ctx, editor, scene);
            if open || !extra.settle_trigger(editor, scene) {
                self.trigger.classic.extra = Some(extra);
            }
        }
        jump
    }

    fn classic_panel(
        &mut self,
        ui: &mut Ui,
        editor: &Editor,
        scene: &MapScene,
        extra: bool,
    ) -> Option<Command> {
        // Undo or deletion in the other window can remove the selected trigger.
        if !self.dirty()
            && self.original.get("Triggers").is_none_or(Vec::is_empty)
            && let Some(id) = mission::ids(editor.document().unwrap(), Kind::Trigger)
                .into_iter()
                .next()
        {
            self.selected = id;
            self.load(editor);
        }
        let mut cmd = None;
        let blocked = !ui.is_enabled();
        egui::ScrollArea::both()
            .id_salt("dialog-scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = ui.available_width().max(482.);
                let height = (ui.available_height() / DY).clamp(282., 363.);
                ui.set_min_size(vec2(width, height * DY));
                if width < 680. {
                    ui.spacing_mut().button_padding.x = 2.;
                    ui.spacing_mut().icon_spacing = 2.;
                }
                // Longer translated captions borrow space from the middle field.
                let dx = width / 445.;
                let caption = text_width(ui, tr!(triggers.classic_attached))
                    .max(text_width(ui, tr!(triggers.classic_current)));
                let button_width = text_width(ui, tr!(triggers.classic_references))
                    .max(text_width(ui, tr!(triggers.classic_place)))
                    + 2. * ui.spacing().button_padding.x
                    + 2.;
                let grid = Grid {
                    origin: ui.next_widget_position(),
                    dx,
                    height,
                    field_x: 69_f32.max(16. + caption / dx),
                    buttons_x: 308_f32.min(431. - 2. * button_width / dx),
                };
                let doc = editor.document().unwrap();
                ui.push_id(("classic", self.document, self.selected.clone()), |ui| {
                    let active = self.classic_header(ui, grid, editor, scene, extra, &mut cmd);
                    for event in [true, false] {
                        ui.push_id(event, |ui| {
                            let key = if event { "Events" } else { "Actions" };
                            let mut empty = String::new();
                            let value = if active {
                                self.draft.entry(key.into()).or_default()
                            } else {
                                &mut empty
                            };
                            if let Some(action) = instructions(
                                ui,
                                grid,
                                event,
                                value,
                                &mut self.trigger.logic,
                                doc,
                                scene,
                            ) {
                                cmd = Some(action);
                            }
                        });
                    }
                });
            });
        let ctx = ui.ctx();
        if self.trigger.deleting && !blocked {
            let result = crate::ui_theme::modal(
                ctx,
                if extra {
                    "classic-delete-extra"
                } else {
                    "classic-delete"
                },
                |ui| {
                    ui.set_max_width(390.);
                    ui.heading(tr!(triggers.delete_trigger));
                    ui.label(&self.selected);
                    ui.label(tr!(triggers.delete_trigger_unused_tags_existing_map));
                    ui.horizontal(|ui| {
                        if ui.button(tr!(triggers.confirm_trigger_deletion)).clicked() {
                            cmd = Some(Command::Delete);
                            self.trigger.deleting = false;
                        }
                        if ui.button(tr!(triggers.keep_trigger)).clicked() {
                            self.trigger.deleting = false;
                        }
                    });
                },
            );
            if result.should_close() {
                self.trigger.deleting = false;
            }
        }
        if self.trigger.classic.references && !blocked {
            let report = self
                .audit
                .get(editor.document().unwrap(), &scene.mission_definitions);
            let mut visible = true;
            ui_theme::window(
                ctx,
                tr!(triggers.classic_references),
                if extra {
                    "classic-extra-references"
                } else {
                    "classic-references"
                },
                vec2(400., 240.),
            )
            .open(&mut visible)
            .vscroll(true)
            .show(ctx, |ui| {
                let current = (Kind::Trigger, self.selected.clone());
                let mut found = false;
                for reference in report
                    .references
                    .iter()
                    .filter(|r| r.to == current || r.from == current)
                {
                    found = true;
                    let target = if reference.from == current {
                        &reference.to
                    } else {
                        &reference.from
                    };
                    if ui
                        .link(format!(
                            "{} {} · {}",
                            crate::i18n::text(target.0.label()),
                            target.1,
                            reference.field_label()
                        ))
                        .clicked()
                    {
                        cmd = Some(Command::Open(target.0, target.1.clone()));
                    }
                }
                if !found {
                    ui.label(tr!(triggers.classic_no_refs));
                }
            });
            self.trigger.classic.references = visible && !matches!(cmd, Some(Command::Open(..)));
        }
        cmd
    }

    fn classic_command(
        &mut self,
        editor: &mut Editor,
        scene: &MapScene,
        cmd: Command,
    ) -> Option<Cell> {
        if editor.gesture_active() || !self.settle_trigger(editor, scene) {
            return None;
        }
        let id = self.selected.clone();
        match cmd {
            Command::Select(next) => {
                self.selected = next;
                self.load(editor);
            }
            Command::New => self.trigger_command(
                editor,
                scene,
                crate::i18n::source!(triggers.create_trigger),
                |doc| authoring::create(doc, Template::Empty),
            ),
            Command::Copy => self.trigger_command(
                editor,
                scene,
                crate::i18n::source!(triggers.copy_trigger),
                |doc| authoring::duplicate(doc, &id),
            ),
            Command::Delete => self.trigger_command(
                editor,
                scene,
                crate::i18n::source!(triggers.delete_trigger),
                |doc| {
                    authoring::delete(doc, &id)?;
                    Ok(mission::ids(doc, Kind::Trigger)
                        .into_iter()
                        .next()
                        .unwrap_or_default())
                },
            ),
            Command::Place | Command::Tag => {
                let place = matches!(cmd, Command::Place);
                let mut tags = authoring::tags(editor.document().unwrap(), &id);
                if tags.is_empty() {
                    self.trigger_command(
                        editor,
                        scene,
                        crate::i18n::source!(triggers.create_trigger_tag),
                        |doc| {
                            authoring::ensure_tag(doc, &id)?;
                            Ok(id.clone())
                        },
                    );
                    tags = authoring::tags(editor.document().unwrap(), &id);
                }
                if place
                    && let Some(tag) = tags
                        .iter()
                        .find(|t| **t == self.trigger.tag)
                        .or(tags.first())
                {
                    self.trigger.binding = Some(BindingPick {
                        tag: tag.clone(),
                        object: false,
                        replace: false,
                    });
                }
            }
            Command::Extra => {
                let mut extra = Box::new(MissionUi {
                    kind: Kind::Trigger,
                    open: true,
                    selected: id,
                    classic_layout: true,
                    ..Default::default()
                });
                extra.load(editor);
                self.trigger.classic.extra = Some(extra);
            }
            Command::Split(indices) => self.trigger_command(
                editor,
                scene,
                crate::i18n::source!(triggers.classic_split_action),
                |doc| instructions::split(doc, &id, &indices),
            ),
            Command::Open(kind, target) => {
                self.open_parameter_definition(editor, scene, kind, target)
            }
            Command::Pick(pick) => self.pick = Some(pick),
            Command::Locate(index) => {
                return editor
                    .document()
                    .unwrap()
                    .record_iter()
                    .find(|(_, r)| r.section == "Waypoints" && r.key == index.to_string())
                    .and_then(|(_, r)| r.cell());
            }
        }
        None
    }

    fn classic_header(
        &mut self,
        ui: &mut Ui,
        g: Grid,
        editor: &Editor,
        scene: &MapScene,
        extra: bool,
        cmd: &mut Option<Command>,
    ) -> bool {
        let doc = editor.document().unwrap();
        let active = self
            .original
            .get("Triggers")
            .is_some_and(|raw| !raw.is_empty());
        g.group(ui, 4., tr!(triggers.classic_options), |ui| {
            if self.dirty() || !self.edit_error.is_empty() {
                ui_theme::right_to_left(ui, |ui| {
                    let cancel = ui.button(tr!(common.cancel_current_input));
                    self.completion.cancel_button(&cancel);
                    if cancel.clicked() {
                        self.load(editor);
                    }
                    let error = if self.trigger.invalid_name.is_some() {
                        tr!(triggers.name_required_cannot_contain_commas)
                    } else {
                        &self.edit_error
                    };
                    ui.add(
                        egui::Label::new(egui::RichText::new(error).color(ui_theme::ERROR))
                            .truncate(),
                    )
                    .on_hover_text(error);
                });
            }
        });
        g.caption(ui, 16., tr!(triggers.classic_current));
        let triggers =
            choices::references(ui.ctx(), Kind::Trigger, doc, &scene.mission_definitions);
        let display = |id: &str| {
            let header = doc.ini_text("Triggers", id);
            header
                .split(',')
                .nth(2)
                .map_or_else(|| id.to_owned(), |name| format!("{id} ({name})"))
        };
        let current = if active {
            display(&self.selected)
        } else {
            String::new()
        };
        if let Some(next) = combo(
            ui,
            g.field(16.),
            tr!(triggers.classic_current),
            &current,
            triggers.iter().map(|(id, _)| (id.clone(), display(id))),
            true,
        ) && next != self.selected
        {
            *cmd = Some(Command::Select(next));
        }
        if button(ui, g.column(16., 0, 3), tr!(common.new), true).clicked() {
            *cmd = Some(Command::New);
        }
        if button(ui, g.column(16., 1, 3), tr!(common.copy), active).clicked() {
            *cmd = Some(Command::Copy);
        }
        if button(ui, g.column(16., 2, 3), tr!(common.delete), active).clicked() {
            self.trigger.deleting = true;
        }
        if button(ui, g.column(32., 0, 2), tr!(triggers.classic_place), active).clicked() {
            *cmd = Some(Command::Place);
        }
        if button(
            ui,
            g.column(32., 1, 2),
            tr!(triggers.classic_references),
            active,
        )
        .clicked()
        {
            self.trigger.classic.references = true;
        }
        if !extra
            && button(
                ui,
                g.column(48., 0, 2),
                tr!(triggers.classic_extra),
                self.trigger.classic.extra.is_none(),
            )
            .clicked()
        {
            *cmd = Some(Command::Extra);
        }
        if !active {
            ui.disable();
        }
        let raw = self.draft.get("Triggers").cloned().unwrap_or_default();
        let mut fields = mission::csv(&raw);
        if fields.len() < 8 {
            if active {
                g.label(
                    ui,
                    13.,
                    32.,
                    g.buttons_x - 18.,
                    tr!(triggers.incomplete_trigger_header_edit_raw_data),
                );
                return true;
            }
            fields = vec![String::new(); 8];
        }
        let before = fields.clone();
        g.caption(ui, 32., tr!(common.name));
        let mut name = self
            .trigger
            .invalid_name
            .clone()
            .unwrap_or_else(|| fields[2].clone());
        if edit(ui, g.field(32.), tr!(triggers.trigger_name), &mut name) {
            if name.is_empty() || name.contains([',', ';', '\r', '\n', '\0']) {
                self.trigger.invalid_name = Some(name);
            } else {
                fields[2] = name;
                self.trigger.invalid_name = None;
            }
        }
        g.caption(ui, 48., tr!(triggers.country));
        let houses = choices::references(ui.ctx(), Kind::House, doc, &scene.mission_definitions);
        let mut owners = houses.as_ref().clone();
        for owner in ["Neutral", "Special"] {
            if !owners.iter().any(|(id, _)| id == owner) {
                owners.push((owner.into(), owner.into()));
            }
        }
        let field = g.field(48.);
        let owner_width = (80. * g.dx).min((field.width() - 100.).max(75.));
        let owner = Rect::from_min_size(field.min, vec2(owner_width, CONTROL_HEIGHT));
        editable(
            ui,
            owner,
            tr!(triggers.trigger_house),
            &mut fields[0],
            &owners,
        );
        let mut r = field;
        r.min.x = owner.right() + 5. * g.dx;
        if r.width() >= 145. {
            let caption_width = (48. * g.dx).min(r.width() - 100.);
            at(
                ui,
                Rect::from_min_size(r.min, vec2(caption_width, CONTROL_HEIGHT)),
                |ui| {
                    ui.label(tr!(triggers.classic_repeat));
                },
            );
            r.min.x += caption_width;
        }
        let tags: Vec<_> = self
            .draft
            .iter_mut()
            .filter(|(key, _)| key.starts_with("Tags/"))
            .map(|(_, v)| v)
            .collect();
        if tags.is_empty() {
            if button(ui, r, tr!(triggers.classic_no_tag), active)
                .on_hover_text(tr!(triggers.create_linked_tag))
                .clicked()
            {
                *cmd = Some(Command::Tag);
            }
        } else {
            let mut labels = [
                format!("0 - {}", tr!(triggers.classic_once_or)),
                format!("1 - {}", tr!(triggers.classic_once_and)),
                format!("2 - {}", tr!(triggers.classic_repeat_or)),
            ];
            if r.width() < 135. {
                labels = [
                    tr!(triggers.classic_once_or),
                    tr!(triggers.classic_once_and),
                    tr!(triggers.classic_repeat_or),
                ]
                .map(str::to_owned);
            }
            let token = tags[0].split(',').next().unwrap_or_default().trim();
            let mixed = tags
                .iter()
                .any(|s| s.split(',').next().unwrap_or_default().trim() != token);
            let label = if mixed {
                tr!(triggers.classic_mixed)
            } else {
                token
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| labels.get(i))
                    .map(String::as_str)
                    .unwrap_or(token)
            };
            if let Some(next) = combo(
                ui,
                r,
                tr!(triggers.classic_all_tags),
                label,
                labels.iter().enumerate(),
                false,
            ) {
                for tag in tags {
                    if let Some((_, tail)) = tag.split_once(',') {
                        *tag = format!("{next},{tail}");
                    }
                }
            }
        }
        g.caption(ui, 64., tr!(triggers.classic_attached));
        let attached = display(&fields[1]);
        let choices = std::iter::once(("<none>".to_owned(), "<none>".to_owned())).chain(
            triggers
                .iter()
                .filter(|(id, _)| id != &self.selected)
                .map(|(id, _)| (id.clone(), display(id))),
        );
        if let Some(next) = combo(
            ui,
            g.field(64.),
            tr!(triggers.classic_attached),
            &attached,
            choices,
            true,
        ) {
            if creates_cycle(doc, &self.selected, &next) {
                self.message = tr!(triggers.classic_loop).into();
            } else {
                fields[1] = next;
            }
        }
        let mut disabled = g.column(48., 2, 3);
        let label_width = text_width(ui, tr!(common.disabled));
        let check_width = ui.spacing().icon_width + ui.spacing().icon_spacing + label_width + 2.;
        disabled.min.x = disabled
            .left()
            .min(disabled.right() - check_width)
            .max(g.column(48., 1, 2).left());
        for (col, rect, label) in [
            (3, disabled, tr!(common.disabled)),
            (4, g.column(64., 0, 3), tr!(common.easy)),
            (5, g.column(64., 1, 3), tr!(common.normal)),
            (6, g.column(64., 2, 3), tr!(common.hard)),
        ] {
            at(ui, rect, |ui| {
                let mut checked = active && fields[col] != "0";
                if ui_theme::check(ui, &mut checked, label).changed() {
                    fields[col] = u8::from(checked).to_string();
                }
            });
        }
        if active && fields != before {
            self.draft.insert("Triggers".into(), fields.join(","));
        }
        active
    }
}

fn creates_cycle(doc: &MapDocument, id: &str, next: &str) -> bool {
    let mut seen = BTreeSet::from([id.to_ascii_lowercase()]);
    let mut target = next.to_owned();
    while !target.is_empty() && !target.eq_ignore_ascii_case("<none>") {
        if !seen.insert(target.to_ascii_lowercase()) {
            return true;
        }
        target = doc
            .ini_text("Triggers", &target)
            .split(',')
            .nth(1)
            .unwrap_or_default()
            .trim()
            .to_owned();
    }
    false
}

fn edit(ui: &mut Ui, r: Rect, label: &str, value: &mut String) -> bool {
    at(ui, r, |ui| {
        ui.add_sized(
            r.size(),
            egui::TextEdit::singleline(value)
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(r.width()),
        )
        .accessible_name(label)
        .changed()
    })
}

fn editable(ui: &mut Ui, r: Rect, label: &str, value: &mut String, choices: &[(String, String)]) {
    let mut field = r;
    if !choices.is_empty() {
        field.max.x -= CONTROL_HEIGHT;
        let arrow = Rect::from_min_max(egui::pos2(field.right(), r.top()), r.max);
        if let Some(next) = combo(ui, arrow, label, "", choices.iter().cloned(), true) {
            *value = next;
        }
    }
    edit(ui, field, label, value);
}

fn combo<T, S: AsRef<str>>(
    ui: &mut Ui,
    r: Rect,
    label: &str,
    current: &str,
    items: impl Iterator<Item = (T, S)>,
    search: bool,
) -> Option<T> {
    let mut result = None;
    at(ui, r, |ui| {
        // egui right-aligns the icon. Reserve the same square at the end of
        // every combo, even when the surrounding buttons use compact padding.
        ui.spacing_mut().button_padding.x = (CONTROL_HEIGHT - ui.spacing().icon_width) / 2.;
        let mut combo = egui::ComboBox::from_id_salt(label);
        if !current.is_empty() {
            combo = combo.selected_text(current);
        }
        // Keep the query only while this popup is open, including clicks in its input.
        let search_id = ui.make_persistent_id(("search", label));
        let response = combo
            .width(r.width())
            .height(280.)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .show_ui(ui, |ui| {
                picker_spacing(ui);
                let width = r
                    .width()
                    .max(if search { 300. } else { 145. })
                    .min(ui.ctx().content_rect().width() - 32.);
                ui.set_width(width);
                let previous = ui.data(|d| d.get_temp::<String>(search_id));
                let opening = previous.is_none();
                let mut filter = previous.unwrap_or_default();
                if search {
                    let input = ui
                        .add(
                            egui::TextEdit::singleline(&mut filter)
                                .align(egui::Align2::LEFT_CENTER)
                                .hint_text(tr!(common.search_name_id))
                                .desired_width(f32::INFINITY),
                        )
                        .accessible_name(tr!(common.search_field, arg0 = label));
                    if opening {
                        input.request_focus();
                        input.scroll_to_me(Some(egui::Align::Min));
                    }
                }
                let query = filter.trim().to_lowercase();
                let mut matched = false;
                for (key, title) in items {
                    let title = title.as_ref();
                    if !query.is_empty() && !title.to_lowercase().contains(&query) {
                        continue;
                    }
                    matched = true;
                    if ui
                        .add_sized(
                            [ui.available_width(), CONTROL_HEIGHT],
                            ui_theme::catalog_row(title, current == title),
                        )
                        .on_hover_text(title)
                        .clicked()
                    {
                        result = Some(key);
                        filter.clear();
                        ui.close();
                        break;
                    }
                }
                if !matched {
                    ui.label(tr!(triggers.no_matching_instructions));
                }
                if search {
                    ui.data_mut(|d| d.insert_temp(search_id, filter));
                }
            });
        if search && response.inner.is_none() {
            ui.data_mut(|d| d.remove::<String>(search_id));
        }
        response
            .response
            .accessible_name(label)
            .on_hover_text(format!("{label}  {current}"));
    });
    result
}
