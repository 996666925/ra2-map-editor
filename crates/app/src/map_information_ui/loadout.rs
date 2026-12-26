//! Map-local pre-battle loadouts. Only the document Draft holds authored values.
//! Tab, selection and search state survive history without copying cargo into UI state.
use super::{Draft, FIELDS, Group, Kind, MapDocument, MapScene, field_row, loadout_choice};
use crate::{i18n::tr, ui_theme as theme};
use eframe::egui::{self, RichText, Ui};

mod cargo;
mod library;
mod roster;

pub(crate) const TAB: u8 = 8;
type Key = (&'static str, &'static str);
const COUNT: Key = ("Basic", "StartingDropships");
const DELIVERY: Key = ("General", "DropshipDelivery");
const VERA_COUNT: Key = ("General", "DropshipCount");
const PHOBOS_COUNT: Key = ("Basic", "DropshipLoadout.StartingDropships");

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
    #[default]
    Cargo,
    Roster,
    Rules,
    Screen,
    Advanced,
    Raw,
}

#[derive(Default)]
pub(crate) struct Panel {
    page: Page,
    cargo: cargo::Bays,
    overrides: bool,
    library: library::Library,
}

impl Panel {
    pub(crate) fn page_id(&self) -> u8 {
        self.page as u8
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        draft: &mut Draft,
        original: &Draft,
        doc: &MapDocument,
        scene: &MapScene,
    ) {
        ui.set_min_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.heading(tr!(settings.loadout));
            if let Err(error) = draft.validate(original) {
                ui.colored_label(egui::Color32::LIGHT_RED, error.to_string());
                if ui.button(tr!(settings.loadout_restore)).clicked() {
                    draft.clone_from(original);
                }
            } else {
                theme::badge(ui, tr!(settings.applied_automatically), theme::GREEN);
            }
        });
        ui.add_space(3.);
        let count = setup(ui, draft, scene);
        ui.add_space(3.);
        ui.horizontal_wrapped(|ui| {
            for (page, label) in [
                (Page::Cargo, tr!(settings.loadout_cargo)),
                (Page::Roster, tr!(settings.loadout_shop)),
                (Page::Rules, tr!(settings.loadout_budget)),
                (Page::Screen, tr!(settings.loadout_art)),
                (Page::Advanced, tr!(settings.loadout_advanced)),
                (Page::Raw, tr!(settings.loadout_raw)),
            ] {
                if theme::navigation_tab(ui, label, self.page == page, true).clicked() {
                    self.page = page;
                }
            }
        });
        ui.add_space(5.);
        ui.push_id(self.page_id(), |ui| match self.page {
            Page::Cargo => self.cargo.show(ui, draft, scene, &mut self.library, count),
            Page::Roster => roster::show(ui, draft, scene, &mut self.library, &mut self.overrides),
            Page::Rules => {
                section(
                    ui,
                    tr!(settings.loadout_money),
                    tr!(settings.loadout_money_hint),
                    |ui| {
                        budget(ui, draft);
                        fields(
                            ui,
                            draft,
                            doc,
                            scene,
                            &["DropshipCostMultiplier", "DropshipAddUnusedMoney"],
                        );
                    },
                );
                section(
                    ui,
                    tr!(settings.loadout_timing),
                    tr!(settings.loadout_timing_hint),
                    |ui| {
                        fields(
                            ui,
                            draft,
                            doc,
                            scene,
                            &[
                                "DropshipOpenAtStart",
                                "DropshipWait",
                                "DropshipCountdown",
                                "DropshipStartCountdown",
                            ],
                        );
                    },
                );
            }
            Page::Screen => {
                section(ui, tr!(settings.dropship_type), "", |ui| {
                    fields(
                        ui,
                        draft,
                        doc,
                        scene,
                        &["DropshipType", "DropshipStyle", "DropshipTheme"],
                    );
                });
                section(
                    ui,
                    tr!(settings.dropship_carriers),
                    tr!(settings.loadout_air_help),
                    |ui| {
                        fields(
                            ui,
                            draft,
                            doc,
                            scene,
                            &["DropshipCarriers", "DropshipCarrierSizeLimit"],
                        );
                        let carriers = draft
                            .values
                            .get_mut(&("General", "DropshipCarriers"))
                            .unwrap();
                        ui.menu_button(tr!(settings.append_aircraft), |ui| {
                            egui::ScrollArea::vertical()
                                .max_height(240.)
                                .show(ui, |ui| {
                                    for id in scene
                                        .catalog
                                        .object_types
                                        .get("Aircraft")
                                        .into_iter()
                                        .flatten()
                                    {
                                        if ui
                                            .button(scene.catalog.object_label(id).as_ref())
                                            .clicked()
                                        {
                                            if !carriers.is_empty() && !carriers.ends_with(',') {
                                                carriers.push(',');
                                            }
                                            carriers.push_str(id);
                                            ui.close();
                                        }
                                    }
                                });
                        });
                    },
                );
            }
            Page::Advanced => {
                section(
                    ui,
                    tr!(settings.loadout_overrides),
                    tr!(settings.loadout_overrides_help),
                    |ui| {
                        fields(ui, draft, doc, scene, &[VERA_COUNT.1]);
                        if ui.link(tr!(settings.loadout_list_link)).clicked() {
                            self.overrides = true;
                            self.page = Page::Roster;
                        }
                        ui.separator();
                        fields(
                            ui,
                            draft,
                            doc,
                            scene,
                            &[
                                PHOBOS_COUNT.1,
                                "DropshipLoadout.Money",
                                "DropshipLoadout.CostMultiplier",
                                "DropshipLoadout.OpenAtStart",
                                "DropshipLoadout.AddUnusedMoneyToPlayer",
                            ],
                        );
                    },
                );
            }
            Page::Raw => raw(ui, draft),
        });
    }
}

