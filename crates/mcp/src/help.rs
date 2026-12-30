//! On-demand schemas, authoring guides, and self-healing error hints for the 15-tool MCP surface.
use crate::{catalog, contracts, domains, spatial};
use rmcp::schemars::JsonSchema;
use serde_json::{Value, json};

pub fn instructions() -> String {
    concat!(
        "RA2 Map Editor MCP Server (15 tools). ",
        "Workflow: 1) Call `get_editor_state` first to see the open map and its diamond geometry. ",
        "For terrain image generation, query_map(kind='sketch') reads the live semantic mask, descriptions and art direction. Use region_id with sketch_id for isolated masks. For direct placement, generate original seamless top-down textures per legend.surface without baked borders and call edit_terrain(op=apply_sketch) with the sketch_id and all visible Ground materials. For each cliffs.region_ids entry generate a separate seamless front-facing rock wall PNG as cliff_source. Keep walls out of ground source. Four-level steps use new wall tiles automatically. Visible bridges are applied automatically (materials=[] for bridges alone). Never remove waypoints to place terrain. ",
        "2) Use `query_map(kind='terrain_catalog')` for current terrain capabilities and references; terrain_details explains usage and terrain_atlas shows numbered template images. Inspect cells, object types, or settings before editing. ",
        "3) Call `edit_terrain`, `edit_objects`, `edit_region`, `edit_map_settings`, `edit_mission`, or `edit_ui` directly — ",
        "contexts, request IDs, and async polling are handled automatically. ",
        "4) Whenever you are unsure of an operation's exact fields, call `help(topic=..., op=...)` instead of guessing. ",
        "Key rules: RA2 `Size` is a diamond (not a rectangle); follow `map.geometry.boundary` and `cell_grid_side`. ",
        "For enclosed high ground, use `edit_terrain` with `op='plateau'` (scope=interior) or ONE closed `cliff_polyline` (repeat first vertex, high_left=false for CW) — ",
        "both build cliff edges and fill interior to base+4 in one step."
    )
    .to_owned()
}

