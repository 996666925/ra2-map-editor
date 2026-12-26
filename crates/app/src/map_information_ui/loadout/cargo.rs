use super::{Draft, MapScene, RichText, Ui, egui, library, theme, tokens, tr};
use library::Library;
use vera20k_core::sim::dropship_loadout::{MAX_DROPSHIPS, SLOTS_PER_DROPSHIP};

const KEYS: [(&str, &str); MAX_DROPSHIPS] = [
    ("Dropship1FixedUnits", "Dropship1InitialUnits"),
    ("Dropship2FixedUnits", "Dropship2InitialUnits"),
    ("Dropship3FixedUnits", "Dropship3InitialUnits"),
];

#[derive(Default)]
pub(super) struct Bays {
    ship: usize,
    fixed: bool,
}

struct Ship {
    fixed: Vec<String>,
    initial: Vec<String>,
}

impl Ship {
    fn read(draft: &Draft, index: usize) -> Self {
        let (fixed, initial) = KEYS[index];
        Self {
            fixed: tokens(&draft.values[&("General", fixed)]),
            initial: tokens(&draft.values[&("General", initial)]),
        }
    }
    fn len(&self) -> usize {
        self.fixed.len() + self.initial.len()
    }
    fn list(&mut self, fixed: bool) -> &mut Vec<String> {
        if fixed {
            &mut self.fixed
        } else {
            &mut self.initial
        }
    }
    fn valid(&self) -> bool {
        self.len() <= SLOTS_PER_DROPSHIP
            && self
                .fixed
                .iter()
                .chain(&self.initial)
                .all(|s| !s.is_empty())
    }
    fn write(&self, draft: &mut Draft, index: usize) {
        let (fixed, initial) = KEYS[index];
        for (key, list) in [(fixed, &self.fixed), (initial, &self.initial)] {
            let value = draft.values.get_mut(&("General", key)).unwrap();
            if tokens(value) != *list {
                *value = list.join(",");
            }
        }
    }
}

enum Edit {
    Add(String),
    Remove,
    Toggle,
    Move(usize),
}

