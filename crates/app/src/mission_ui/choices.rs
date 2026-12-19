//! Shared form candidates; pending edits, history, language and resources invalidate them.
use crate::{
    i18n::{self, tr},
    map::MapScene,
};
use eframe::egui;
use ra2_map_assets::catalog::Catalog;
use ra2_map_document::{
    document::MapDocument,
    mission::{self, Kind, schema::ParameterKind},
};
use std::{collections::BTreeMap, sync::Arc};

pub(crate) type Choices = Arc<Vec<(String, String)>>;
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Family {
    Reference(Kind),
    Waypoint(bool),
    Type(&'static str),
    Country,
}
#[derive(Clone, Default)]
struct Cache {
    catalog: Option<Arc<Catalog>>,
    definitions: Option<Arc<mission::ExternalDefinitions>>,
    language: Option<i18n::Language>,
    document: Option<(u64, u64)>,
    static_choices: BTreeMap<Family, Choices>,
    document_choices: BTreeMap<Family, Choices>,
}
impl Cache {
    fn get(
        &mut self,
        family: Family,
        doc: &MapDocument,
        catalog: &Arc<Catalog>,
        definitions: &Arc<mission::ExternalDefinitions>,
    ) -> Choices {
        let language = i18n::selected_language();
        if self.language != Some(language)
            || self
                .catalog
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, catalog))
        {
            self.static_choices.clear();
            self.document_choices.clear();
            self.language = Some(language);
            self.catalog = Some(catalog.clone());
        }
        let identity = (doc.id, doc.edit_revision());
        if self.document != Some(identity)
            || self
                .definitions
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, definitions))
        {
            self.document_choices.clear();
            self.document = Some(identity);
            self.definitions = Some(definitions.clone());
        }
        let choices = if matches!(family, Family::Type(_) | Family::Country) {
            &mut self.static_choices
        } else {
            &mut self.document_choices
        };
        choices
            .entry(family)
            .or_insert_with(|| {
                Arc::new(match family {
                    Family::Reference(kind) => definitions
                        .candidates(doc, kind)
                        .into_iter()
                        .map(|(id, fixed)| {
                            let label = if kind == Kind::Global {
                                format!("{id} · {}", doc.ini_text("EditorGlobalNames", &id))
                            } else {
                                let source = if fixed {
                                    definitions.source.as_str()
                                } else {
                                    tr!(common.map)
                                };
                                match reference_name(doc, definitions, kind, &id, fixed) {
                                    Some(name) if name != id => format!("{name} · {id} · {source}"),
                                    _ => format!("{id} · {source}"),
                                }
                            };
                            (id, label)
                        })
                        .collect(),
                    Family::Waypoint(letters) => doc
                        .record_iter()
                        .filter(|(_, record)| record.section == "Waypoints")
                        .filter_map(|(_, record)| {
                            let index = record.key.parse::<u32>().ok()?;
                            let token = if letters {
                                mission::schema::waypoint_token(index).ok()?
                            } else {
                                index.to_string()
                            };
                            Some((token.clone(), format!("{} · {token}", record.type_id())))
                        })
                        .collect(),
                    Family::Type(section) => catalog
                        .object_types
                        .iter()
                        .filter(|(kind, _)| {
                            (section.is_empty() || section == "Foot")
                                && matches!(
                                    kind.as_str(),
                                    "Infantry" | "Units" | "Aircraft" | "Structures"
                                )
                                && (section != "Foot" || kind.as_str() != "Structures")
                                || kind.as_str() == section
                        })
                        .flat_map(|(_, ids)| ids)
                        .map(|id| (id.clone(), catalog.object_label(id).into_owned()))
                        .collect(),
                    Family::Country => {
                        let mut choices: Vec<_> = catalog
                            .rules
                            .section_or_empty("Countries")
                            .registry_ids()
                            .into_iter()
                            .enumerate()
                            .map(|(index, id)| (index.to_string(), format!("{index} · {id}")))
                            .collect();
                        choices.extend([
                            (
                                "-1".into(),
                                tr!(mission.value_1_any_country_events_no_target).into(),
                            ),
                            (
                                "8997".into(),
                                tr!(mission.value_8997_keep_house_actions).into(),
                            ),
                        ]);
                        choices
                    }
                })
            })
            .clone()
    }
}

// Fixed Team/Script/TaskForce definitions currently carry IDs only. Never read a
// map section for their names: it may be an unrelated or unregistered section.
fn reference_name(
    doc: &MapDocument,
    definitions: &mission::ExternalDefinitions,
    kind: Kind,
    id: &str,
    fixed: bool,
) -> Option<String> {
    let name = if fixed {
        if kind != Kind::AiTrigger {
            return None;
        }
        let row = definitions.ai_trigger_rows.get(id).or_else(|| {
            definitions
                .ai_trigger_rows
                .iter()
                .find(|(key, _)| mission::same_id(kind, key, id))
                .map(|(_, row)| row)
        })?;
        mission::csv(row).into_iter().next()?
    } else if kind.section_definition() {
        doc.ini_text(id, "Name")
    } else {
        let column = match kind {
            Kind::Trigger => 2,
            Kind::Tag => 1,
            Kind::Variable | Kind::AiTrigger => 0,
            _ => return None,
        };
        mission::csv(&doc.ini_text(kind.registry(), id))
            .into_iter()
            .nth(column)?
    };
    let name = name.trim();
    // Missing names and damaged text must not turn a valid ID into a noisy label.
    (!name.is_empty()
        && !name.eq_ignore_ascii_case("none")
        && !name.eq_ignore_ascii_case("<none>")
        && !name.chars().any(|c| c.is_control() || c == '\u{fffd}'))
    .then(|| name.to_owned())
}

pub(crate) fn get(
    ctx: &egui::Context,
    kind: ParameterKind,
    doc: &MapDocument,
    scene: &MapScene,
) -> Choices {
    let family = match kind {
        ParameterKind::Reference(kind) => Family::Reference(kind),
        ParameterKind::Waypoint { letters } => Family::Waypoint(letters),
        ParameterKind::Type(section) => Family::Type(section),
        ParameterKind::Country => Family::Country,
        _ => return Arc::default(),
    };
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Cache>(egui::Id::unique("mission-candidates"))
            .get(family, doc, &scene.catalog, &scene.mission_definitions)
    })
}

pub(super) fn references(
    ctx: &egui::Context,
    kind: Kind,
    doc: &MapDocument,
    definitions: &Arc<mission::ExternalDefinitions>,
) -> Choices {
    ctx.data_mut(|data| {
        let cache = data.get_temp_mut_or_default::<Cache>(egui::Id::unique("mission-candidates"));
        let catalog = cache.catalog.clone().unwrap_or_default();
        cache.get(Family::Reference(kind), doc, &catalog, definitions)
    })
}

#[cfg(test)]
mod tests;
