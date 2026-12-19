//! Bind the shared message catalog to the current editor window.
use eframe::egui;
pub use ra2_map_i18n::{
    LANGUAGES, Language, LanguageInfo, LanguageScope, LocalizedString, Message, deferred, enter,
    has_source, selected_language, source, text, tr,
};

const STORAGE_KEY: &str = "editor-language";

pub fn selected(ctx: &egui::Context) -> Language {
    ctx.data(|data| data.get_temp(egui::Id::unique(STORAGE_KEY)))
        .unwrap_or_default()
}

pub fn select(ctx: &egui::Context, language: Language) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique(STORAGE_KEY), language));
    let _language = enter(language);
    ctx.send_viewport_cmd(egui::ViewportCommand::Title(
        tr!(common.editor_title).to_owned(),
    ));
    ctx.request_repaint();
}

pub fn restore(ctx: &egui::Context, storage: Option<&dyn eframe::Storage>) {
    select(
        ctx,
        storage
            .and_then(|s| eframe::get_value(s, STORAGE_KEY))
            .unwrap_or_default(),
    );
}

pub fn save(ctx: &egui::Context, storage: &mut dyn eframe::Storage) {
    eframe::set_value(storage, STORAGE_KEY, &selected(ctx));
}

pub fn language_menu(ui: &mut egui::Ui) {
    ui.push_id("editor-language-menu", |ui| {
        ui.menu_button(tr!(common.language), |ui| {
            let mut language = selected(ui.ctx());
            for info in &LANGUAGES {
                if ui
                    .selectable_value(&mut language, info.language, info.native_name)
                    .on_hover_text(info.code)
                    .clicked()
                {
                    select(ui.ctx(), language);
                    ui.close();
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::Storage as _;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Storage(BTreeMap<String, String>);
    impl eframe::Storage for Storage {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn language_defaults_persists_and_recovers_from_unknown_or_broken_settings() {
        let ctx = egui::Context::default();
        assert_eq!(selected(&ctx), Language::Chinese);
        let mut storage = Storage::default();
        select(&ctx, Language::English);
        save(&ctx, &mut storage);
        let reopened = egui::Context::default();
        restore(&reopened, Some(&storage));
        assert_eq!(selected(&reopened), Language::English);
        // Persist stable language codes, independent of enum order or labels.
        assert!(storage.0[STORAGE_KEY].contains("en"));
        for invalid in ["\"future-language\"", "broken settings"] {
            storage.set_string(STORAGE_KEY, invalid.to_owned());
            restore(&reopened, Some(&storage));
            assert_eq!(selected(&reopened), Language::Chinese);
        }
        restore(&reopened, None);
        assert_eq!(selected(&reopened), Language::Chinese);
    }

    #[test]
    fn cached_messages_follow_the_active_language_without_reinterpreting_values() {
        let label = ra2_map_i18n::deferred!(common.waypoint_number, start = "地图{start}");
        let hint = ra2_map_i18n::deferred!(common.settings);
        assert_eq!(label.to_string(), "航点 地图{start}");
        {
            let _english = enter(Language::English);
            assert_eq!(label.to_string(), "Waypoint 地图{start}");
            assert_eq!(hint.to_string(), "Settings");
        }
        assert_eq!(hint.to_string(), "设置");
    }

    #[test]
    fn formatting_preserves_values_and_scopes_are_isolated() {
        assert_eq!(text("设置"), "设置");
        {
            let _english = enter(Language::English);
            assert_eq!(text("设置"), "Settings");
            assert_eq!(text("untranslated extension"), "untranslated extension");
            assert_eq!(tr!(common.waypoint_number, start = 12), "Waypoint 12");
            let value = "地图 {{x}} {start}";
            assert_eq!(tr!(common.log_entry, arg0 = value), format!("Log: {value}"));

            std::thread::spawn(|| assert_eq!(text("设置"), "设置"))
                .join()
                .unwrap();
            {
                let _chinese = enter(Language::Chinese);
                assert_eq!(tr!(common.waypoint_number, start = 12), "航点 12");
            }
            assert_eq!(text("设置"), "Settings");
        }
        assert_eq!(text("设置"), "设置");
    }

    #[test]
    fn registered_languages_and_schema_labels_are_available() {
        use ra2_map_document::mission::{self, Kind, schema};
        for info in &LANGUAGES {
            assert_eq!(serde_json::to_value(info.language).unwrap(), info.code);
        }
        let require = |source: &str| {
            if !source.is_ascii() {
                assert!(has_source(source), "missing: {source}");
            }
        };
        for kind in Kind::ALL {
            require(kind.label());
        }
        for severity in [
            mission::Severity::Error,
            mission::Severity::Warning,
            mission::Severity::Capability,
        ] {
            require(severity.label());
        }
        for opcode in schema::EVENTS
            .iter()
            .chain(schema::ACTIONS)
            .chain(schema::scripts::OPCODES)
            .chain(schema::ares::EVENTS)
            .chain(schema::ares::ACTIONS)
            .chain(schema::ares::ORDERS)
        {
            require(opcode.name);
            require(opcode.hint);
            for p in opcode.parameters {
                require(p.label);
                if let schema::ParameterKind::Integer { unit, .. } = p.kind {
                    require(unit);
                }
            }
        }
        for field in &ra2_map_document::crate_settings::FIELDS {
            require(field.label);
            require(field.hint);
        }
        for field in ra2_map_document::map_information::FIELDS {
            require(field.label);
        }
        for restriction in ra2_map_document::production_settings::Restriction::ALL {
            require(restriction.label());
        }
        for group in ra2_map_document::map_information::Group::ALL {
            require(group.label());
        }
        for (_, label) in ra2_map_document::new_map::THEATERS {
            require(label);
        }
        for (_, label) in ra2_map_document::ai_triggers::CONDITIONS {
            require(label);
        }
        for section in ["Structures", "Infantry", "Units", "Aircraft"] {
            for field in ra2_map_document::object_properties::fields(section) {
                require(field.name);
            }
        }
        for mode in ra2_map_scene::terrain_tools::TerrainMode::ALL {
            require(mode.name());
        }
    }
}