impl Bays {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        scene: &MapScene,
        library: &mut Library,
        count: usize,
    ) {
        let mut ships: [Ship; MAX_DROPSHIPS] = std::array::from_fn(|i| Ship::read(draft, i));
        self.ship = self.ship.min(count.saturating_sub(1));
        let compact = ui.available_width() < 570.;
        let active = &ships[self.ship];
        let free = count > 0 && active.valid() && active.len() < SLOTS_PER_DROPSHIP;
        let mut added = None;
        let mut edit = None;
        library::columns(
            ui,
            library,
            |ui, lib| {
                added = lib.show(ui, scene, free, &[], compact);
            },
            |ui, lib| {
                ui.horizontal_wrapped(|ui| {
                    if count == 0 {
                        ui.strong(tr!(settings.loadout_choose_count));
                        return;
                    }
                    ui.strong(tr!(settings.loadout_add_ship, n = self.ship + 1));
                    ui.selectable_value(
                        &mut self.fixed,
                        false,
                        RichText::new(tr!(settings.loadout_initial)).color(theme::BLUE),
                    );
                    ui.selectable_value(
                        &mut self.fixed,
                        true,
                        RichText::new(tr!(settings.loadout_fixed)).color(theme::WARNING),
                    );
                    if active.valid() && !free {
                        ui.colored_label(theme::WARNING, tr!(settings.loadout_full));
                    }
                });
                ui.add_space(3.);
                for (i, ship) in ships.iter().enumerate() {
                    let saved = i >= count;
                    if i > 0 && saved && ship.len() == 0 {
                        continue;
                    }
                    if let Some((slot, op)) =
                        self.ship_row(ui, lib, scene, i, ship, &ships[..count])
                    {
                        edit = Some((i, slot, op));
                    }
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(if count == 0 {
                            tr!(settings.loadout_inactive_hint)
                        } else {
                            tr!(settings.loadout_help)
                        })
                        .color(theme::MUTED),
                    )
                    .wrap(),
                );
            },
        );
        if let Some(id) = added {
            edit = Some((self.ship, 0, Edit::Add(id)));
        }
        if let Some((index, slot, op)) = edit {
            let ship = &mut ships[index];
            if let Edit::Add(id) = op {
                ship.list(self.fixed).push(id);
            } else {
                let fixed = slot < ship.fixed.len();
                let offset = if fixed { slot } else { slot - ship.fixed.len() };
                let id = ship.list(fixed).remove(offset);
                match op {
                    Edit::Toggle => ship.list(!fixed).push(id),
                    Edit::Move(to) => {
                        ships[to].list(fixed).push(id);
                        ships[to].write(draft, to);
                    }
                    Edit::Remove => {}
                    Edit::Add(_) => unreachable!(),
                }
            }
            ships[index].write(draft, index);
        }
    }

    fn ship_row(
        &mut self,
        ui: &mut Ui,
        lib: &mut Library,
        scene: &MapScene,
        i: usize,
        ship: &Ship,
        active: &[Ship],
    ) -> Option<(usize, Edit)> {
        let mut edit = None;
        let saved = i >= active.len();
        let selected = !saved && self.ship == i;
        let color = if selected {
            theme::ACCENT
        } else {
            theme::BORDER
        };
        ui.push_id(i, |ui| {
            egui::Frame::new()
                .stroke(egui::Stroke::new(1., color))
                .fill(theme::TAB_BAR)
                .inner_margin(6)
                .corner_radius(3)
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let title = tr!(settings.loadout_slots, n = i + 1, used = ship.len());
                        if ui
                            .add_enabled(!saved, egui::Button::selectable(selected, title))
                            .accessible_name(tr!(settings.loadout_pick_ship, n = i + 1))
                            .clicked()
                        {
                            self.ship = i;
                        }
                        if saved {
                            ui.colored_label(theme::MUTED, tr!(settings.loadout_saved));
                        }
                    });
                    if !ship.valid() {
                        ui.colored_label(
                            theme::WARNING,
                            if ship.len() > SLOTS_PER_DROPSHIP {
                                tr!(settings.loadout_overflow)
                            } else {
                                tr!(settings.loadout_bad_list)
                            },
                        );
                        return;
                    }
                    ui.horizontal(|ui| {
                        edit = self.slots(ui, lib, scene, i, ship, active);
                    });
                });
        });

        edit
    }
    fn slots(
        &mut self,
        ui: &mut Ui,
        lib: &mut Library,
        scene: &MapScene,
        i: usize,
        ship: &Ship,
        active: &[Ship],
    ) -> Option<(usize, Edit)> {
        let mut edit = None;
        let saved = i >= active.len();
        let width = ((ui.available_width() + ui.spacing().item_spacing.x)
            / SLOTS_PER_DROPSHIP as f32
            - ui.spacing().item_spacing.x)
            .floor();
        for slot in 0..SLOTS_PER_DROPSHIP {
            let fixed = slot < ship.fixed.len();
            let unit = ship.fixed.iter().chain(&ship.initial).nth(slot);
            let title = tr!(settings.loadout_slot, ship = i + 1, slot = slot + 1);
            let response = ui
                .add_enabled(
                    !saved,
                    egui::Button::new("")
                        .min_size(egui::vec2(width, 53.))
                        .fill(theme::BACKGROUND),
                )
                .accessible_name(&title);
            let r = response.rect;
            let painter = ui
                .painter()
                .with_clip_rect(ui.clip_rect().intersect(r.shrink(2.)));
            if let Some(id) = unit {
                let caption = draw_unit(ui, lib, scene, id, r, fixed);
                if saved {
                    continue;
                }
                let response = response.on_hover_text(&caption);
                if let Some(op) = unit_menu(&response, &caption, fixed, i, active) {
                    edit = Some((slot, op));
                }
            } else {
                painter.text(
                    r.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("{:02}", slot + 1),
                    egui::FontId::monospace(13.),
                    theme::MUTED,
                );
                if !saved
                    && response
                        .on_hover_text(tr!(settings.loadout_pick_ship, n = i + 1))
                        .clicked()
                {
                    self.ship = i;
                }
            }
        }

        edit
    }
}
fn draw_unit(
    ui: &Ui,
    lib: &mut Library,
    scene: &MapScene,
    id: &str,
    r: egui::Rect,
    fixed: bool,
) -> String {
    let painter = ui
        .painter()
        .with_clip_rect(ui.clip_rect().intersect(r.shrink(2.)));
    let width = r.width();
    let label = library::name(scene, id);
    let kind = if fixed {
        tr!(settings.loadout_fixed)
    } else {
        tr!(settings.loadout_initial)
    };
    let color = if fixed { theme::WARNING } else { theme::BLUE };
    painter.hline(r.x_range(), r.top() + 2., egui::Stroke::new(2., color));
    let center = r.center() - egui::vec2(0., 7.);
    let has_sprite = lib.thumbnail(
        ui,
        scene,
        id,
        egui::Rect::from_center_size(center, egui::vec2(width - 5., 28.)),
    );
    if !has_sprite {
        painter.text(
            center,
            egui::Align2::CENTER_CENTER,
            kind,
            egui::FontId::proportional(12.),
            color,
        );
    }
    let font = egui::FontId::proportional(12.);
    let caption = if painter
        .layout_no_wrap(label.into(), font.clone(), color)
        .size()
        .x
        > width - 6.
    {
        id
    } else {
        label
    };
    painter.text(
        r.center_bottom() - egui::vec2(0., 10.),
        egui::Align2::CENTER_CENTER,
        caption,
        font,
        color,
    );

    if label == id {
        format!("{id} · {kind}")
    } else {
        format!("{label} · {id} · {kind}")
    }
}
fn unit_menu(
    response: &egui::Response,
    caption: &str,
    fixed: bool,
    i: usize,
    active: &[Ship],
) -> Option<Edit> {
    let mut edit = None;
    egui::Popup::menu(response).show(|ui| {
        ui.strong(caption);
        ui.separator();
        let mut action = |ui: &mut Ui, text: &str, op: Edit| {
            if ui.button(text).clicked() {
                edit = Some(op);
                ui.close();
            }
        };
        action(
            ui,
            if fixed {
                tr!(settings.loadout_to_initial)
            } else {
                tr!(settings.loadout_to_fixed)
            },
            Edit::Toggle,
        );
        for (target, other) in active.iter().enumerate() {
            if i != target && other.valid() && other.len() < SLOTS_PER_DROPSHIP {
                action(
                    ui,
                    &tr!(settings.loadout_move, n = target + 1),
                    Edit::Move(target),
                );
            }
        }
        action(ui, tr!(common.remove), Edit::Remove);
    });

    edit
}
