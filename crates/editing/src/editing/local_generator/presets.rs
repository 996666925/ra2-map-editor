use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Preset {
    name: String,
    theaters: Vec<String>,
    config: Config,
}

impl Preset {
    fn matches(&self, theater: &str) -> bool {
        self.theaters.is_empty()
            || self
                .theaters
                .iter()
                .any(|t| t.eq_ignore_ascii_case(theater))
    }
}

#[derive(Serialize, Deserialize)]
struct File {
    version: u32,
    presets: Vec<Preset>,
}

#[derive(Default)]
pub(super) struct Library {
    path: PathBuf,
    stamp: Option<Stamp>,
    entries: Vec<Preset>,
    pub name: String,
    pub selected: Option<usize>,
    pub confirm: bool,
    message: Option<String>,
    failed: bool,
}

impl Library {
    fn read(path: PathBuf) -> Result<Self> {
        let mut library = Self {
            path,
            ..Self::default()
        };
        if library.path.try_exists()? {
            let bytes = std::fs::read(&library.path)?;
            let file: File = serde_json::from_slice(&bytes)?;
            ensure!(
                file.version == 1,
                tr!(terrain.local_generator_invalid_preset)
            );
            for entry in &file.presets {
                entry.config.validate()?;
            }
            library.stamp = Some(Stamp::bytes(&bytes));
            library.entries = file.presets;
        }
        Ok(library)
    }

    fn persist(&mut self, entries: Vec<Preset>) -> Result<()> {
        let file = File {
            version: 1,
            presets: entries,
        };
        let bytes = serde_json::to_vec_pretty(&file)?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let stamp =
            crate::editor_io::write_checked_file(&self.path, &bytes, Expected::Exact(self.stamp))?;
        self.stamp = Some(stamp);
        self.entries = file.presets;
        self.confirm = false;
        Ok(())
    }

    fn save(&mut self, config: &Config, theater: &str, copy: bool) -> Result<()> {
        config.validate()?;
        let mut entries = self.entries.clone();
        let current = self.selected.filter(|_| !copy);
        let mut name = self.name.trim().to_owned();
        ensure!(
            !name.is_empty(),
            tr!(terrain.local_generator_invalid_preset)
        );
        if copy {
            let base = name.clone();
            let mut n = 2;
            while entries.iter().any(|p| p.matches(theater) && p.name == name) {
                name = format!("{base} ({n})");
                n += 1;
            }
        }
        let index = if let Some(i) = current {
            entries[i].name.clone_from(&name);
            entries[i].config = config.clone();
            i
        } else {
            entries.push(Preset {
                name: name.clone(),
                theaters: vec![theater.to_owned()],
                config: config.clone(),
            });
            entries.len() - 1
        };
        self.persist(entries)?;
        self.name = name;
        self.selected = Some(index);
        self.message = Some(tr!(terrain.local_generator_preset_saved).into());
        Ok(())
    }

    fn delete(&mut self) -> Result<()> {
        if let Some(i) = self.selected {
            let mut entries = self.entries.clone();
            entries.remove(i);
            self.persist(entries)?;
            self.selected = None;
            self.name.clear();
            self.message = None;
        }
        Ok(())
    }
}

fn starters(scene: &MapScene, limit: usize) -> Vec<Preset> {
    let mut result = Vec::new();
    let mut add = |section: &str, name: &str, chance, ids: Vec<String>| {
        if ids.is_empty() {
            return;
        }
        let mut config = Config::default();
        let group = Group::new(chance, ids);
        match section {
            "Terrain" => {
                config.terrain.push(group);
                config.clusters = true;
                config.spacing = 2;
            }
            "Overlay" => config.overlays.push(group),
            _ => config.smudges.push(group),
        }
        result.push(Preset {
            name: name.to_owned(),
            theaters: Vec::new(),
            config,
        });
    };
    let types = |section: &str, prefixes: &[&str]| {
        scene
            .catalog
            .object_types
            .get(section)
            .into_iter()
            .flatten()
            .filter(|id| {
                prefixes
                    .iter()
                    .any(|p| id.to_ascii_uppercase().starts_with(p))
            })
            .filter(|id| {
                scene
                    .sprites
                    .objects
                    .contains_key(&(section.to_owned(), (*id).clone()))
            })
            .cloned()
            .collect()
    };
    add(
        "Terrain",
        tr!(terrain.local_generator_tree_mix),
        200_000,
        types("Terrain", &["TREE"]),
    );
    add(
        "Overlay",
        tr!(terrain.local_generator_rock_mix),
        5_000,
        scene
            .catalog
            .overlays
            .iter()
            .take(limit)
            .filter(|id| {
                let rules = scene.catalog.rules.section_or_empty(id);
                (rules.read_bool("Rock", false)
                    || rules.read_bool("TerrainRock", false)
                    || id.to_ascii_uppercase().starts_with("ROCK"))
                    && scene
                        .sprites
                        .overlay_frames
                        .contains_key(&((*id).clone(), 0))
            })
            .cloned()
            .collect(),
    );
    add(
        "Smudge",
        tr!(terrain.local_generator_crater_mix),
        100_000,
        types("Smudge", &["CR", "BURN"]),
    );
    result
}

