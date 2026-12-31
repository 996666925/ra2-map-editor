use super::*;
use ra2_map_document::{
    crate_settings, lighting, map_information, map_settings, new_map, production_settings,
    room_options,
};
use ra2_map_mcp::domains::{MapUiScreen, ProductionRestriction};
use ra2_map_ui::map_ui_layout;

pub(super) fn map(document: &MapDocument) -> Json {
    let header = &document.base.header;
    json!({
        "size": [header.width, header.height],
        "local": map_settings::Options::from_document(document).local,
        "fill_level": header.level,
        "resize_constraints": {
            "minimum_dimension": new_map::MIN_MAP_DIMENSION,
            "maximum_dimension": new_map::MAX_MAP_DIMENSION,
            "maximum_span": new_map::MAX_MAP_SPAN,
            "local_margins": {"left": 2, "top": 2, "right": 2, "bottom": 6},
        },
        "title": document.ini_text("Basic", "Name"),
        "author": document.ini_text("Basic", "Author"),
        "starting_bases": map_settings::starting_bases(document),
        "lighting": lighting::Draft::read(document).values,
        "crates": crate_settings::Draft::read(document).values,
        "source": "current_document",
    })
}

pub(super) fn room(page: &mut Page, document: &MapDocument) {
    let draft = room_options::Draft::read(document);
    page.extend(room_options::FIELDS.iter(), |(key, label, default, min, max, boolean)| {
        json!({
            "key": key, "label": label, "engine_default": default,
            "minimum": min, "maximum": max, "boolean": boolean,
            "default": draft.defaults.get(*key).copied().flatten(),
            "forced": draft.forced.get(*key).copied().flatten(),
            "inherit_value": null,
            "units": if *key == "GameSpeed" { "0=fastest, 6=slowest" } else { "semantic_value" },
        })
    });
}

pub(super) fn ui_tree(page: &mut Page, document: &MapDocument) {
    let draft = map_ui_layout::Draft::read(document);
    page.extend(&draft.parts, |part| {
        let fields = part
            .fields
            .iter()
            .map(|(key, value)| json!({"key": key, "value": value}))
            .collect::<Vec<_>>();
        json!({
            "name": part.name, "parent": part.parent, "children": part.children,
            "fields": fields,
            "root_index": draft.roots.iter().position(|r| r.eq_ignore_ascii_case(&part.name)),
            "source": "current_document",
        })
    });
}

pub(super) fn ui_art(page: &mut Page, scene: &MapScene) {
    if let Some(choices) = scene.mission_resources.choices.get("UiArt") {
        page.extend(
            choices,
            |(name, source)| json!({"name": name, "source": source}),
        );
    }
}

pub(super) fn ui_geometry(
    page: &mut Page,
    document: &MapDocument,
    screen: MapUiScreen,
) -> Result<()> {
    ensure!(
        (320..=7680).contains(&screen.width) && (200..=4320).contains(&screen.height),
        "Invalid virtual screen size"
    );
    let draft = map_ui_layout::Draft::read(document);
    page.extend(&draft.parts, |part| {
        let size = draft.geometry_size(&part.name);
        let rect = draft.geometry_rect(&part.name, screen.pixels());
        let hold = part
            .fields
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case("Hold"))
            .map_or("TopLeft", |(_, value)| value.as_str());
        json!({
            "name": part.name, "parent": part.parent, "hold": hold, "screen": screen,
            "units": "logical_game_pixels",
            "size": size.as_ref().ok(), "rect": rect.as_ref().ok(), "available": rect.is_ok(),
            "reason": rect.err().map(|e| e.to_string()),
            "measurement": "explicit_dimensions_only", "engine_font_or_dynamic_preview": false,
        })
    });
    Ok(())
}

