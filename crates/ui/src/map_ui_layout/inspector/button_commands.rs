//! Offline suggestions mirror the pinned engine's command lookup, including bar aliases.
//! Unknown commands remain editable for maps targeting a different engine version.
use super::*;
use ra2_map_assets::mission_resources::MissionResources;

#[derive(Clone, Copy)]
struct Command {
    name: &'static str,
    name_key: &'static str,
    description_key: &'static str,
    parameter: &'static str,
    restriction: &'static str,
}

fn catalog() -> &'static [Command] {
    static COMMANDS: std::sync::OnceLock<Vec<Command>> = std::sync::OnceLock::new();
    COMMANDS.get_or_init(|| {
        include_str!("../button_commands.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let fields: Vec<_> = line.split('\t').collect();
                assert_eq!(fields.len(), 5, "Invalid generated UI command row");
                Command {
                    name: fields[0],
                    name_key: fields[1],
                    description_key: fields[2],
                    parameter: fields[3],
                    restriction: fields[4],
                }
            })
            .collect()
    })
}

fn find(name: &str) -> Option<&'static Command> {
    catalog()
        .iter()
        .find(|command| command.name.eq_ignore_ascii_case(name))
}

impl Command {
    fn label(&self, csf: &std::collections::HashMap<String, &str>) -> String {
        if let Some(text) = self.localized(self.name_key, csf) {
            return text;
        }
        match self.name {
            "Stop" | "StopObject" => tr!(layout.command_stop).into(),
            "Deploy" | "DeployObject" => tr!(layout.command_deploy).into(),
            "AttackMove" => tr!(layout.command_attack_move).into(),
            "Guard" | "GuardObject" => tr!(layout.command_guard).into(),
            "Beacon" | "PlaceBeacon" => tr!(layout.command_beacon).into(),
            "TypeSelect" => tr!(layout.command_type_select).into(),
            "PlanningMode" => tr!(layout.command_planning).into(),
            "Cheer" | "AllToCheer" => tr!(layout.command_cheer).into(),
            "Team01" | "Team02" | "Team03" => tr!(
                layout.command_team,
                number = self.name[4..].parse::<u8>().unwrap()
            ),
            "ZoomReset" => tr!(layout.command_zoom_reset).into(),
            "AttackMoveToggle" => tr!(layout.command_attack_move_toggle).into(),
            "Deselect" => tr!(layout.command_deselect).into(),
            _ => self.name.into(),
        }
    }

    fn localized(
        &self,
        key: &str,
        csf: &std::collections::HashMap<String, &str>,
    ) -> Option<String> {
        let mut text = csf.get(&key.to_ascii_lowercase())?.to_string();
        if !self.parameter.is_empty() {
            // The game's team labels use a two-column decimal field.
            text = text.replace("%2d", &format!("{:>2}", self.parameter));
            for placeholder in ["%d", "%i", "%u"] {
                text = text.replace(placeholder, self.parameter);
            }
        }
        Some(text)
    }

    fn note(&self) -> Option<&'static str> {
        match self.restriction {
            "held" => Some(tr!(layout.command_held)),
            "ares" => Some(tr!(layout.command_ares)),
            "phobos" => Some(tr!(layout.command_phobos)),
            "copilot" => Some(tr!(layout.command_copilot)),
            _ => None,
        }
    }

    fn matches(&self, query: &str, csf: &std::collections::HashMap<String, &str>) -> bool {
        self.name.to_lowercase().contains(query)
            || self.label(csf).to_lowercase().contains(query)
            || self
                .localized(self.description_key, csf)
                .is_some_and(|description| description.to_lowercase().contains(query))
    }
}

