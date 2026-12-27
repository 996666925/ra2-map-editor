//! Lightweight, AI-first MCP tool catalog (15 cohesive tools).
//! Full per-operation parameter schemas live in `help` for progressive disclosure.
use serde_json::{Value, json};

fn obj(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": true
    })
}

fn strict_obj(properties: Value, required: &[&str]) -> Value {
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false
    })
}

fn cell() -> Value {
    json!({
        "type": "array",
        "items": {"type": "integer", "minimum": 0, "maximum": 1023},
        "minItems": 2,
        "maxItems": 2
    })
}

fn scope_schema() -> Value {
    json!({
        "description": "Target map area. Accepts shorthand string ('whole_map', 'selection', 'document') or object: {rectangle: [[x1,y1],[x2,y2]]}, {cells: [[x,y],...]}, {polygon: [[x,y],...]}, {path: [[x,y],...]}. Defaults to 'whole_map' if omitted.",
        "oneOf": [
            {"type": "string", "enum": ["whole_map", "selection", "document"]},
            {
                "type": "object",
                "properties": {
                    "kind": {"type": "string", "enum": ["selection", "cells", "rectangle", "polygon", "path", "whole_map", "document"]},
                    "rectangle": {"type": "array", "items": cell(), "minItems": 2, "maxItems": 2},
                    "cells": {"type": "array", "items": cell(), "maxItems": 4096},
                    "polygon": {"type": "array", "items": cell(), "minItems": 3, "maxItems": 256},
                    "path": {"type": "array", "items": cell(), "minItems": 2, "maxItems": 256}
                },
                "additionalProperties": false
            }
        ]
    })
}

fn edit_common_props(default_scope_policy: &str, op_list: &str) -> Value {
    json!({
        "op": {"type": "string", "description": format!("Single operation name ({op_list}). Put its fields at top level, or pass an `operations` array instead. Operations with their own mode/scope/label fields must use the array to keep these separate from tool options.")},
        "operations": {
            "type": "array",
            "items": {"type": "object"},
            "minItems": 1,
            "maxItems": 64,
            "description": format!("Batch of operations executed in one undo step. Each item has `op` ({op_list}) plus its fields.")
        },
        "mode": {"type": "string", "enum": ["apply", "preview"], "default": "apply", "description": "'apply' (default) commits immediately; 'preview' stages a candidate and returns preview_id."},
        "parent_preview_id": {"type": "string", "description": "Optional preview_id to continue building on top of a prior preview."},
        "label": {"type": "string", "maxLength": 120, "description": "Optional undo history label."},
        "scope_policy": {"type": "string", "enum": ["expand", "strict"], "default": default_scope_policy, "description": "Whether planner side-effects (AutoLAT, cliff edges, mirror) may touch cells outside scope."},
        "protection_policy": {"type": "string", "enum": ["preserve_mission", "allow_mission"], "default": "preserve_mission", "description": "Set 'allow_mission' to allow editing mission-protected objects/cells."}
    })
}