pub(super) fn information(page: &mut Page, document: &MapDocument) {
    use map_information::Kind;
    let draft = map_information::Draft::read(document);
    page.extend(map_information::FIELDS.iter(), |field| {
        let constraint = match field.kind {
            Kind::Boolean => json!({"kind": "boolean"}),
            Kind::Integer(min, max) => json!({"kind": "integer", "minimum": min, "maximum": max}),
            Kind::Fraction => json!({"kind": "fraction"}),
            Kind::Text(max) => json!({"kind": "text", "max_length": max}),
            Kind::Briefing => json!({"kind": "briefing"}),
            Kind::Speed => json!({"kind": "speed"}),
            Kind::Choice(options) => json!({"kind": "choice", "options": options}),
            Kind::Units => json!({"kind": "csv", "items": "type_id", "max_bytes": 510 - field.key.len()}),
            Kind::Limits => json!({
                "kind": "csv", "items": "integer", "minimum": -1, "max_bytes": 510 - field.key.len(),
            }),
            Kind::NonNegativeNumber => json!({"kind": "number", "minimum": 0}),
        };
        json!({
            "section": field.section, "key": field.key, "label": field.label,
            "group": format!("{:?}", field.group), "snow_only": field.snow_only,
            "constraint": constraint, "value": draft.values.get(&(field.section, field.key)),
        })
    });
}

pub(super) fn production(page: &mut Page, document: &MapDocument, scene: &MapScene) {
    use production_settings::Restriction;
    let disabled = production_settings::read(document);
    page.extend(Restriction::ALL.iter(), |r| {
        let restriction = match r {
            Restriction::Air => ProductionRestriction::Air,
            Restriction::Naval => ProductionRestriction::Naval,
            Restriction::Land => ProductionRestriction::Land,
            Restriction::Infantry => ProductionRestriction::Infantry,
            Restriction::Buildings => ProductionRestriction::Buildings,
            Restriction::Defenses => ProductionRestriction::Defenses,
            Restriction::SuperweaponBuildings => ProductionRestriction::SuperweaponBuildings,
            Restriction::Spies => ProductionRestriction::Spies,
            Restriction::StolenTech => ProductionRestriction::StolenTech,
        };
        let affected = scene
            .catalog
            .production_inventory
            .as_ref()
            .map(|inventory| {
                inventory
                    .iter()
                    .filter(|(_, groups)| groups.contains(r))
                    .map(|(id, _)| id)
                    .collect::<Vec<_>>()
            });
        json!({
            "restriction": restriction, "label": r.label(),
            "disabled": disabled.contains(r), "affected_types": affected,
        })
    });
}

pub(super) fn ini_fields(page: &mut Page, document: &MapDocument, section: &str) {
    page.extend(document.ini_entries(section), |(target, key, value)| {
        json!({
            "key": key, "value": String::from_utf8_lossy(&value), "raw_bytes": value,
            "physical_target": format!("{target:?}"),
        })
    });
}

pub(super) fn ini_entries(page: &mut Page, document: &MapDocument, section: &str) {
    let entries = document.physical_ini_entries(section);
    let source = domains::ini_source_sha256(document);
    let repeated = domains::ini_repeated_section(document, section);
    let ares = document.base.reads_ares;
    // Duplicates on other pages still affect which value the game reads.
    let mut counts = BTreeMap::new();
    let mut effective = BTreeMap::new();
    for (target, key, bytes) in &entries {
        *counts.entry(key).or_insert(0usize) += 1;
        if !bytes.is_empty() {
            if ares {
                effective.insert(key, target);
            } else {
                effective.entry(key).or_insert(target);
            }
        }
    }
    page.extend(&entries, |(target, key, bytes)| {
        let permission = domains::check_ini_edit(document, section, key);
        json!({
            "target": domains::ini_target(&source, section, key, target),
            "section": section, "key": key, "raw_bytes": bytes,
            "value": String::from_utf8_lossy(bytes),
            "effective": effective.get(key).copied() == Some(target),
            "effective_source": "document_logical_reader",
            "native_effective_ambiguous": repeated || !ares && counts[key] > 1,
            "dialect": if ares { "ares" } else { "vanilla" },
            "writable": permission.is_ok(),
            "write_blocker": permission.err().map(|error| error.to_string()),
        })
    });
}
