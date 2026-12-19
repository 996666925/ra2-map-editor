//! The authored CSV columns read by VERA20k's per-category scenario readers.
use ra2_map_i18n::source;
#[derive(Clone, Copy)]
pub enum Kind {
    Text,
    Number(i32, i32),
    Flag,
}
#[derive(Clone, Copy)]
pub struct Field {
    pub index: usize,
    pub name: &'static str,
    pub kind: Kind,
}
use Kind::*;
pub fn fields(section: &str) -> Vec<Field> {
    let mut result = Vec::new();
    let mut add = |index, name, kind| result.push(Field { index, name, kind });
    match section {
        "Structures" => {
            add(6, source!(triggers.attached_tag), Text);
            add(7, source!(document.ai_sell), Flag);
            add(8, source!(document.ai_rebuilds), Flag);
            add(9, source!(document.power_enabled), Flag);
            add(10, source!(document.upgrade_count), Number(0, 3));
            add(12, source!(document.upgrade_1), Text);
            add(13, source!(document.upgrade_2), Text);
            add(14, source!(document.upgrade_3), Text);
            add(15, source!(document.ai_repair), Flag);
        }
        "Infantry" => {
            add(5, source!(editing.infantry_subcell), Number(0, 4));
            add(6, source!(document.initial_mission), Text);
            add(8, source!(triggers.attached_tag), Text);
            add(9, source!(document.veterancy_percentage), Number(0, 200));
            add(10, source!(common.group), Number(-1, 9));
            add(11, source!(document.bridge_upper_level), Flag);
            add(12, source!(document.recruitment_flag), Flag);
            add(13, source!(document.recruitment_flag_b), Flag);
        }
        "Units" | "Aircraft" => {
            add(6, source!(document.initial_mission), Text);
            add(7, source!(triggers.attached_tag), Text);
            add(8, source!(document.veterancy_percentage), Number(0, 200));
            add(9, source!(common.group), Number(-1, 9));
            if section == "Units" {
                add(10, source!(document.bridge_upper_level), Flag);
                add(11, source!(document.follow_vehicle_record), Text);
                add(12, source!(document.recruitment_flag), Flag);
                add(13, source!(document.recruitment_flag_b), Flag);
            } else {
                add(10, source!(document.recruitment_flag), Flag);
                add(11, source!(document.recruitment_flag_b), Flag);
            }
        }
        _ => {}
    }
    result
}