pub fn query(arguments: &Value) -> Value {
    let topic = arguments["topic"].as_str().unwrap_or("overview");
    let op = arguments["op"].as_str();

    if topic == "capabilities" {
        let filter = arguments["query"]
            .as_str()
            .unwrap_or_default()
            .to_lowercase();
        let tools: Vec<Value> = catalog::tools()
            .into_iter()
            .filter(|tool| {
                filter.is_empty()
                    || tool["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&filter)
                    || tool["description"]
                        .as_str()
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&filter)
            })
            .map(|tool| {
                let name = tool["name"].as_str().unwrap_or_default();
                let topic_name = tool_to_topic(name);
                let ops = list_ops(topic_name);
                json!({
                    "tool": name,
                    "description": tool["description"],
                    "read_only": tool["annotations"]["readOnlyHint"],
                    "ops": ops,
                })
            })
            .collect();
        return json!({
            "topic": "capabilities",
            "query": filter,
            "total": tools.len(),
            "tools": tools,
            "tip": "Call help(topic='<domain>', op='<op_name>') to get the exact JSON schema for any operation."
        });
    }

    if let Some(op_name) = op {
        if let Some(op_schema) = find_op_schema(topic, op_name) {
            return json!({
                "topic": topic,
                "op": op_name,
                "schema": op_schema,
                "example": op_example(topic, op_name),
                "example_note": "Static schema illustration; IDs and coordinates are not verified for the current map. Terrain references and resource-checked usage come from query_map(kind='terrain_catalog'/'terrain_details')."
            });
        }
        return json!({
            "topic": topic,
            "op": op_name,
            "warning": format!("No exact schema found for op '{op_name}' under topic '{topic}'."),
            "available_ops": list_ops(topic)
        });
    }

    match topic {
        "overview" => json!({
            "topic": "overview",
            "quick_start": [
                "1. Call get_editor_state() to inspect the open map, diamond geometry, and selection.",
                "2. Call query_map(kind='terrain_catalog') for current-resource terrain capabilities; use view='materials' for material_ref, terrain_details for anchors, terrain_atlas for appearance. Query object_types or cells as needed.",
                "3. Call edit_* tools with `op` + fields (or `operations: [...]`). Default mode is 'apply'; pass mode='preview' to stage without committing.",
                "4. Call render_map(rectangle=[[x1,y1],[x2,y2]]) to visually inspect your work.",
                "5. Call validate_and_playtest(op='validate') and save_or_export(op='save_map', path=...) to verify and save."
            ],
            "tips": [
                "You never need to manage context_id, request_id, or poll async jobs manually.",
                "Pass `scope` inline as 'whole_map', 'selection', {rectangle: [[x1,y1],[x2,y2]]}, {cells: [...]}, {polygon: [...]}, or {path: [...]}.",
                "Call help(topic='<domain>', op='<op_name>') to get the exact JSON schema and example for any operation."
            ],
            "topics": ["coordinates", "terrain", "objects", "region", "settings", "mission", "ui", "document", "files", "view", "playtest", "extension", "composition", "capabilities"]
        }),
        "coordinates" => json!({
            "topic": "coordinates",
            "summary": "RA2 maps use isometric logical cells [x, y]. The playable area (`Size`) is a diamond, NOT a rectangle [0..width) x [0..height).",
            "rule": "A logical cell [x, y] is playable iff: x + y > width, x + y <= width + 2*height, x - y < width, y - x < width, and 0 <= x,y < cell_grid_side.",
            "scope_formats": {
                "shorthand": "'whole_map' | 'selection' | 'document'",
                "rectangle": {"rectangle": [[40, 40], [60, 60]]},
                "cells": {"cells": [[40, 40], [41, 40]]},
                "polygon": {"polygon": [[40, 40], [60, 40], [60, 60], [40, 60]]},
                "path": {"path": [[40, 40], [60, 40]]}
            },
            "note": "Always read map.geometry from get_editor_state(). scope.bounds is only the enclosing bounding box, so its corners may lie outside the playable diamond."
        }),
        "terrain" => json!({
            "topic": "terrain",
            "tool": "edit_terrain",
            "discovery": {
                "start": {"kind":"terrain_catalog"},
                "materials": {"kind":"terrain_catalog","view":"materials","for_operation":"ground"},
                "details":"query_map(kind='terrain_details', reference=<returned material_ref or template_ref>)",
                "appearance":"query_map(kind='terrain_atlas', references=[<returned refs>]); 1..24 complete templates, one numbered PNG",
                "geometry":"query_map(kind='terrain_atlas', references=[<returned refs>], mode='geometry'); logical grid, holes, default anchor, relative heights and slope markers. Read terrain_details for exact values.",
                "references":"ground/ground_fill accept material_ref instead of material; stamp accepts template_ref instead of tile_id/variant. Copy references unchanged; they expire on resource/theater changes.",
                "placement":"Support and appearance are not placement validation. Use mode='preview', inspect, then apply the same preview.",
                "continuation":"For edits on a candidate pass parent_preview_id; preview_id is for query_map/render_map and preview lifecycle operations. For example, create a plateau preview, then create a ramp preview with parent_preview_id set to that plateau preview.",
                "paging":"Pass catalog_ref on subsequent catalog pages. Default 12 entries, maximum 24. Classification provenance is separate from actual tool support."
            },
            "guidance": {
                "cliff_and_plateau": crate::tools::CLIFF_AUTHORING_GUIDANCE,
                "ground": crate::tools::GROUND_AUTHORING_GUIDANCE
            },
            "available_ops": list_ops("terrain"),
            "examples": [
                {"op": "plateau", "scope": {"rectangle": [[40, 40], [64, 64]]}, "base": 4, "cut": false},
                {"op": "cliff_polyline", "scope": {"rectangle": [[40, 40], [64, 64]]}, "path": [[40, 40], [64, 40], [64, 64], [40, 64], [40, 40]], "base": 4, "high_left": false},
                {"op": "ground", "scope": {"rectangle": [[40, 40], [60, 60]]}, "material": 1, "auto_lat": true},
                {"op": "resources", "scope": {"rectangle": [[44, 44], [52, 52]]}, "resource": "ore", "quantity": {"mode": "count", "count": 25}}
            ],
            "tip": "Examples below illustrate schema only; numeric IDs and coordinates are not verified for your map. Use terrain_catalog and its returned references. Call help(topic='terrain', op='<name>') for exact fields."
        }),
        "objects" => json!({
            "topic": "objects",
            "tool": "edit_objects",
            "available_ops": list_ops("objects"),
            "examples": [
                {"op": "place", "scope": {"rectangle": [[45, 45], [55, 55]]}, "section": "Structures", "type_id": "GAPOWR", "cell": [50, 50], "owner": "Americans"},
                {"op": "scatter", "scope": {"rectangle": [[40, 40], [60, 60]]}, "section": "Terrain", "types": ["TREE01"], "count": 20, "spacing": 2, "seed": 7},
                {"op": "waypoint", "scope": "whole_map", "index": 0, "cell": [50, 50]}
            ],
            "tip": "Query object_types via query_map(kind='object_types', section='Structures') before placing."
        }),
        "region" => json!({
            "topic": "region",
            "tool": "edit_region",
            "available_ops": list_ops("region"),
            "examples": [
                {"op": "mirror", "scope": {"rectangle": [[20, 20], [50, 80]]}, "axis": "horizontal", "offset": 0, "layers": {"terrain": true, "overlays": true, "structures": true}}
            ]
        }),
        "settings" => json!({
            "topic": "settings",
            "tool": "edit_map_settings",
            "available_ops": list_ops("settings"),
            "examples": [
                {"op": "players", "count": 4},
                {"op": "ini", "section": "Basic", "key": "Name", "value": {"op": "set", "value": "My Arena"}}
            ]
        }),
        "query" => json!({"topic":"query", "tool":"query_map", "available_ops":list_ops("query")}),
        "mission" => json!({
            "topic": "mission",
            "tool": "edit_mission",
            "available_ops": list_ops("mission"),
            "extra_ops": ["library_list", "library_save_current", "library_delete", "graph_state", "graph_edit"],
            "note": "Row indices start at 0; script jumps start at 1. Query mission_definitions / mission_opcodes / script_opcodes via query_map first."
        }),
        "ui" => json!({
            "topic": "ui",
            "tool": "edit_ui",
            "available_ops": list_ops("ui"),
            "extra_ops": ["view_state", "view_edit", "view_image"],
            "note": "Anchor key in INI is `Hold` (never `Anchor`). Sizes use logical game pixels. Call view_edit(operation={op:'show'}) before view_image."
        }),
        "document" => json!({
            "topic": "document",
            "tool": "manage_document",
            "available_ops": list_ops("document"),
            "examples": [
                {"op": "new_blank", "directory": "C:/RA2", "options": {"title": "Arena", "theater": "TEMPERATE", "width": 100, "height": 100, "level": 0, "players": 2}, "dirty_policy": "discard"},
                {"op": "open", "directory": "C:/RA2", "path": "C:/maps/test.map", "source": "disk", "dirty_policy": "discard"},
                {"op": "resize", "width": 120, "height": 120, "offset": [0, 0], "local": [2, 4, 116, 110], "fill_level": 0, "delete_outside": false},
                {"op": "undo"}
            ]
        }),
        "files" => json!({
            "topic": "files",
            "tool": "save_or_export",
            "available_ops": ["save_map", "export_hd_preview", "import_ui_png", "export_loaded_original", "export_preview_pack"],
            "examples": [
                {"op": "save_map", "path": "C:/maps/arena.map", "overwrite": "if_unchanged"},
                {"op": "import_ui_png", "source": "C:/art/banner.png"}
            ]
        }),
        "view" => json!({
            "topic": "view",
            "tool": "editor_view",
            "ops": ["view_state", "view_edit"],
            "view_edit_operations": list_ops("view"),
            "note": "Pass `operations: [...]` (or a single `operation: {...}`) with `op='view_edit'`."
        }),
        "composition" => json!({
            "topic": "composition",
            "tool": "editor_view",
            "ops": ["composition_state", "composition_edit"],
            "composition_operations": list_ops("composition"),
            "note": "Pass `operation: {...}` with `op='composition_edit'`. Preview auto-polls until ready."
        }),
        "playtest" => json!({
            "topic": "playtest",
            "tool": "validate_and_playtest",
            "ops": ["validate", "playtest_state", "playtest_edit", "playtest_prepare", "playtest_run", "playtest_control"],
            "control_ops": list_ops("playtest"),
            "note": "Use `playtest_run` to prepare, verify report hash, and launch in one call. Use `playtest_edit` with `patch: {...}` to update settings."
        }),
        "extension" => json!({
            "topic": "extension",
            "tool": "wasm_extension",
            "available_ops": list_ops("extension"),
            "examples": [
                {"op": "state"},
                {"op": "project_create", "path": "C:/maps/ext", "language": "typescript"},
                {"op": "project_build", "embed": true}
            ]
        }),
        _ => json!({"error": format!("Unknown help topic '{topic}'.")}),
    }
}