pub fn tools() -> Vec<Value> {
    let mut terrain_props =
        edit_common_props("expand", &crate::help::list_ops("terrain").join(", "));
    terrain_props["scope"] = scope_schema();
    let sketch = crate::tools::sketch_apply_schema();
    for key in ["sketch_id", "materials"] {
        terrain_props[key] = sketch["properties"][key].clone();
    }

    let mut object_props =
        edit_common_props("strict", &crate::help::list_ops("objects").join(", "));
    object_props["scope"] = scope_schema();

    let mut region_props =
        edit_common_props("expand", "copy, move, mirror, delete, paste, ice_growth");
    region_props["scope"] = scope_schema();

    let settings_props = edit_common_props("strict", &crate::help::list_ops("settings").join(", "));

    let mut mission_props =
        edit_common_props("strict", &crate::help::list_ops("mission").join(", "));
    mission_props["offset"] = json!({"type": "integer", "minimum": 0, "description": "Pagination offset for library_list / graph_state."});

    let ui_props = edit_common_props("strict", &crate::help::list_ops("ui").join(", "));

    let defs: Vec<(&str, &str, Value, bool)> = vec![
        (
            "help",
            "Get exact operation schemas, parameter specs, examples, and RA2 map authoring guides on demand. Call this whenever you need the exact fields for an operation instead of guessing.",
            strict_obj(
                json!({
                    "topic": {
                        "type": "string",
                        "enum": ["overview", "coordinates", "query", "terrain", "objects", "region", "settings", "mission", "ui", "document", "files", "view", "playtest", "extension", "composition", "capabilities"],
                        "default": "overview",
                        "description": "Help topic to read."
                    },
                    "op": {"type": "string", "description": "Optional specific operation name (e.g. 'plateau', 'cliff_polyline', 'scatter', 'new_blank') to get its exact JSON schema."},
                    "query": {"type": "string", "description": "Optional keyword filter when topic='capabilities'."}
                }),
                &[],
            ),
            true,
        ),
        (
            "get_editor_state",
            "Get the running editor state: open map info, authoritative RA2 diamond geometry (boundary formula & playable bounds), current selection, busy flags, undo/redo availability, and active editor instances. Call this first.",
            strict_obj(
                json!({
                    "instance_id": {"type": "string", "description": "Optional editor instance_id to bind when multiple editors are running."},
                    "list_sessions": {"type": "boolean", "default": false, "description": "If true, also return all running local editor instances."}
                }),
                &[],
            ),
            true,
        ),
        (
            "query_map",
            "Read map data or a preview_id. For AI terrain art use kind=sketch for the live color mask PNG, region legend with land/water surface, cliffs.region_ids requiring separate vertical wall PNGs, bridge spans and brief. For terrain, start with terrain_catalog to discover current-resource capabilities and material_ref/template_ref, inspect terrain_details, and request terrain_atlas for a numbered PNG. Call help(topic='query', op='<kind>') for kind-specific fields.",
            obj(
                json!({
                    "kind": {
                        "type": "string",
                        "enum": [
                            "sketch", "cells", "terrain_materials", "terrain_templates", "terrain_catalog", "terrain_details", "terrain_atlas", "overlay_types",
                            "object_types", "object_properties", "objects",
                            "map_settings", "room_options", "production", "base_nodes", "information_fields",
                            "ini_sections", "ini_fields", "ini_entries",
                            "mission_definitions", "mission_fields", "mission_references", "mission_diagnostics",
                            "script_opcodes", "mission_opcodes", "trigger_colors", "trigger_markers",
                            "mission_package_export", "mission_package_preview", "mission_template_preview",
                            "tunnels", "tunnel_art_families",
                            "map_ui_tree", "map_ui_art", "map_ui_geometry",
                            "symmetry_mapping", "recoveries"
                        ],
                        "description": "What to query. Use 'cells' to inspect objects and terrain inside `scope`."
                    },
                    "region_id":{"type":"string","description":"Sketch only. Isolate a returned legend region."},
                    "sketch_id":{"type":"string","description":"Sketch only. Require the same draft as the previous read."},
                    "scope": scope_schema(),
                    "preview_id": {"type": "string", "description": "Optional preview_id to inspect instead of the live map. Read scope may cover any valid map cells; it defaults to whole_map and is independent of the edit scope."},
                    "offset": {"type": "integer", "minimum": 0, "default": 0},
                    "limit": {"type": "integer", "minimum": 1, "maximum": 100, "default": 50}
                }),
                &["kind"],
            ),
            true,
        ),
        (
            "render_map",
            "Render a PNG image of a logical cell rectangle on the current map (or a preview_id) and return it directly.",
            strict_obj(
                json!({
                    "rectangle": {
                        "type": "array",
                        "items": cell(),
                        "minItems": 2,
                        "maxItems": 2,
                        "description": "[[x1,y1],[x2,y2]] inclusive logical cell rectangle to render."
                    },
                    "preview_id": {"type": "string", "description": "Optional preview_id to render instead of the live map."}
                }),
                &["rectangle"],
            ),
            true,
        ),
        (
            "edit_terrain",
            "Use apply_sketch alone to place generated materials with blended edges, shorelines, elevations, four-level cliffs with new cliff_source art, ramps and native bridges while retaining waypoint records. Edit terrain, cliffs, plateaus, ramps, bridges, roads, water, ice, overlays, resources, tunnels, or erase. New enclosed high ground: use `plateau` (scope=interior) or ONE closed `cliff_polyline` (repeat first vertex, high_left=false for CW) — both build edges AND fill interior to base+4. Default mode='apply', scope_policy='expand'. Call help(topic='terrain', op=...) for exact op fields.",
            obj(terrain_props, &[]),
            false,
        ),
        (
            "edit_objects",
            "Place, scatter, brush, move, patch, delete, or renumber objects (Structures/Units/Infantry/Aircraft/Terrain/Smudge) and waypoints. Query `object_types` first to verify type IDs. Default mode='apply'. Call help(topic='objects', op=...) for exact op fields.",
            obj(object_props, &[]),
            false,
        ),
        (
            "edit_region",
            "Copy, move, mirror, delete, paste clipboard, or toggle ice growth across a map region. Default mode='apply', scope_policy='expand'. Call help(topic='region', op=...) for exact op fields.",
            obj(region_props, &[]),
            false,
        ),
        (
            "edit_map_settings",
            "Edit map settings, room options, production, player slots (2..120), base nodes, and INI sections/entries. Default mode='apply'. Call help(topic='settings', op=...) for exact op fields.",
            obj(settings_props, &[]),
            false,
        ),
        (
            "edit_mission",
            "Edit mission triggers, scripts, teams, task forces, houses, local variables, cell tags, and mission templates/packages; also manages the mission template library (library_list/library_save_current/library_delete) and trigger graph (graph_state/graph_edit). Call help(topic='mission', op=...) for exact op fields.",
            obj(mission_props, &[]),
            false,
        ),
        (
            "edit_ui",
            "Edit VeraUI widgets/layouts and control the VeraUI artboard view (view_state, view_edit, view_image). Anchor INI key is `Hold` (not Anchor). Call help(topic='ui', op=...) for exact op fields.",
            obj(ui_props, &[]),
            false,
        ),
        (
            "manage_document",
            "Manage map documents, resize/crop, history, random-map drafts, and previews. Automatically handles async preparation and polling. Ops: new_blank, new_random, open, reload, restore_recovery, close, resize, undo, redo, random_draft_state, random_draft_edit, apply_preview, discard_preview, preview_status. Call help(topic='document', op=...) for exact op fields.",
            obj(
                json!({
                    "op": {
                        "type": "string",
                        "enum": [
                            "new_blank", "new_random", "open", "reload", "restore_recovery", "close",
                            "resize",
                            "undo", "redo",
                            "random_draft_state", "random_draft_edit",
                            "apply_preview", "discard_preview", "preview_status",
                            "job_status", "job_cancel", "job_release"
                        ]
                    },
                    "mode": {"type": "string", "enum": ["apply", "preview"], "default": "apply"},
                    "dirty_policy": {"type": "string", "enum": ["reject", "discard"], "default": "reject", "description": "Set 'discard' to allow replacing/closing a map with unsaved edits."},
                    "preview_id": {"type": "string", "description": "Target preview_id for apply_preview / discard_preview / preview_status."},
                    "reference": {"type": "string", "minLength": 1, "maxLength": 256, "description": "Job, plan, or request ID returned by a previous call; used by job_status/job_cancel/job_release."},
                    "verbosity": {"type": "string", "enum": ["summary", "full"], "default": "summary"},
                    "result_page": crate::response::page_schema()
                }),
                &["op"],
            ),
            false,
        ),
        (
            "save_or_export",
            "Save the current map or export files in one atomic step (automatically prepares, polls, and writes). Ops: save_map, export_hd_preview, import_ui_png, export_loaded_original, export_preview_pack.",
            obj(
                json!({
                    "op": {
                        "type": "string",
                        "enum": ["save_map", "export_hd_preview", "import_ui_png", "export_loaded_original", "export_preview_pack"]
                    },
                    "path": {"type": "string", "description": "Destination file path (required except for import_ui_png)."},
                    "source": {"type": "string", "description": "Source image path for import_ui_png (PNG, APNG, JPEG, BMP, WebP, GIF, TIFF, ICO or PCX)."},
                    "engine": {"type": "string", "description": "VERA renderer executable path (for export_hd_preview)."},
                    "overwrite": {"type": "string", "enum": ["deny", "if_unchanged"], "default": "if_unchanged", "description": "Overwrite policy for destination path."}
                }),
                &["op"],
            ),
            false,
        ),
        (
            "validate_and_playtest",
            "Validate the current map (or preview_id) and configure/prepare/launch/control playtests. Automatically polls async validation and preparation and returns full reports. Ops: validate, playtest_state, playtest_edit, playtest_prepare, playtest_run, playtest_control. Call help(topic='playtest') for exact fields.",
            obj(
                json!({
                    "op": {
                        "type": "string",
                        "enum": ["validate", "playtest_state", "playtest_edit", "playtest_prepare", "playtest_run", "playtest_control", "validation_report", "playtest_report"]
                    },
                    "preview_id": {"type": "string", "description": "Optional preview_id for validate."},
                    "strict": {"type": "boolean", "default": false, "description": "Strict validation mode."},
                    "dependencies": {"type": "boolean", "default": true, "description": "Check map asset dependencies during validate."}
                }),
                &["op"],
            ),
            false,
        ),
        (
            "editor_view",
            "Read/control the editor canvas (camera, selection, active tool, materials, clipboard, terrain_path/tunnel drafts) and the multi-layer composition workspace. Ops: view_state, view_edit, composition_state, composition_edit. Call help(topic='view') or help(topic='composition') for exact fields.",
            obj(
                json!({
                    "op": {
                        "type": "string",
                        "enum": ["view_state", "view_edit", "composition_state", "composition_edit"]
                    }
                }),
                &["op"],
            ),
            false,
        ),
        (
            "wasm_extension",
            "Manage WASM map extensions: inspect state, create/open/check/build projects, validate/import/export/remove modules, and control file watchers. Automatically polls builds/checks and returns full reports. Ops: state, project_create, project_open, project_check, project_build, project_open_vscode, module_validate, module_import, module_export, module_remove, watch_start, watch_stop, watch_reimport, watch_dismiss.",
            obj(
                json!({
                    "op": {
                        "type": "string",
                        "enum": [
                            "state", "report", "project_create", "project_open", "project_check", "project_build", "project_open_vscode",
                            "module_validate", "module_import", "module_export", "module_remove",
                            "watch_start", "watch_stop", "watch_reimport", "watch_dismiss"
                        ]
                    }
                }),
                &["op"],
            ),
            false,
        ),
    ];

    defs.into_iter()
        .map(|(name, description, input, read_only)| {
            json!({
                "name": name,
                "description": description,
                "inputSchema": input,
                "annotations": {"readOnlyHint": read_only}
            })
        })
        .collect()
}