fn setup(ui: &mut Ui, draft: &mut Draft, scene: &MapScene) -> usize {
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(settings.loadout_fleet))
            .on_hover_text("[Basic] StartingDropships");
        let qty = draft.values.get_mut(&COUNT).unwrap();
        for (value, label) in [
            ("", tr!(settings.loadout_inherit).to_owned()),
            ("0", tr!(common.off).to_owned()),
            ("1", tr!(settings.loadout_one).to_owned()),
            ("2", tr!(settings.loadout_count, n = 2)),
            ("3", tr!(settings.loadout_count, n = 3)),
        ] {
            ui.selectable_value(qty, value.to_owned(), label);
        }
        if ui.available_size_before_wrap().x < 242. {
            ui.end_row();
        } else {
            ui.add_space(10.);
        }
        ui.label(tr!(settings.dropship_delivery));
        let delivery = draft.values.get_mut(&DELIVERY).unwrap();
        let choices = FIELDS.iter().find(|f| f.key == DELIVERY.1).unwrap();
        let Kind::Choice(options) = choices.kind else {
            unreachable!()
        };
        egui::ComboBox::from_id_salt(DELIVERY)
            .width(163.)
            .wrap_mode(egui::TextWrapMode::Truncate)
            .selected_text(if delivery.is_empty() {
                tr!(common.use_default)
            } else {
                loadout_choice(delivery)
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(delivery, String::new(), tr!(common.use_default));
                for &option in options {
                    ui.selectable_value(delivery, option.to_owned(), loadout_choice(option));
                }
            })
            .response
            .accessible_name(tr!(settings.dropship_delivery))
            .on_hover_text("[General] DropshipDelivery");
    });
    let base = &draft.values[&COUNT];
    let vera = &draft.values[&VERA_COUNT];
    let phobos = &draft.values[&PHOBOS_COUNT];
    let count = if !vera.is_empty() {
        vera
    } else if !phobos.is_empty() && scene.catalog.phobos {
        phobos
    } else {
        base
    };
    let hint = match draft.values[&DELIVERY].to_ascii_lowercase().as_str() {
        _ if count.is_empty() => tr!(settings.loadout_count_hint),
        _ if count == "0" => tr!(settings.loadout_off_hint),
        "trigger" => tr!(settings.loadout_trigger_hint),
        "paradrop" => tr!(settings.loadout_para_hint),
        "chrono" => tr!(settings.loadout_chrono_hint),
        "default" => tr!(settings.loadout_default_hint),
        _ => tr!(settings.loadout_inherit_delivery),
    };
    ui.add(egui::Label::new(RichText::new(hint).color(theme::MUTED)).wrap());
    if !vera.is_empty() || (!phobos.is_empty() && scene.catalog.phobos) {
        let key = if !vera.is_empty() {
            VERA_COUNT
        } else {
            PHOBOS_COUNT
        };
        ui.colored_label(
            theme::WARNING,
            tr!(settings.loadout_priority, source = key.1, count = count),
        );
    } else if !phobos.is_empty() {
        ui.colored_label(theme::WARNING, tr!(settings.loadout_inactive_phobos));
    }
    if matches!(
        draft.values[&("General", "DropshipOpenAtStart")]
            .to_ascii_lowercase()
            .as_str(),
        "no" | "false" | "0"
    ) {
        ui.colored_label(theme::WARNING, tr!(settings.loadout_no_screen));
    }
    count
        .parse::<usize>()
        .unwrap_or(0)
        .min(vera20k_core::sim::dropship_loadout::MAX_DROPSHIPS)
}

