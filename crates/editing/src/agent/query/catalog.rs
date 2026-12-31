//! Map objects and resources, in the order presented by the document and catalog.
use super::*;
use ra2_map_assets::catalog::TerrainTemplate;
use ra2_map_document::{new_map::MAX_PLAYERS, object_properties, startup_garrison, startup_owner};
use ra2_map_mcp::spatial::ObjectSection;
use serde::Serialize;

#[derive(Serialize)]
struct ObjectRow<'a> {
    object_id: String,
    object_ref: Option<u64>,
    section: &'a str,
    type_id: String,
    cell: Option<Cell>,
    fields: Vec<String>,
    raw_bytes: &'a [u8],
    included: bool,
    writable: bool,
    source: &'static str,
}

pub(super) fn objects(
    page: &mut Page,
    document: &MapDocument,
    scene: &MapScene,
    section: Option<&str>,
    type_id: Option<&str>,
) {
    let local = document
        .record_iter()
        .map(|(id, record)| (id, record, false));
    let included = scene
        .included_record_entries()
        .map(|(id, record)| (id, record, true));
    let matches = local.chain(included).filter(|(_, record, _)| {
        section.is_none_or(|s| s == record.section)
            && type_id.is_none_or(|id| id == record.type_id())
    });
    page.extend(matches, |(id, record, included)| {
        json!(ObjectRow {
            object_id: if included {
                format!("included:{id}")
            } else {
                id.to_string()
            },
            object_ref: (!included).then_some(id),
            section: &record.section,
            type_id: record.type_id(),
            cell: record.cell(),
            fields: record.fields(),
            raw_bytes: &record.value,
            included,
            writable: !included,
            source: if included {
                "resolved_include"
            } else {
                "current_document"
            },
        })
    });
}

fn matches_name(scene: &MapScene, id: &str, filter: Option<&str>) -> bool {
    filter.is_none_or(|q| {
        id.to_lowercase().contains(q) || scene.catalog.object_name(id).to_lowercase().contains(q)
    })
}

pub(super) fn object_types(
    page: &mut Page,
    scene: &MapScene,
    section: Option<ObjectSection>,
    filter: Option<&str>,
) {
    let filter = filter.map(str::to_lowercase);
    let revision = scene.revision.id();
    for (name, ids) in &scene.catalog.object_types {
        if section.is_some_and(|s| s.name() != name) {
            continue;
        }
        let matches = ids
            .iter()
            .filter(|id| matches_name(scene, id, filter.as_deref()));
        page.extend(matches, |id| {
            json!({
                "section": name,
                "type_id": id,
                "name": scene.catalog.object_name(id),
                "footprint_offsets": placement::offsets(scene, name, id),
                "renderable": scene.sprites.get(name, id).is_some_and(|s| s.image.is_some()),
                "resource_revision": revision,
                "source": "active_resource_catalog",
            })
        });
    }
}

pub(super) fn properties(
    page: &mut Page,
    document: &MapDocument,
    scene: &MapScene,
    object_id: &str,
) -> Result<()> {
    let included = object_id.strip_prefix("included:");
    let id = included
        .unwrap_or(object_id)
        .parse::<u64>()
        .context("object_id must be a decimal identity or a returned included identity")?;
    let record = if included.is_some() {
        scene
            .included_record_entries()
            .find(|(entry, _)| *entry == id)
            .map(|(_, record)| record)
    } else {
        document.record(id)
    }
    .context("Object does not exist in this document/candidate")?;
    let values = record.fields();
    page.push(|| {
        json!({
            "key": "type_id", "value": record.type_id(),
            "writable": record.section != "Waypoints", "source": "current_document",
        })
    });
    if record.section == "Waypoints" {
        page.push(|| {
            json!({
                "key": "index", "value": record.key, "writable": true,
                "minimum": 0, "maximum": mission::schema::MAX_WAYPOINT_INDEX,
                "command": "renumber_waypoint",
            })
        });
    }
    if matches!(
        record.section.as_str(),
        "Structures" | "Units" | "Infantry" | "Aircraft"
    ) {
        let facing = if record.section == "Infantry" { 7 } else { 5 };
        page.push(|| json!({"key": "owner", "value": values.first(), "writable": true}));
        page.push(|| {
            json!({
                "key": "health", "value": values.get(2), "writable": true,
                "minimum": 0, "maximum": 256,
            })
        });
        page.push(|| {
            json!({
                "key": "facing", "value": values.get(facing), "writable": true,
                "minimum": 0, "maximum": 255, "unit": "256 directions per turn",
            })
        });
        page.push(|| json!({
            "key": "startup_owner", "value": startup_owner::get(document, record),
            "writable": startup_owner::available(document, record), "minimum": 0, "maximum": MAX_PLAYERS - 1,
        }));
    }
    if record.section == "Structures" {
        page.push(|| json!({"key": "derelict", "value": record.derelict, "writable": true}));
        page.push(|| {
            json!({
                "key": "startup_garrison", "value": startup_garrison::infantry(document, record),
                "writable": true, "source": "managed_mission_graph",
            })
        });
    }
    page.extend(object_properties::fields(&record.section), |field| {
        use object_properties::Kind;
        let (kind, min, max) = match field.kind {
            Kind::Text => ("text", None, None),
            Kind::Flag => ("flag", Some(0), Some(1)),
            Kind::Number(min, max) => ("number", Some(min), Some(max)),
        };
        json!({
            "key": field.index.to_string(), "index": field.index, "name": field.name,
            "kind": kind, "value": values.get(field.index), "minimum": min, "maximum": max,
            "writable": true,
        })
    });
    if included.is_some() {
        for field in &mut page.items {
            field["writable"] = json!(false);
            field["source"] = json!("resolved_include");
        }
    }
    Ok(())
}

