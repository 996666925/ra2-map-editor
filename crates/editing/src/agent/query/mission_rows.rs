use super::*;
use domains::{kind_name, mission_kind};
use ra2_map_document::base_nodes;
use ra2_map_mcp::domains::MissionKind;
use serde::Serialize;

pub(super) fn base_nodes(page: &mut Page, document: &MapDocument, house: &str) -> Result<()> {
    let nodes = base_nodes::read(document, house)?;
    page.extend(nodes.iter().enumerate(), |(index, node)| {
        let ids = base_nodes::matching_structures(document, house, node);
        json!({
            "index": index, "building": node.building, "cell": node.cell,
            "control": node.control(), "raw_bytes": node.raw,
            "matching_object_ids": ids.iter().map(u64::to_string).collect::<Vec<_>>(),
        })
    });
    Ok(())
}

#[derive(Serialize)]
struct OpcodeRow {
    opcode: i32,
    name: &'static str,
    hint: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    parameter_type: Option<i32>,
    parameters: Vec<ParameterRow>,
}

#[derive(Serialize)]
struct ParameterRow {
    index: usize,
    label: &'static str,
    kind: String,
}

pub(super) fn opcode(op: &mission::schema::Opcode, include_parameter_type: bool) -> Json {
    let parameters = op
        .parameters
        .iter()
        .map(|p| ParameterRow {
            index: p.index,
            label: p.label,
            kind: format!("{:?}", p.kind),
        })
        .collect();
    json!(OpcodeRow {
        opcode: op.id,
        name: op.name,
        hint: op.hint,
        parameter_type: include_parameter_type.then_some(op.parameter_type),
        parameters,
    })
}

pub(super) fn definitions(
    page: &mut Page,
    document: &MapDocument,
    scene: &MapScene,
    category: MissionKind,
    filter: Option<&str>,
) {
    let filter = filter.map(str::to_lowercase);
    let definitions = &scene.mission_definitions;
    let matches = definitions
        .candidates(document, mission_kind(category))
        .into_iter()
        .filter(|(id, _)| {
            filter
                .as_ref()
                .is_none_or(|q| id.to_lowercase().contains(q))
        });
    page.extend(matches, |(id, external)| {
        json!({
            "id": id, "category": category, "external": external,
            "source": if external { &definitions.source } else { "current_document" },
        })
    });
}

pub(super) fn fields(page: &mut Page, document: &MapDocument, category: MissionKind, id: &str) {
    let fields = mission::fields(document, mission_kind(category), id);
    page.extend(fields, |(key, bytes)| {
        json!({
            "key": key, "value": String::from_utf8_lossy(&bytes), "raw_bytes": bytes,
        })
    });
}

pub(super) fn references(
    page: &mut Page,
    document: &MapDocument,
    category: Option<MissionKind>,
    id: Option<&str>,
) {
    let category = category.map(mission_kind);
    let references = mission::references(document).into_iter().filter(|r| {
        category.is_none_or(|kind| r.to.0 == kind || r.from.0 == kind)
            && id.is_none_or(|id| r.from.1 == id || r.to.1 == id)
    });
    page.extend(references, |r| {
        json!({
            "from": {"category": kind_name(r.from.0), "id": r.from.1},
            "field": r.field,
            "to": {"category": kind_name(r.to.0), "id": r.to.1},
            "cell": r.cell,
        })
    });
}

pub(super) fn markers(page: &mut Page, document: &MapDocument, trigger: Option<&str>) {
    let triggers = mission::ids(document, mission::Kind::Trigger)
        .into_iter()
        .filter(|id| trigger.is_none_or(|t| t.eq_ignore_ascii_case(id)));
    page.extend(triggers, |id| {
        let marker = mission::markers::read(document, &id);
        json!({
            "trigger": id, "color": marker.color.map(|c| c.name()),
            "raw_bytes": marker.raw, "has_opaque_tail": marker.has_opaque_tail,
            "source": "editor_only_metadata",
        })
    });
}