pub(super) fn show(
    ui: &mut egui::Ui,
    part: &mut Part,
    resources: Option<&MissionResources>,
) -> bool {
    // Reuse the installation's localized command titles and descriptions when present.
    let csf: std::collections::HashMap<_, _> = resources
        .and_then(|resources| resources.choices.get("Csf"))
        .into_iter()
        .flatten()
        .filter_map(|(key, label)| {
            label
                .split_once(" · ")
                .map(|(_, text)| (key.to_ascii_lowercase(), text))
        })
        .collect();
    let choices: Vec<_> = catalog()
        .iter()
        .filter(|command| command.restriction != "held")
        .map(|command| (command.name.to_owned(), command.label(&csf)))
        .collect();
    let before = field(part, "Command").unwrap_or("").to_owned();
    let mut value = before.clone();
    let id = ui
        .scope_id()
        .with(("button-command", editing::identity(part)));
    controls::property(ui, tr!(layout.command), |ui| {
        let width =
            (ui.available_width() - controls::SIZE_MENU_WIDTH - ui.spacing().item_spacing.x)
                .max(0.);
        ui.allocate_ui_with_layout(
            egui::vec2(width, 26.),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                crate::completion::reference(
                    ui,
                    id,
                    &mut value,
                    &choices,
                    tr!(layout.command),
                    width,
                )
                .on_hover_text(tr!(layout.command_help));
            },
        );
        controls::size_menu(ui, tr!(layout.choose_command), |ui| {
            ui.set_width(300.);
            let filter_id = id.with("filter");
            let mut filter = ui
                .data(|data| data.get_temp::<String>(filter_id))
                .unwrap_or_default();
            ui.add(
                crate::ui_theme::search(&mut filter, tr!(layout.search_commands))
                    .desired_width(f32::INFINITY),
            )
            .accessible_name(tr!(layout.search_commands));
            if ui
                .selectable_label(value.is_empty(), tr!(layout.command_event_only))
                .clicked()
            {
                value.clear();
                ui.close();
            }
            ui.separator();
            let query = filter.to_lowercase();
            let mut count = 0;
            egui::ScrollArea::vertical()
                .max_height(260.)
                .show(ui, |ui| {
                    for command in catalog() {
                        if !command.matches(&query, &csf) {
                            continue;
                        }
                        let label = command.label(&csf);
                        count += 1;
                        let caption = if label == command.name {
                            label
                        } else {
                            format!("{} · {label}", command.name)
                        };
                        let response = ui.add_enabled(
                            command.restriction != "held",
                            egui::Button::selectable(
                                command.name.eq_ignore_ascii_case(&value),
                                caption,
                            ),
                        );
                        let mut help = command
                            .localized(command.description_key, &csf)
                            .unwrap_or_else(|| command.name.into());
                        if let Some(note) = command.note() {
                            help.push('\n');
                            help.push_str(note);
                        }
                        if response
                            .on_hover_text(&help)
                            .on_disabled_hover_text(help)
                            .clicked()
                        {
                            value = command.name.into();
                            ui.close();
                        }
                    }
                });
            if count == 0 {
                ui.weak(tr!(layout.no_matching_commands));
            }
            ui.data_mut(|data| data.insert_temp(filter_id, filter));
        });
    });
    controls::caption(ui, tr!(layout.command_help));
    if !value.is_empty() {
        if let Some(command) = find(&value) {
            if let Some(note) = command.note() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(note)
                            .small()
                            .color(crate::ui_theme::WARNING),
                    )
                    .wrap(),
                );
            }
        } else {
            let warning = tr!(layout.command_unknown);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(warning)
                        .small()
                        .color(crate::ui_theme::WARNING),
                )
                .wrap(),
            );
        }
    }
    if value == before {
        return false;
    }
    if value.is_empty() {
        part.fields
            .retain(|(key, _)| !key.eq_ignore_ascii_case("Command"));
    } else {
        *field_mut_or_insert(part, "Command", "") = value;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn catalog_preserves_native_ids_and_command_bar_precedence() {
        let commands = catalog();
        let unique: HashSet<_> = commands
            .iter()
            .map(|command| command.name.to_ascii_lowercase())
            .collect();
        assert_eq!(commands.len(), unique.len());
        assert!(commands.iter().all(|command| !command.name.is_empty()));
        assert_eq!(find("sToP").unwrap().name, "Stop");
        assert_eq!(find("Stop").unwrap().restriction, "bar");
        assert_eq!(find("StopObject").unwrap().name_key, "TXT_STOP_OBJECT");
        assert!(find("FutureModCommand").is_none());
        assert_eq!(
            commands.iter().filter(|c| c.restriction == "held").count(),
            4
        );
        assert_eq!(find("CameraUp").unwrap().restriction, "held");
        assert_eq!(
            find("CopilotDelegateSelected").unwrap().restriction,
            "copilot"
        );
        assert!(commands.iter().any(|command| command.name.contains(' ')));
    }

    #[test]
    fn localized_titles_descriptions_and_numbered_commands_are_searchable() {
        let command = Command {
            name: "SelectTeam9",
            name_key: "TXT_TEAM",
            description_key: "TXT_TEAM_DESC",
            parameter: "9",
            restriction: "",
        };
        let csf = HashMap::from([
            ("txt_team".into(), "选择编队 %d"),
            ("txt_team_desc".into(), "Select group %u at bookmark %i"),
        ]);
        assert_eq!(command.label(&csf), "选择编队 9");
        assert_eq!(
            command.localized(command.description_key, &csf).as_deref(),
            Some("Select group 9 at bookmark 9")
        );
        for query in ["selectteam", "编队 9", "bookmark 9", ""] {
            assert!(command.matches(query, &csf));
        }
        assert!(!command.matches("missing", &csf));
        assert_eq!(command.label(&HashMap::new()), "SelectTeam9");
    }

    #[test]
    fn numbered_command_titles_and_descriptions_match_engine_decimal_width() {
        for command in catalog().iter().filter(|c| !c.parameter.is_empty()) {
            let csf = HashMap::from([
                (command.name_key.to_ascii_lowercase(), "选择%2d 队"),
                (
                    command.description_key.to_ascii_lowercase(),
                    "新增选择%2d 队，编号 %d",
                ),
            ]);
            assert_eq!(
                command.label(&csf),
                format!("选择{:>2} 队", command.parameter),
                "{}",
                command.name
            );
            assert_eq!(
                command.localized(command.description_key, &csf).unwrap(),
                format!(
                    "新增选择{:>2} 队，编号 {}",
                    command.parameter, command.parameter
                ),
                "{}",
                command.name
            );
            assert!(command.matches(&format!("选择{:>2} 队", command.parameter), &csf));
        }
    }
}