#[derive(Serialize)]
struct TemplateRow {
    width: u16,
    height: u16,
    cells: Vec<Option<TemplateCell>>,
}

#[derive(Serialize)]
struct TemplateCell {
    height: u8,
    slope: u8,
    terrain: u8,
}

fn template_row(template: &TerrainTemplate) -> TemplateRow {
    let cells = template
        .cells
        .iter()
        .map(|cell| {
            cell.map(|value| TemplateCell {
                height: value.height,
                slope: value.slope,
                terrain: value.terrain,
            })
        })
        .collect();
    TemplateRow {
        width: template.width,
        height: template.height,
        cells,
    }
}

pub(super) fn templates(
    page: &mut Page,
    scene: &MapScene,
    tile_id: Option<u16>,
    filter: Option<&str>,
) {
    let filter = filter.map(str::to_lowercase);
    let revision = scene.revision.id();
    let brushes = scene.brushes.iter().filter(|brush| {
        tile_id.is_none_or(|id| brush.key.tile_id == id)
            && filter
                .as_ref()
                .is_none_or(|q| brush.label.to_lowercase().contains(q))
    });
    page.extend(brushes, |brush| {
        let key = brush.key;
        let template = scene.palette.templates.get(&(key.tile_id, key.variant));
        json!({
            "tile_id": key.tile_id, "variant": key.variant, "subtile": key.sub_tile,
            "raw": brush.raw, "label": brush.label,
            "template": template.map(template_row),
            "can_fill": fill_tools::material(scene, brush).is_ok(),
            "resource_revision": revision,
        })
    });
}

pub(super) fn materials(page: &mut Page, scene: &MapScene) {
    let brushes = scene
        .brushes
        .iter()
        .filter(|b| fill_tools::material(scene, b).is_ok());
    page.extend(brushes, |brush| {
        json!({
            "material": brush.raw, "tile_id": brush.key.tile_id, "label": brush.label,
        })
    });
}

pub(super) fn overlays(
    page: &mut Page,
    document: &MapDocument,
    scene: &MapScene,
    filter: Option<&str>,
) {
    let filter = filter.map(str::to_lowercase);
    let revision = scene.revision.id();
    let overlays = scene
        .catalog
        .overlays
        .iter()
        .enumerate()
        .filter(|(_, id)| matches_name(scene, id, filter.as_deref()));
    let mut frames = std::collections::HashMap::<&str, Vec<u8>>::new();
    for (name, frame) in scene.sprites.overlay_frames.keys() {
        frames.entry(name).or_default().push(*frame);
    }
    page.extend(overlays, |(index, id)| {
        let prepared = frames.entry(id).or_default();
        prepared.sort_unstable();
        json!({
            "type_id": id, "index": index, "name": scene.catalog.object_name(id),
            "prepared_frames": prepared, "writable": index < document.base.overlay_type_limit(),
            "resource_revision": revision,
        })
    });
}