pub(super) fn controls(
    ui: &mut egui::Ui,
    state: &mut State,
    scene: &MapScene,
    root: &Path,
    limit: usize,
) {
    if state.presets.path.as_os_str().is_empty() {
        let path = root.join("terrain-generator-v1.json");
        state.presets = Library::read(path.clone()).unwrap_or_else(|error| Library {
            path,
            failed: true,
            message: Some(format!("{error:#}")),
            ..Default::default()
        });
    }
    let lib = &mut state.presets;
    let mut load = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr!(terrain.local_generator_presets));
        let title = lib.selected.map_or_else(
            || tr!(terrain.local_generator_draft).to_owned(),
            |i| {
                let saved = &lib.entries[i];
                if state.config != saved.config || saved.name != lib.name {
                    format!("{} *", saved.name)
                } else {
                    saved.name.clone()
                }
            },
        );
        egui::ComboBox::from_id_salt("terrain-presets")
            .selected_text(title)
            .show_ui(ui, |ui| {
                for (i, entry) in lib
                    .entries
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.matches(&state.theater))
                {
                    if ui
                        .selectable_label(lib.selected == Some(i), &entry.name)
                        .clicked()
                    {
                        load = Some((entry.clone(), Some(i)));
                    }
                }
                ui.separator();
                for entry in starters(scene, limit) {
                    if ui.selectable_label(false, &entry.name).clicked() {
                        load = Some((entry, None));
                    }
                }
            });
        if ui.button(tr!(common.new)).clicked() {
            load = Some((
                Preset {
                    name: String::new(),
                    theaters: Vec::new(),
                    config: Config::default(),
                },
                None,
            ));
        }
    });
    if let Some((preset, index)) = load {
        lib.message = None;
        state.load_config(preset.config, preset.name, index);
    }
    let lib = &mut state.presets;
    ui.add_enabled_ui(!lib.failed, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut lib.name)
                    .hint_text(tr!(terrain.local_generator_name))
                    .desired_width(125.),
            );
            let named = !lib.name.trim().is_empty();
            let save = ui
                .add_enabled(named, egui::Button::new(tr!(common.save)))
                .clicked();
            let copy = ui
                .add_enabled(named, egui::Button::new(tr!(terrain.local_generator_copy)))
                .clicked();
            let result = if save || copy {
                lib.save(&state.config, &state.theater, copy)
            } else if lib.confirm {
                if ui.button(tr!(common.cancel)).clicked() {
                    lib.confirm = false;
                }
                if ui.button(tr!(layout.confirm_deletion)).clicked() {
                    lib.delete()
                } else {
                    Ok(())
                }
            } else {
                if ui
                    .add_enabled(
                        lib.selected.is_some(),
                        egui::Button::new(tr!(common.delete)),
                    )
                    .clicked()
                {
                    lib.confirm = true;
                }
                Ok(())
            };
            if let Err(error) = result {
                lib.message = Some(format!("{error:#}"));
            }
        })
    });
    if let Some(message) = &lib.message {
        ui.small(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_reopens_copies_deletes_and_guards_external_changes() {
        let (editor, _, root) = crate::test_support::editor();
        let path = root.join("terrain-generator-v1.json");
        let mut lib = Library::read(path.clone()).unwrap();
        lib.name = "Test".into();
        let config = Config {
            terrain: vec![Group::new(50_000, vec!["TREE01".into()])],
            ..Default::default()
        };
        lib.save(&config, "TEMPERATE", false).unwrap();
        let mut saved = config.clone();
        saved.scale += 1;
        lib.save(&saved, "TEMPERATE", false).unwrap();
        lib.save(&saved, "TEMPERATE", true).unwrap();
        assert_eq!(lib.entries.len(), 2);
        assert_eq!(lib.name, "Test (2)");
        lib.delete().unwrap();
        let mut reopened = Library::read(path.clone()).unwrap();
        assert_eq!(reopened.entries.len(), 1);
        assert_eq!(reopened.entries[0].config, saved);
        assert!(!reopened.entries[0].matches("SNOW"));
        reopened.name = "Snow".into();
        reopened.save(&config, "SNOW", false).unwrap();
        assert!(reopened.entries[1].matches("snow"));
        assert_eq!(reopened.entries.len(), 2);
        lib.name = "Other".into();
        assert!(lib.save(&config, "SNOW", false).is_err());
        assert_eq!(Library::read(path).unwrap().entries, reopened.entries);
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}
