use super::{Draft, Key, MapScene, RichText, Ui, egui, library, theme, tokens, tr};
use library::Library;

const BASE: (Key, Key) = (
    ("Basic", "AllowableUnits"),
    ("Basic", "AllowableUnitMaximums"),
);
const VERA: (Key, Key) = (
    ("General", "DropshipAllowableUnits"),
    ("General", "DropshipAllowableUnitMaximums"),
);

struct List {
    ids: Vec<String>,
    limits: Vec<i32>,
}
impl List {
    fn read(draft: &Draft, (names, limits): (Key, Key)) -> Option<Self> {
        let ids = tokens(&draft.values[&names]);
        let limits: Vec<i32> = tokens(&draft.values[&limits])
            .iter()
            .map(|s| s.parse().ok())
            .collect::<Option<_>>()?;
        if limits.len() > ids.len()
            || ids.iter().any(String::is_empty)
            || limits.iter().any(|&n| n < -1)
        {
            return None;
        }
        Some(Self { ids, limits })
    }
    fn write(&mut self, draft: &mut Draft, (names, limits): (Key, Key)) {
        // The engine treats omitted trailing maxima as unlimited. Keep internal
        // placeholders so a limit never shifts to the preceding unit.
        while self.limits.last() == Some(&-1) {
            self.limits.pop();
        }
        draft.values.insert(names, self.ids.join(","));
        draft.values.insert(
            limits,
            self.limits
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(","),
        );
    }
}

enum Change {
    Remove(usize),
    Swap(usize, usize),
    Limit(usize, i32),
}

pub(super) fn show(
    ui: &mut Ui,
    draft: &mut Draft,
    scene: &MapScene,
    lib: &mut Library,
    overrides: &mut bool,
) {
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(overrides, false, tr!(settings.loadout_base));
        ui.selectable_value(overrides, true, tr!(settings.loadout_vera));
        if !draft.values[&VERA.0].is_empty() {
            ui.colored_label(theme::WARNING, tr!(settings.loadout_shop_override));
        }
    });
    let keys = if *overrides { VERA } else { BASE };
    let Some(mut list) = List::read(draft, keys) else {
        ui.colored_label(theme::WARNING, tr!(settings.loadout_bad_list));
        return;
    };
    let compact = ui.available_width() < 570.;
    let mut added = None;
    let mut change = None;
    library::columns(
        ui,
        lib,
        |ui, lib| {
            added = lib.show(ui, scene, true, &list.ids, compact);
        },
        |ui, lib| {
            if list.ids.is_empty() {
                ui.add(
                    egui::Label::new(if *overrides {
                        tr!(settings.loadout_vera_empty)
                    } else {
                        tr!(settings.loadout_all_units)
                    })
                    .wrap(),
                );
                return;
            }
            ui.horizontal_wrapped(|ui| {
                ui.strong(tr!(settings.loadout_limit_column));
                ui.weak(tr!(settings.loadout_more, count = list.ids.len()));
            });
            ui.add(
                egui::Label::new(
                    RichText::new(tr!(settings.loadout_limit_hint)).color(theme::MUTED),
                )
                .wrap(),
            );
            ui.push_id(*overrides, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(280.)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        for (i, id) in list.ids.iter().enumerate() {
                            ui.push_id(i, |ui| {
                                if let Some(op) = list.row(ui, lib, scene, i, id) {
                                    change = Some(op);
                                }
                            });
                        }
                    });
            });
        },
    );
    if let Some(id) = added {
        list.ids.push(id);
        draft.values.insert(keys.0, list.ids.join(","));
    } else if let Some(op) = change {
        list.limits.resize(list.ids.len(), -1);
        match op {
            Change::Remove(i) => {
                list.ids.remove(i);
                list.limits.remove(i);
            }
            Change::Swap(a, b) => {
                list.ids.swap(a, b);
                list.limits.swap(a, b);
            }
            Change::Limit(i, n) => list.limits[i] = n,
        }
        list.write(draft, keys);
    }
}

impl List {
    fn row(
        &self,
        ui: &mut Ui,
        lib: &mut Library,
        scene: &MapScene,
        i: usize,
        id: &str,
    ) -> Option<Change> {
        let mut change = None;
        let limit = self.limits.get(i).copied().unwrap_or(-1);
        let label = library::name(scene, id);
        let text = if id == label {
            id.to_owned()
        } else {
            format!("{label} · {id}")
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding.x = 5.;
            let width = (ui.available_width() - 251.).max(72.);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(30., 28.), egui::Sense::hover());
            lib.thumbnail(ui, scene, id, rect);
            ui.allocate_ui_with_layout(
                egui::vec2(width, 28.),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(width);
                    ui.add(egui::Label::new(&text).truncate())
                        .on_hover_text(&text);
                },
            );
            let mut n = limit;
            let name = tr!(settings.loadout_limit, id = id);
            if crate::form_edit::number(
                ui,
                egui::DragValue::new(&mut n)
                    .range(-1..=i32::MAX)
                    .min_size(egui::vec2(80., 24.))
                    .custom_parser(|s| {
                        let s = s.trim();
                        if s == tr!(settings.unlimited) {
                            Some(-1.)
                        } else if s == tr!(settings.loadout_hidden) {
                            Some(0.)
                        } else {
                            s.parse::<i32>().ok().map(f64::from)
                        }
                    })
                    .custom_formatter(|n, _| match n as i32 {
                        -1 => tr!(settings.unlimited).into(),
                        0 => tr!(settings.loadout_hidden).into(),
                        n => n.to_string(),
                    }),
                &name,
            )
            .changed()
            {
                change = Some(Change::Limit(i, n));
            }
            if ui
                .add_enabled(i > 0, egui::Button::new("↑"))
                .accessible_name(format!("{} {id}", tr!(common.move_up)))
                .on_hover_text(tr!(common.move_up))
                .clicked()
            {
                change = Some(Change::Swap(i, i - 1));
            }
            if ui
                .add_enabled(i + 1 < self.ids.len(), egui::Button::new("↓"))
                .accessible_name(format!("{} {id}", tr!(common.move_down)))
                .on_hover_text(tr!(common.move_down))
                .clicked()
            {
                change = Some(Change::Swap(i, i + 1));
            }
            if ui
                .button(tr!(common.remove))
                .accessible_name(format!("{} {id}", tr!(common.remove)))
                .clicked()
            {
                change = Some(Change::Remove(i));
            }
        });
        change
    }
}
