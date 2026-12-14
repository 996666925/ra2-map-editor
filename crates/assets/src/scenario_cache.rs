//! One active scenario per Install. Compare expanded inputs, not an Arc address
//! or a hash of the physical root file that omits include dependencies.
use crate::catalog::Catalog;
use std::sync::Arc;
use vera20k_core::rules::ini_parser::IniFile;

#[derive(Clone)]
pub struct ScenarioCatalog {
    pub catalog: Arc<Catalog>,
    pub warnings: Vec<(&'static str, String)>,
}

pub(crate) struct CachedScenario {
    name: String,
    ini: IniFile,
    pub value: ScenarioCatalog,
}

impl CachedScenario {
    pub fn new(name: &str, ini: &IniFile, value: ScenarioCatalog) -> Self {
        Self {
            name: name.into(),
            ini: ini.clone(),
            value,
        }
    }

    pub fn matches(&self, name: &str, ini: &IniFile) -> bool {
        self.name == name
            && self.ini.section_names() == ini.section_names()
            // Includes are expanded before this comparison. Preserve selected
            // reader bodies and duplicate physical entry order.
            && ini.section_names().iter().all(|name| self.ini.section(name) == ini.section(name))
            && self.ini.differing_sections(ini).is_empty()
    }
}
