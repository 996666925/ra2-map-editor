//! Authored campaign catalog. Paths are resolved by IO, never by the document.
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const GLOBAL_COUNT: usize = 50;
#[cfg(test)]
mod campaign_tests;
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    pub id: String,
    pub entry: String,
    pub missions: Vec<Mission>,
    #[serde(default)]
    pub strings: BTreeMap<String, String>,
    #[serde(default)]
    pub assets: Vec<Asset>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mission {
    pub file: String,
    pub source: String,
    pub side: String,
    pub ui_name: String,
    pub briefing: String,
    pub load_message: String,
    pub load_briefing: String,
    pub background_640: String,
    pub background_800: String,
    pub background_palette: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Asset {
    pub source: String,
    pub name: String,
}
/// Runtime assets live in one flat CCFile namespace. Reject ambiguous spellings.
pub fn filename(value: &str) -> Result<()> {
    ensure!(
        !value.is_empty()
            && value.len() <= 120
            && value.is_ascii()
            && value
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
            && !value.starts_with('.')
            && !value.ends_with('.')
            && !value.contains(".."),
        tr!(
            document.use_ascii_filename_without_path_invalid,
            value = value
        )
    );
    let stem = value.split('.').next().unwrap().to_ascii_uppercase();
    ensure!(
        !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            && !(1..=9).any(|i| stem == format!("COM{i}") || stem == format!("LPT{i}")),
        tr!(document.filename_reserved_windows)
    );
    Ok(())
}
impl Project {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            tr!(document.unsupported_campaign_project_version)
        );
        ensure!(
            !self.id.is_empty()
                && self.id.len() <= 24
                && self
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            tr!(document.campaign_id_contain_1_24_letters)
        );
        ensure!(
            !self.missions.is_empty() && self.missions.len() <= 100,
            tr!(document.campaign_contain_1_100_missions)
        );
        let mut names = std::collections::BTreeSet::new();
        for m in &self.missions {
            filename(&m.file)?;
            ensure!(
                m.file.to_ascii_lowercase().ends_with(".map"),
                tr!(document.mission_files_use_map_extension)
            );
            ensure!(
                names.insert(m.file.to_ascii_uppercase()),
                tr!(document.duplicate_mission_filename)
            );
            ensure!(
                matches!(m.side.as_str(), "GDI" | "Nod" | "ThirdSide"),
                tr!(document.mission_side_gdi_nod_third_side)
            );
            ensure!(
                !m.source.is_empty(),
                tr!(document.mission_source_file_missing)
            );
            for (s, max) in [
                (&m.ui_name, 31),
                (&m.briefing, 255),
                (&m.load_message, 30),
                (&m.load_briefing, 30),
            ] {
                ensure!(
                    s.len() <= max && s.is_ascii() && !s.contains(['\r', '\n', ';', '=']),
                    tr!(document.mission_string_label_too_long_contains)
                );
            }
            for name in [&m.background_640, &m.background_800, &m.background_palette] {
                if !name.is_empty() {
                    filename(name)?;
                    ensure!(
                        name.len() <= 63,
                        tr!(document.loading_screen_filename_exceeds_63_bytes)
                    );
                }
            }
        }
        ensure!(
            names.contains(&self.entry.to_ascii_uppercase()),
            tr!(document.campaign_starting_mission_does_not)
        );
        for a in &self.assets {
            filename(&a.name)?;
            ensure!(
                !a.source.is_empty() && names.insert(a.name.to_ascii_uppercase()),
                tr!(document.asset_path_empty_output_name_conflicts)
            );
            ensure!(
                !matches!(
                    a.name.to_ascii_lowercase().as_str(),
                    "battlemd.ini"
                        | "missionmd.ini"
                        | "mapselmd.ini"
                        | "ra2md.csf"
                        | "config.toml"
                        | "manifest.json"
                        | "dependencies.json"
                        | "install.txt"
                ),
                tr!(document.assets_cannot_overwrite_generated_campaign)
            );
            ensure!(
                !matches!(
                    a.name
                        .rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "exe" | "dll" | "mix" | "map"
                ),
                tr!(document.standalone_data_files_published_assets)
            );
        }
        let mut labels = std::collections::BTreeSet::new();
        for (key, value) in &self.strings {
            ensure!(
                !key.is_empty() && key.len() <= 31 && key.is_ascii() && !key.contains('\0'),
                tr!(document.csf_label_contain_1_31_ascii)
            );
            ensure!(
                labels.insert(key.to_ascii_uppercase()) && !value.contains('\0'),
                tr!(document.csf_label_conflicts_another_label_text)
            );
        }
        Ok(())
    }
}

/// Select only direct destinations. MAPSELMD membership is validated by IO.
pub fn destination(
    basic: &vera20k_core::map::basic::BasicSection,
    global_zero: bool,
) -> Option<&str> {
    if basic.end_of_game == Some(true) || basic.one_time_only == Some(true) {
        return None;
    }
    if global_zero {
        basic.alt_next_scenario.as_deref()
    } else {
        basic.next_scenario.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_refuse_escape_devices_and_case_collisions() {
        for name in ["../escape.map", "C:evil.map", "NUL.wav", "a..map", "a."] {
            assert!(filename(name).is_err());
        }
        let mut p = Project {
            version: 1,
            id: "TEST".into(),
            entry: "a.map".into(),
            missions: vec![Mission {
                file: "a.map".into(),
                source: "a.map".into(),
                side: "GDI".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(p.validate().is_ok());
        p.missions.push(p.missions[0].clone());
        assert!(p.validate().is_err());
    }
}