fn section(ui: &mut Ui, title: &str, detail: &str, body: impl FnOnce(&mut Ui)) {
    theme::section_frame().show(ui, |ui| {
        ui.set_min_width(ui.available_width());
        ui.strong(title);
        if !detail.is_empty() {
            ui.add(egui::Label::new(RichText::new(detail).color(theme::MUTED)).wrap());
        }
        ui.add_space(4.);
        body(ui);
    });
    ui.add_space(5.);
}

fn fields(ui: &mut Ui, draft: &mut Draft, doc: &MapDocument, scene: &MapScene, keys: &[&str]) {
    let label_width = (ui.available_width() * 0.37).clamp(100., 224.);
    egui::Grid::new(keys[0])
        .num_columns(2)
        .spacing([12., 7.])
        .show(ui, |ui| {
            for key in keys {
                let field = FIELDS.iter().find(|f| f.key == *key).unwrap();
                field_row(ui, draft, field, doc, scene, label_width);
                ui.end_row();
            }
        });
}

fn budget(ui: &mut Ui, draft: &mut Draft) {
    let money = draft.values.get_mut(&("General", "DropshipMoney")).unwrap();
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(money, String::new(), tr!(settings.loadout_inherit));
        ui.selectable_value(money, "-1".into(), tr!(settings.loadout_wallet));
        let separate = !money.is_empty() && money != "-1";
        if ui
            .selectable_label(separate, tr!(settings.loadout_separate))
            .clicked()
            && !separate
        {
            *money = "0".into();
        }
        if let Ok(mut n) = money.parse::<i32>()
            && n >= 0
        {
            if crate::form_edit::number(
                ui,
                egui::DragValue::new(&mut n).range(0..=i32::MAX).speed(50.),
                tr!(settings.dropship_money),
            )
            .changed()
            {
                *money = n.to_string();
            }
        } else if separate {
            ui.add(egui::TextEdit::singleline(money).desired_width(100.))
                .accessible_name(tr!(settings.dropship_money));
        }
    });
}

fn raw(ui: &mut Ui, draft: &mut Draft) {
    ui.add(egui::Label::new(tr!(settings.loadout_raw_help)).wrap());
    for group in [Group::Loadout, Group::LoadoutOverrides] {
        ui.add_space(5.);
        ui.strong(crate::i18n::text(group.label()));
        let width = ui.available_width();
        for f in FIELDS.iter().filter(|f| f.group == group) {
            let label = format!("[{}] {}", f.section, f.key);
            ui.horizontal_wrapped(|ui| {
                ui.allocate_ui_with_layout(
                    egui::vec2(width.min(305.), 24.),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add(egui::Label::new(RichText::new(&label).monospace()).truncate())
                            .on_hover_text(format!("{label} · {}", crate::i18n::text(f.label)));
                    },
                );
                let value = draft.values.get_mut(&(f.section, f.key)).unwrap();
                ui.add(
                    egui::TextEdit::singleline(value)
                        .desired_width(if width < 470. {
                            width - 12.
                        } else {
                            width - 330.
                        })
                        .hint_text(tr!(common.use_default)),
                )
                .accessible_name(label);
            });
        }
    }
}

fn tokens(value: &str) -> Vec<String> {
    if value.is_empty() {
        vec![]
    } else {
        value.split(',').map(|s| s.trim().to_owned()).collect()
    }
}