fn enum_variants<T: JsonSchema>() -> Vec<(String, Value)> {
    let root = contracts::schema::<T>();
    let defs = root.get("$defs").cloned().unwrap_or_else(|| json!({}));
    let variants = root
        .get("oneOf")
        .or_else(|| root.get("anyOf"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for variant in variants {
        let tag = variant["properties"]["op"]["const"]
            .as_str()
            .or_else(|| variant["properties"]["op"]["enum"][0].as_str())
            .or_else(|| variant["properties"]["kind"]["const"].as_str())
            .or_else(|| variant["properties"]["kind"]["enum"][0].as_str());
        if let Some(name) = tag {
            let mut entry = variant.clone();
            if let Some(obj) = entry.as_object_mut()
                && !defs.as_object().is_none_or(|d| d.is_empty())
            {
                obj.insert("$defs".into(), defs.clone());
            }
            out.push((name.to_owned(), entry));
        }
    }
    out
}

pub(crate) fn sketch_apply_schema() -> Value {
    let mut schema = contracts::schema::<contracts::SketchApply>();
    // The dispatcher supplies the request ID after validating the public call.
    schema["properties"]
        .as_object_mut()
        .unwrap()
        .remove("request_id");
    schema["required"]
        .as_array_mut()
        .unwrap()
        .retain(|key| key != "request_id");
    schema
}

fn topic_variants(topic: &str) -> Vec<(String, Value)> {
    match topic {
        "terrain" => {
            let mut v = enum_variants::<spatial::TerrainOperation>();
            v.push(("apply_sketch".into(), sketch_apply_schema()));
            v
        }
        "objects" => enum_variants::<spatial::ObjectOperation>(),
        "region" => enum_variants::<spatial::RegionOperation>(),
        "settings" => enum_variants::<domains::SettingsOperation>(),
        "mission" => enum_variants::<domains::MissionOperation>(),
        "ui" => enum_variants::<domains::MapUiOperation>(),
        "document" => {
            let mut v = enum_variants::<contracts::DocumentOperation>();
            v.extend(enum_variants::<contracts::StructureOperation>());
            v
        }
        "view" => enum_variants::<contracts::MapViewOperation>(),
        "composition" => enum_variants::<contracts::CompositionOperation>(),
        "playtest" => enum_variants::<contracts::PlaytestControl>(),
        "extension" => enum_variants::<contracts::ExtensionOperation>(),
        "files" => enum_variants::<contracts::FileOperation>(),
        "query" => {
            let mut queries = enum_variants::<domains::Query>();
            queries.push((
                "sketch".into(),
                contracts::schema::<contracts::SketchQuery>(),
            ));
            queries
        }
        _ => Vec::new(),
    }
}

pub fn list_ops(topic: &str) -> Vec<String> {
    let mut ops: Vec<String> = topic_variants(topic)
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let extra: &[&str] = match topic {
        "mission" => &[
            "library_list",
            "library_save_current",
            "library_delete",
            "graph_state",
            "graph_edit",
        ],
        "ui" => &["view_state", "view_edit", "view_image"],
        "document" => &[
            "undo",
            "redo",
            "random_draft_state",
            "random_draft_edit",
            "apply_preview",
            "discard_preview",
            "preview_status",
            "job_status",
            "job_cancel",
            "job_release",
        ],
        "playtest" => &[
            "validate",
            "playtest_state",
            "playtest_edit",
            "playtest_prepare",
            "playtest_run",
            "playtest_control",
            "validation_report",
            "playtest_report",
        ],
        "extension" => &["state", "report"],
        "view" => &["view_state", "view_edit"],
        "composition" => &["composition_state", "composition_edit"],
        _ => &[],
    };
    ops.extend(extra.iter().map(|op| (*op).to_owned()));
    ops
}

pub fn find_op_schema(topic: &str, op_name: &str) -> Option<Value> {
    if (topic, op_name) == ("playtest", "playtest_control") {
        let mut control = contracts::schema::<contracts::PlaytestControl>();
        if let Some(variants) = control["oneOf"].as_array_mut() {
            for variant in variants {
                if let Some(properties) = variant["properties"].as_object_mut() {
                    properties.remove("request_id");
                }
                if let Some(required) = variant["required"].as_array_mut() {
                    required.retain(|key| key != "request_id");
                }
            }
        }
        let defs = control.as_object_mut()?.remove("$defs");
        let mut schema = json!({"type":"object","additionalProperties":false,"required":["op","control"],"properties":{"op":{"type":"string","const":op_name},"control":control}});
        if let Some(defs) = defs {
            schema["$defs"] = defs;
        }
        return Some(schema);
    }
    if topic == "mission" && matches!(op_name, "library_save_current" | "library_delete") {
        let internal_op = if op_name == "library_delete" {
            "remove"
        } else {
            "save_current"
        };
        let (_, mut schema) = enum_variants::<contracts::MissionLibraryOperation>()
            .into_iter()
            .find(|(name, _)| name == internal_op)?;
        schema["properties"]
            .as_object_mut()?
            .remove("document_context_id");
        schema["properties"]["op"] = json!({"type":"string","const":op_name});
        if let Some(required) = schema["required"].as_array_mut() {
            required.retain(|key| key != "document_context_id");
        }
        return Some(schema);
    }
    if topic == "document"
        && matches!(
            op_name,
            "undo"
                | "redo"
                | "apply_preview"
                | "discard_preview"
                | "preview_status"
                | "job_status"
                | "job_cancel"
                | "job_release"
        )
    {
        let mut schema = json!({"type":"object","additionalProperties":false,"properties":{"op":{"type":"string","const":op_name}},"required":["op"]});
        let key = if op_name.starts_with("job_") {
            Some("reference")
        } else if op_name.ends_with("preview") || op_name == "preview_status" {
            Some("preview_id")
        } else {
            None
        };
        if let Some(key) = key {
            schema["properties"][key] = json!({"type":"string","minLength":1,"maxLength":256});
            schema["required"].as_array_mut()?.push(json!(key));
        }
        if op_name == "job_status" {
            schema["properties"]["verbosity"] = json!({"type":"string","enum":["summary","full"]});
            schema["properties"]["result_page"] = crate::response::page_schema();
        }
        return Some(schema);
    }
    let basic = topic_variants(topic)
        .into_iter()
        .find(|(name, _)| name == op_name)
        .map(|(_, schema)| schema);
    if basic.is_some() {
        return basic;
    }
    let internal_tool = match (topic, op_name) {
        ("mission", "library_list") => "editor_mission_library_state",
        ("mission", "graph_state") => "editor_mission_graph_state",
        ("mission", "graph_edit") => "editor_mission_graph_edit",
        ("ui", "view_state") => "editor_map_ui_view_state",
        ("ui", "view_edit") => "editor_map_ui_view_edit",
        ("ui", "view_image") => "editor_map_ui_view_image",
        ("document", "random_draft_state") => "editor_random_state",
        ("document", "random_draft_edit") => "editor_random_edit",
        ("view", "view_state") => "editor_map_view_state",
        ("view", "view_edit") => "editor_map_view_edit",
        ("composition", "composition_state") => "editor_composition_state",
        ("composition", "composition_edit") => "editor_composition_edit",
        ("playtest", "validate") => "editor_validate",
        ("playtest", "playtest_state") => "editor_playtest_state",
        ("playtest", "playtest_edit") => "editor_playtest_edit",
        ("playtest", "playtest_prepare" | "playtest_run") => "editor_playtest_prepare",
        ("playtest", "validation_report") => "editor_validation_report",
        ("playtest", "playtest_report") => "editor_playtest_report",
        ("extension", "state") => "editor_extension_state",
        ("extension", "report") => "editor_extension_report",
        _ => return None,
    };
    let mut schema = crate::tools::input_schema(internal_tool)?;
    let hidden = [
        "context_id",
        "view_context_id",
        "context_ref",
        "settings_context_id",
        "request_id",
        "candidate",
    ];
    let fields = schema.as_object_mut()?;
    let properties = fields
        .entry("properties")
        .or_insert_with(|| json!({}))
        .as_object_mut()?;
    for key in hidden {
        properties.remove(key);
    }
    properties.insert("op".into(), json!({"const":op_name,"type":"string"}));
    let required = fields
        .entry("required")
        .or_insert_with(|| json!([]))
        .as_array_mut()?;
    required.retain(|key| !hidden.contains(&key.as_str().unwrap_or_default()));
    required.push(json!("op"));
    Some(schema)
}

fn op_example(topic: &str, op_name: &str) -> Value {
    match (topic, op_name) {
        ("terrain", "apply_sketch") => {
            json!({"op":"apply_sketch","sketch_id":"<from query_map>","materials":[{"region_id":"g2","source":"D:/art/sand.png","cliff_source":"D:/art/sandstone-wall.png","land_type":"clear","repeat":4}]})
        }
        ("terrain", "plateau") => {
            json!({"op": "plateau", "scope": {"rectangle": [[40, 40], [64, 64]]}, "base": 4, "cut": false})
        }
        ("terrain", "cliff_polyline") => {
            json!({"op": "cliff_polyline", "scope": {"rectangle": [[40, 40], [64, 64]]}, "path": [[40, 40], [64, 40], [64, 64], [40, 64], [40, 40]], "base": 4, "high_left": false})
        }
        ("terrain", "ground") => {
            json!({"op": "ground", "scope": {"rectangle": [[40, 40], [60, 60]]}, "material": 1, "auto_lat": true})
        }
        ("objects", "place") => {
            json!({"op": "place", "scope": {"rectangle": [[45, 45], [55, 55]]}, "section": "Structures", "type_id": "GAPOWR", "cell": [50, 50], "owner": "Americans"})
        }
        ("objects", "scatter") => {
            json!({"op": "scatter", "scope": {"rectangle": [[40, 40], [60, 60]]}, "section": "Terrain", "types": ["TREE01"], "count": 20, "spacing": 2, "seed": 7})
        }
        ("document", "new_blank") => {
            json!({"op": "new_blank", "directory": "C:/RA2", "options": {"title": "Arena", "theater": "TEMPERATE", "width": 100, "height": 100, "level": 0, "players": 2}, "dirty_policy": "discard"})
        }
        _ => Value::Null,
    }
}

/// Validate wrapper operations without expanding the catalog sent to every model turn.
pub(crate) fn call_schema(tool: &str, op: &str) -> Option<Value> {
    let topic = match tool {
        "edit_terrain" if op == "apply_sketch" => "terrain",
        "manage_document" | "wasm_extension" | "validate_and_playtest" => tool_to_topic(tool),
        "edit_mission"
            if matches!(
                op,
                "library_list"
                    | "library_save_current"
                    | "library_delete"
                    | "graph_state"
                    | "graph_edit"
            ) =>
        {
            "mission"
        }
        "edit_ui" if matches!(op, "view_state" | "view_edit" | "view_image") => "ui",
        "editor_view" if op.starts_with("composition_") => "composition",
        "editor_view" => "view",
        _ => return None,
    };
    let mut schema = find_op_schema(topic, op)?;
    if tool == "manage_document"
        && matches!(
            op,
            "new_blank"
                | "new_random"
                | "open"
                | "reload"
                | "restore_recovery"
                | "close"
                | "resize"
        )
    {
        schema["properties"]["mode"] = json!({"type":"string","enum":["apply","preview"]});
        if op == "resize" {
            schema["properties"]["protection_policy"] =
                json!({"type":"string","enum":["preserve_mission","allow_mission"]});
            schema["properties"]["reveal"] = json!({"type":"boolean"});
        } else {
            schema["properties"]["dirty_policy"] =
                json!({"type":"string","enum":["reject","discard"]});
        }
    }
    if tool == "validate_and_playtest" && op == "validate" {
        schema["properties"]["preview_id"] = json!({"type":"string","minLength":1});
    }
    Some(schema)
}

pub fn tool_to_topic(tool: &str) -> &'static str {
    match tool {
        "edit_terrain" => "terrain",
        "edit_objects" => "objects",
        "edit_region" => "region",
        "edit_map_settings" => "settings",
        "edit_mission" => "mission",
        "edit_ui" => "ui",
        "manage_document" => "document",
        "save_or_export" => "files",
        "validate_and_playtest" => "playtest",
        "editor_view" => "view",
        "wasm_extension" => "extension",
        "query_map" => "query",
        _ => "overview",
    }
}

/// Attach actionable recovery hints and exact op schema to errors so AI can self-correct in 1 turn.
pub fn enrich_error(tool: &str, attempted_op: Option<&str>, mut value: Value) -> Value {
    let Some(err) = value.get_mut("error").and_then(Value::as_object_mut) else {
        return value;
    };
    let code = err
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let message = err
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let topic = tool_to_topic(tool);

    if let Some(recovery) = err.get_mut("recovery") {
        match recovery["tool"].as_str() {
            Some("editor_get_context") => {
                *recovery = json!({"tool":"get_editor_state","arguments":{},"instruction":"Inspect the current document and scope before submitting a new edit."});
            }
            Some("editor_job") if recovery["arguments"]["op"] == "get" => {
                *recovery = json!({"tool":"manage_document","arguments":{"op":"job_status","reference":recovery["arguments"]["reference"]}});
            }
            _ => {}
        }
    }

    let hint = match code.as_str() {
        "editor_not_running" => Some("Start the RA2 Map Editor and enable Agent access in the top-right Agent menu.".to_owned()),
        "choose_instance" => Some("Multiple editors are open. Call get_editor_state(instance_id='...') to bind one.".to_owned()),
        "no_map" => Some("No map is open. Call manage_document(op='new_blank', ...) or manage_document(op='open', ...) first.".to_owned()),
        "editor_busy" => Some("The editor is busy (loading, saving, or an interactive dialog/gesture is open). Wait briefly or call get_editor_state() to check busy flags.".to_owned()),
        "invalid_arguments" => {
            if let Some(op) = attempted_op {
                if let Some(schema) = find_op_schema(topic, op) {
                    err.insert("op_schema".into(), schema);
                }
                Some(format!("Check `op_schema` above or call help(topic='{topic}', op='{op}') for valid fields."))
            } else {
                Some(format!("Call help(topic='{topic}') to see valid operations and fields."))
            }
        }
        _ if message.contains("scope") || message.contains("outside") => {
            Some("Cells were affected outside your scope. Retry with `scope_policy='expand'` or widen `scope` (check map.geometry.boundary for valid diamond cells).".to_owned())
        }
        _ if message.contains("mission") || message.contains("protected") => {
            Some("Target touches mission-protected data. Pass `protection_policy='allow_mission'` if you intend to modify it.".to_owned())
        }
        _ if message.contains("dirty") || message.contains("unsaved") => {
            Some("The open map has unsaved changes. Pass `dirty_policy='discard'` or save first with save_or_export(op='save_map', ...).".to_owned())
        }
        _ => None,
    };

    if let Some(hint) = hint {
        err.entry("hint".to_owned()).or_insert(json!(hint));
    }
    value
}
