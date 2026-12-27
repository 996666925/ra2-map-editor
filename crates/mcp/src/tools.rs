//! Internal editor RPC contracts. The public MCP catalog lives in `catalog`.
use crate::domains;
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::LazyLock};

pub const CLIFF_AUTHORING_GUIDANCE: &str = "悬崖/高地：新建封闭高地优先使用 edit_terrain.plateau（scope 为完整内部区域），或一条闭合的 cliff_polyline（末点重复首点，高侧朝内）。两者都一次生成崖边并将内部填到 base+4，base 是低地高度。不要拆成多条开放崖边后再用 height/height_fill 填高内部；这两个高度工具用于单独调高或修补已有地形。";

pub const GROUND_AUTHORING_GUIDANCE: &str = "铺地：矩形、四分区等限定范围使用 ground，材质先查 terrain_catalog(view='materials') 并使用 material_ref；旧 terrain_materials 数字参数仍兼容。terrain_details 解释用途，terrain_atlas 展示完整模板。ground_fill 会沿种子所在的同类连通地表扩展，scope 不会截断填充，空白地图可能整张连通。默认 strict 越界会拒绝；只有确实要填完整连通区才使用 expand。AutoLAT 可能调整相邻过渡格。";

/// Validate the exact published contract before routing or returning a receipt.
/// Schemas are local, compiled once, and cannot retrieve files or URLs.
pub fn validate(name: &str, arguments: &Value) -> Result<(), Value> {
    static VALIDATORS: LazyLock<BTreeMap<String, jsonschema::Validator>> = LazyLock::new(|| {
        all()
            .into_iter()
            .map(|tool| {
                let name = tool["name"].as_str().unwrap().to_owned();
                let validator = jsonschema::validator_for(&tool["inputSchema"])
                    .expect("published tool schema must compile");
                (name, validator)
            })
            .collect()
    });
    let validator = VALIDATORS
        .get(name)
        .ok_or_else(|| crate::failure("unknown_tool", name))?;
    validator.validate(arguments).map_err(|error| {
        json!({"error":{"code":"invalid_arguments","message":error.to_string(),"path":error.instance_path().to_string()}})
    })?;
    Ok(())
}

/// Check typed output contracts without replacing evidence of an applied effect.
pub fn validate_output(name: &str, result: &Value) -> Result<(), Value> {
    static VALIDATORS: LazyLock<BTreeMap<String, jsonschema::Validator>> = LazyLock::new(|| {
        all()
            .into_iter()
            .filter_map(|tool| {
                let name = tool["name"].as_str().unwrap();
                let schema = crate::output::schema(name)?;
                Some((
                    name.into(),
                    jsonschema::validator_for(&schema).expect("output schema compiles"),
                ))
            })
            .collect()
    });
    if let Some(validator) = VALIDATORS.get(name) {
        validator.validate(result).map_err(|error| json!({"code":"output_contract_mismatch","tool":name,"message":error.to_string(),"path":error.instance_path().to_string()}))?;
    }
    Ok(())
}

fn all() -> Vec<Value> {
    static CONTRACTS: LazyLock<Vec<Value>> = LazyLock::new(all_tools);
    CONTRACTS.clone()
}

pub(crate) fn input_schema(name: &str) -> Option<Value> {
    all()
        .into_iter()
        .find(|tool| tool["name"] == name)
        .map(|tool| tool["inputSchema"].clone())
}

fn object(properties: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":properties,"required":required,"additionalProperties":false})
}
fn text() -> Value {
    json!({"type":"string","minLength":1,"maxLength":256})
}
fn cell() -> Value {
    json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":1023},"minItems":2,"maxItems":2})
}
fn cells() -> Value {
    json!({"type":"array","items":cell(),"maxItems":4096})
}
fn scope() -> Value {
    object(
        json!({"kind":{"enum":["selection","cells","rectangle","polygon","path","whole_map","document"]},"cells":cells(),"rectangle":{"type":"array","items":cell(),"minItems":2,"maxItems":2},"polygon":{"type":"array","items":cell(),"minItems":3,"maxItems":256},"path":{"type":"array","items":cell(),"minItems":2,"maxItems":256}}),
        &[],
    )
}
fn context_schema() -> Value {
    let mut input = object(
        json!({"instance_id":text(),"scope":scope(),"candidate":crate::contracts::schema::<crate::domains::PlanIdentity>(),"refresh_context_ref":text()}),
        &[],
    );
    input["properties"]["refresh_context_ref"]["description"] = json!(
        "Refresh a retained live-map scope after revision changes. Keeps its exact cells; requires the same document. Omit scope and candidate. Does not retry an edit."
    );
    input["not"] = json!({"anyOf":[{"required":["refresh_context_ref","scope"]},{"required":["refresh_context_ref","candidate"]}]});
    input
}
fn terrain_edit_schema() -> Value {
    let mut input =
        crate::contracts::schema::<domains::EditRequest<crate::spatial::TerrainOperation>>();
    input["examples"] = json!([
        {
            "context_id":"context-for-full-plateau-interior",
            "request_id":"create-plateau",
            "mode":"apply",
            "scope_policy":"expand",
            "operations":[{"op":"plateau","base":4,"cut":false}]
        },
        {
            "context_id":"context-containing-closed-contour",
            "request_id":"create-closed-high-ground",
            "mode":"apply",
            "scope_policy":"expand",
            "operations":[{"op":"cliff_polyline","path":[[40,40],[64,40],[64,64],[40,64],[40,40]],"base":4,"high_left":false}]
        },
        {
            "context_id":"context-for-one-terrain-quadrant",
            "request_id":"paint-quadrant",
            "mode":"apply",
            "scope_policy":"strict",
            "operations":[{"op":"ground","material":1,"auto_lat":false}]
        },
        {
            "context_id":"context-covering-full-connected-ground-and-lat-edges",
            "request_id":"fill-connected-ground",
            "mode":"apply",
            "scope_policy":"strict",
            "operations":[{"op":"ground_fill","seed":[40,40],"material":1}]
        }
    ]);
    input
}

pub(crate) fn sketch_query_schema() -> Value {
    object(
        json!({
            "kind":{"const":"sketch"},
            "region_id":{"type":"string","minLength":1,"maxLength":64,"description":"Return this legend entry and its full footprint including covered cells."},
            "sketch_id":{"type":"string","minLength":1,"maxLength":128,"description":"Require the same sketch as the previous read."}
        }),
        &["kind"],
    )
}

pub(crate) fn sketch_apply_schema() -> Value {
    let mut v = object(
        json!({
            "op":{"const":"apply_sketch"},
            "mode":{"const":"apply"},
            "sketch_id":{"type":"string","minLength":1,"maxLength":128},
            "materials":{"type":"array","minItems":0,"maxItems":195,"description":"Ground only. Use [] for bridges alone. Never supply bridge PNGs.",
                "items": object(json!({
                    "region_id":{"type":"string","minLength":1,"maxLength":64},
                    "source":{"type":"string","minLength":1,"maxLength":4096,"description":"Absolute path on the editor machine to an opaque seamless top-down PNG, no baked slopes. X and Y correspond to logical map axes."},
                    "cliff_source":{"type":"string","minLength":1,"maxLength":4096,"description":"Required for each cliffs.region_ids entry. Absolute path to a separate original opaque, seamless front-facing vertical cliff texture PNG (16..4096 px per side). Match the region brief. No skyline, ground, silhouettes, borders or perspective."},
                    "land_type":{"description":"Optional. Inherit legend.surface by default (water or clear). Only land regions permit clear, rock, beach, road or rough. Water regions require water.","enum":["clear","rock","water","beach","road","rough"]},
                    "repeat":{"type":"integer","minimum":1,"maximum":8,"default":2,"description":"Texture period along each logical axis in cells."}
                }), &["region_id","source"])
            }
        }),
        &["op", "sketch_id", "materials"],
    );
    v["description"] = json!(
        "Direct apply only. Read query_map(kind=sketch) first. Supply one generated texture for each visible Ground region in one call. Blends adjacent textures and shorelines automatically. Every four-level step uses native geometry with new map-local cliff art. For each cliffs.region_ids entry generate a separate vertical wall PNG as cliff_source. Keep walls out of ground source. Do not issue separate cliff commands. Check new_cliff_tiles and cliff_cells. Places visible native bridge spans on the resulting terrain. Waypoint coordinates and IDs are preserved, including when resurfacing beneath them. Never move or delete waypoints. CellTags and tagged objects remain protected. For bridges alone use materials=[] and no new resources are created. Ground materials produce map-local TMP and PNG tiles plus resource sidecar and ramps including nearby transition cells. Edits the open saved map in one undo step. Check waypoints_on_water and preserved_waypoints for affected positions. Does not save the map. At most 512 distinct tile variants."
    );
    v
}

fn all_tools() -> Vec<Value> {
    let definitions = [
        (
            "editor_get_state",
            "Read the open document, current selection, and any blocking work. This tool also works when no map is open. Set capture_context to true to include an editing context with map.geometry and scope bounds when the editor is ready. Set instance_id only when more than one editor is running.",
            object(
                json!({"instance_id":text(),"capture_context":{"type":"boolean"},"scope":scope()}),
                &[],
            ),
            true,
        ),
        (
            "editor_apply_sketch",
            "Apply visible sketch regions, elevations, slopes and bridges while preserving waypoint records.",
            {
                let mut s = sketch_apply_schema();
                s["properties"]["request_id"] =
                    json!({"type":"string","minLength":1,"maxLength":256});
                s["required"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!("request_id"));
                s
            },
            false,
        ),
        (
            "editor_sketch",
            "Read visible sketch layers, art direction, legend and a PNG mask for agent image generation. No map edits.",
            sketch_query_schema(),
            true,
        ),
        (
            "editor_list_sessions",
            "List running local editors. The connection selects the editor automatically when only one is open. Set instance_id to choose one when several are running.",
            object(json!({}), &[]),
            true,
        ),
        (
            "editor_get_context",
            "Create a fixed context for part of the current map or for a ready candidate. To select a candidate, pass candidate={plan_id,generation:1}; its resources are captured with it, so the live map need not be open. Candidate scope defaults to the document or its descendants. Domain edit tools continue that candidate when parent is omitted; use the returned context for the new descendant. Mouse clicks and panning do not change a fixed scope. The response reports authoritative map geometry and the scope's enclosing bounds. RA2 Size width and height describe a diamond-shaped playable area, not a rectangular [0,width) x [0,height) grid. Follow map.geometry.boundary and cell_grid_side; scope.bounds is only an enclosing rectangle, so its corner cells may be outside Size.",
            context_schema(),
            true,
        ),
        (
            "map_inspect",
            "Read objects whose full footprint intersects the requested area, followed by terrain, in pages. To inspect a candidate, capture a context with candidate={plan_id,generation:1} and any valid map scope, then pass that context_ref and candidate. Read scope is independent of edit scope. Results include completeness, subcell, bridge, and protection details. Objects named included:<id> are read-only; local IDs are decimal strings. Follow next_offset until exhausted; a page or preview marked truncated is partial output, not evidence that the playable map scope ends there. Coordinates are RA2 logical cells; use map.geometry.boundary and cell_grid_side from editor_get_context because Size is diamond-shaped, and scope.bounds is only an enclosing rectangle.",
            schema::<domains::MapInspect>(),
            true,
        ),
        (
            "history_step",
            "Undo or redo only the top transaction, using the latest context and its token. The operation fails if another edit has changed the history. It will not undo unrelated work to reach an older transaction.",
            object(
                json!({"context_ref":text(),"direction":{"type":"string","enum":["undo","redo"]},"expected_token":text()}),
                &["context_ref", "direction", "expected_token"],
            ),
            false,
        ),
    ];
    let mut tools: Vec<_> = definitions.into_iter().map(|(name,description,input,read)| json!({"name":name,"description":description,"inputSchema":input,"annotations":{"readOnlyHint":read}})).collect();
    use crate::contracts::*;
    use crate::domains::*;
    use crate::spatial::*;
    for (name, description, input, read) in [
        (
            "editor_extension_state",
            "Read the current extension project, modules, and watch state without opening or changing them. The response includes extension_context_id. Job results are reported separately. Use path_offset to page through full project and source paths.",
            schema::<ExtensionState>(),
            true,
        ),
        (
            "editor_extension_edit",
            "Pass extension_context_id as context_id. operation.op supports project_create/open/check/build/open_vscode, module_validate/import/export/remove, and watch_start/stop/reimport/dismiss for WASM extension work. Builds use the installed toolchain and explicit embed settings. Imports validate all inputs before applying in one map transaction. Reimporting or dismissing a watched source requires its observed hash. Poll editor_job and read editor_extension_report for results. File changes have durable receipts; imported map modules can be undone.",
            schema::<ExtensionEdit>(),
            false,
        ),
        (
            "editor_extension_report",
            "Read the full report for a completed task in pages and verify report_sha256. A task being accepted does not mean its build or validation succeeded; check the outputs and errors. Use editor_job to check other task states.",
            schema::<ExtensionReport>(),
            true,
        ),
        (
            "editor_map_view_state",
            "Read the current view_context_id, selection, tools, materials, camera, and drafts. If an interaction is in progress, the response includes it so you can cancel it. The view is unavailable when no map is open. Clipboard text is paged with content_id and UTF-8 next_offset. This tool never reads the system clipboard.",
            crate::contracts::schema::<crate::contracts::MapViewState>(),
            true,
        ),
        (
            "editor_map_view_edit",
            "Use for canvas state and deferred gestures. For a GUI line path, send operations[].op=terrain_path with operation.op=new/configuration/path/append/truncate; read draft.id and content_id from editor_map_view_state, then submit terrain_edit.path_draft. Tunnel drafts use operations[].op=tunnel and terrain_edit.tunnel. These operations do not change map history. Read editor_map_view_state before acting on an active interaction. cancel_interaction must be the only operation in its request and reverts pending work like Escape. A terrain_path draft can change settings, replace or extend points, or truncate them; accepted road segments are retained. Other edits fail while a gesture is active. Clipboard copy/import use the editor's clipboard; region_edit.paste changes the map. Leave Paste mode before clearing the clipboard. Material and preference changes prepare gestures; query catalog IDs and supported modes first. overlay_material resets the frame, so set the frame afterward. Hidden layers are excluded from effective region layers. selection_filter combines filters with AND. pick uses current materials and tool; choose explicitly when an object is ambiguous. Selection changes do not update fixed scopes, so create a new context after changing selection. Each batch is validated atomically: Move/Clone need an object, Paste needs clipboard content, and RegionMove needs cells. Switch to Select before clearing a required selection; selection_clear uses target. Use camera_focus_cell for logical cells. World coordinates are mode pixels, not screenshot pixels. Fit requires a visible pane; zoom is egui points per world pixel. GUI symmetry settings do not affect region_edit.mirror. Retry with the original arguments and context; use the latest context and a new request_id for new work.",
            crate::contracts::schema::<crate::contracts::MapViewEdit>(),
            false,
        ),
        (
            "map_ui_edit",
            "Edit VeraUI using the same commands as the GUI. Use typed layout operations where possible; the generic anchor key is Hold, not Anchor. Sizes use logical game pixels. Query the tree, geometry, and map_ui_art before editing; refresh imported art before binding it. Geometry changes require explicit dimensions. Flow children can change size only, from the right or bottom. Names are case-insensitive. Deleting children requires subtree. A parent candidate is committed in one step.",
            schema::<EditRequest<MapUiOperation>>(),
            false,
        ),
        (
            "objects_edit",
            "Edit objects and waypoints using the GUI's placement and property checks. Query available types and properties first. IDs are decimal strings or @aliases for items in the current batch or parent candidate. Scatter places exactly the requested count or rejects the whole edit; it accounts for occupied cells, mission data, and complete object footprints. Brush follows the supplied path in order, skips duplicate or overlapping placements, and reports skipped items. Scope or mission violations reject the whole candidate. Set scope_policy to expand to allow effects outside the footprint or wall. Set protection_policy to allow_mission to change protected mission data. Delete and renumber operations require a reference policy.",
            schema::<EditRequest<ObjectOperation>>(),
            false,
        ),
        (
            "terrain_edit",
            "Create complete cliff terrain with the GUI planner. plateau with cut=false creates or extends high ground from the frozen scope's full interior area: it builds connected cliff edges AND fills the interior to base+4 in one operation. For an outline, use ONE cliff_polyline with its first vertex repeated at the end and the high side facing inward; it also fills the interior to base+4. base is the low/exterior height, not the top height. For path [[40,40],[64,40],[64,64],[40,64],[40,40]], high_left=false creates high ground; reversing the path requires high_left=true. An outward high side creates a pit at base-4. Only use an open path when the user wants an open cliff edge; it does not fill either side. Do not build a new enclosed plateau as separate open edges followed by height or height_fill; those tools are for standalone height edits or repairs. Repair uses cliff_repair or cliff_height_repair; cutting an existing wall uses cliff_cut_line or plateau_cut_rectangle. Only when explicit symmetry is requested, open or pit cliff paths must use the GUI draft sequence: editor_map_view_edit terrain_path new/configuration and path, editor_map_view_state to read draft.id and content_id, then terrain_edit with only {op:path_draft,source_draft_id,source_content_id}. Without symmetry, send open and pit paths directly as cliff_polyline. Coordinates are logical map cells. The edit preserves mission data unless protection_policy is allow_mission. Spatial edits require an explicit frozen context scope; use scope_policy expand when planner effects can extend outside it. For other terrain work, use the matching operation in this tool; help(topic=terrain) lists available operations. ground_fill follows connected terrain from its seed. Resource percent counts floor(eligible cells × percent / 100) after exclusions; requests over 1,000 resources or available capacity fail. resources_only preserves other overlays. Tunnel edits may bind to an unchanged GUI tunnel draft with source_draft_id; path_draft requires current draft and content identities and must be the only root operation. A parent candidate combines the exact child candidates.",
            terrain_edit_schema(),
            false,
        ),
        (
            "region_edit",
            "Paste a saved GUI clipboard, or copy, move, mirror, delete, or grow ice within the scope using the GUI's validators. For Paste, copy/import through editor_map_view_edit, read clipboard.content_id from editor_map_view_state, then pass it to region_edit with anchor as the top-left destination cell; the destination context must permit the write. Later clipboard changes do not alter an existing candidate. For mirroring, query symmetry_mapping, capture one side and any axis cells, and set scope_policy to expand if the result extends beyond the scope. Objects on the axis are not duplicated. Incomplete or unmappable templates reject the whole edit. Facing is reflected; overlay frames follow GUI copy behavior.",
            schema::<EditRequest<RegionOperation>>(),
            false,
        ),
        (
            "map_settings_edit",
            "Edit map, room, production, player slots, and advanced INI settings using the GUI's validators. context_id must match the map context_ref. players sets 2..120 slots and creates, adjusts, or removes the matching start waypoints; House mission definitions are separate and use mission_edit. Query map_settings, room_options, production, or ini_entries first as needed; ini_entries preserves duplicate physical keys and returns target/raw_bytes. ini_entry changes only that selected entry and requires its expected raw bytes. ini can optionally compare against a missing entry or supplied bytes before applying the usual format-specific behavior. Byte values are limited to 480 bytes, and protected sections remain unavailable. A parent candidate commits as one history step.",
            schema::<EditRequest<SettingsOperation>>(),
            false,
        ),
        (
            "mission_edit",
            "Edit mission definitions and references using GUI commands. Insert missing rows before instruction_set. Row indices start at zero; script jumps start at one. Library imports require the returned ID and hash. Query mission_template_preview for requirements and allocations. Packages require explicit remaps for external references, even when names match. Imported bytes are frozen once and are not reread during apply. A parent candidate combines the exact child candidates.",
            schema::<EditRequest<MissionOperation>>(),
            false,
        ),
        (
            "editor_terrain_atlas",
            "Read-only terrain appearance atlas on an image worker. Same context/candidate validation as editor_query; query.kind must be terrain_atlas with 1..24 returned references. Returns one PNG and exact panel/reference mapping. No map or history changes.",
            schema::<EditorQuery>(),
            true,
        ),
        (
            "editor_query",
            "Read map or candidate data in pages using total and next_offset. context_id must match the map context_ref; candidates share its baseline. recoveries uses application_context_id and works without an open map. query.kind follows the full schema. Reads include ini_sections/ini_fields/ini_entries (including duplicate physical keys), map_settings/room_options/production/base_nodes, mission_definitions/mission_fields/mission_references/mission_diagnostics, script_opcodes/mission_opcodes/trigger_colors/trigger_markers, object_types/object_properties/objects, terrain_templates/terrain_materials/overlay_types, tunnels/tunnel_art_families, map_ui_tree/map_ui_art/map_ui_geometry, and symmetry_mapping. Use mission_template_preview or mission_package_preview before importing; previews report requirements, external references, and allocations but do not import. Library previews require an ID and hash and do not write files. mission_package_export returns ordered base64 chunks; join them before preview/import or writing the package.",
            schema::<EditorQuery>(),
            true,
        ),
        (
            "file_prepare",
            "Prepare a map save, map image, or UI art file without writing to the destination. Poll editor_job, review the fixed target and overwrite policy, then write with file_apply. A map save includes a preview and resource sidecars. HD preview renders the current unsaved map with an explicitly selected VERA renderer. UI PNG import prepares map-local art files; bind them later with map_ui_edit. Original export preserves the bytes that were loaded. PreviewPack export requires an existing pack. File writes are not part of map undo history.",
            schema::<FilePrepare>(),
            false,
        ),
        (
            "file_apply",
            "Write prepared bytes to their fixed paths after checking file fingerprints and resources. A save may still be in progress; poll editor_job. If the result is uncertain, retry with the original arguments and request_id. Do not use a new ID.",
            schema::<FileApply>(),
            false,
        ),
        (
            "editor_job",
            "Use op=get with a plan, original request ID, or task ID to inspect retained work or its receipt. Retained plans return their current status. Poll until a terminal state; accepted means queued, not completed. Composition and batch reports exist only for the current process. Cancel/release affects only pending work or its output, not imported or applied map changes. Cancelling a candidate also invalidates descendants. Saving and committing cannot be cancelled. Undo applied changes with history_step. Cancel and release need a new request_id; retries use the original arguments and ID.",
            job_schema(),
            false,
        ),
        (
            "document_edit",
            "Create, open, reload, recover, or close a map with operation.op: new_blank, new_random, open, restore_recovery, reload, close. Use application_context_id from editor_get_state(capture_context=true). New maps need directory/options; open needs a disk path or registered MIX member. Poll edit_status: ready is not applied. Continue a ready candidate with its candidate context and domain edits, then use edit_apply on the final descendant. Disk paths must exist; archive reads do not fall back to disk. Reload uses the retained target/source. Recovery stays dirty with its original target and no undo history. Preview preserves the live map; dirty replacement needs explicit discard.",
            schema::<DocumentEdit>(),
            false,
        ),
        (
            "map_structure_edit",
            "Prepare GUI resize/translation/crop with application_context_id, not map context_ref; this is a map-changing candidate tool, not a read-only size query. Use editor_get_context for current geometry and valid logical bounds. Dirty maps need no discard. Poll edit_status/read every map_structure_report impact; affected is summary. Continue ready domain candidates or apply exact descendant as one undo step. delete_outside permits removable crops; mission coordinates additionally need allow_mission. Structural resize from sparse parent is unsupported.",
            schema::<StructureEdit>(),
            false,
        ),
        (
            "map_structure_report",
            "Read exact plan/generation impacts. offset/limit count UTF8 bytes: concatenate text through next_offset=null, parse JSON and verify report_sha256. Client-owned reports remain immutable after apply/discard while retained; expired/unready rejects.",
            schema::<StructureReport>(),
            true,
        ),
        (
            "editor_mission_library_state",
            "Scan library on worker without map; returns library_context_id and actual IDs/file/package hashes. Follow next_offset; external changes expire writes. Oversized/incomplete scans fail explicitly. No package payload/map writes.",
            schema::<MissionLibraryState>(),
            true,
        ),
        (
            "editor_mission_library_edit",
            "Save a trigger or remove a library file using its context and hashes. save_current also requires a document context. Files with the same name have separate IDs. The editor rejects writes if the library scan is stale or incomplete. Retried requests will not save or remove the file twice, including after restart. These file changes are not part of map undo history.",
            schema::<MissionLibraryEdit>(),
            false,
        ),
        (
            "editor_map_ui_view_state",
            "Read the artboard controls and view_context_id without opening the workspace or committing changes. Geometry reports natural and effective sizes and whether the art is ready. Text measurements are estimates, and dynamic text is shown as a placeholder. Automatic fitting and image measurement are not included. Show the workspace before reading an image.",
            schema::<MapUiViewState>(),
            true,
        ),
        (
            "editor_composition_state",
            "Read composition_context_id, layers, and the current preparation without opening or restoring the workspace. Follow the layer pages. Read full source paths with source_page, content_id, and UTF-8 offsets; paths come from retained bytes and are not reread. last_job is separate from the saved draft state. Tasks and previews last only for the current process. This read does not change the map or its history.",
            schema::<CompositionState>(),
            true,
        ),
        (
            "editor_validate",
            "Validate the current unsaved map or a ready candidate with the CLI mission, terrain, WASM, and dependency checks. Capture context_id first. Without a candidate, an ordinary context validates the current map. A prepared whole-map shadow context validates its bound snapshot. Pass candidate to validate a specific preview. Validation does not save the map or change its target, dirty state, or history. Poll editor_job, then page through findings with editor_validation_report. A completed job may contain failed checks. Map bytes and effective resources are frozen for the report, so later edits do not change it. Retrying the same request returns its original receipt.",
            schema::<EditorValidate>(),
            false,
        ),
        (
            "editor_validation_report",
            "Read the retained report for a completed editor_validate job. Choose section=maps for per-map summaries, json for the full report, or issues/dependencies/warnings/files for that map_index. Follow next_offset on every page; preview_truncated means an item's value preview is shortened, not that the list page is incomplete. For multi-map reports, read maps first to find the desired map_index. The report remains tied to the validation job that created it.",
            schema::<ValidationReport>(),
            true,
        ),
        (
            "editor_playtest_state",
            "Read shared playtest settings and playtest_context_id without starting a game. Use the executable and Bot pages for full paths; previews may be shortened. Display indices and IDs are returned without truncation. Launch status is reported separately. Configured paths and options do not confirm that a game is ready to start.",
            schema::<PlaytestState>(),
            true,
        ),
        (
            "editor_playtest_prepare",
            "Prepare the unsaved map and settings using map context_ref and playtest_context_id as settings_context_id. Preparation does not start the game. Poll until it is ready or failed, then read the full report. Cancel or release deletes only the private folder for a game that has not started. Preparations last only for the current process. A cancelled worker keeps its slot until it exits. Retrying the same request will not prepare twice.",
            schema::<PlaytestPrepare>(),
            false,
        ),
        (
            "editor_playtest_launch",
            "Start one ready preparation owned by this client. Supply its report_sha256 and a new request_id. Executable and control files are checked again before launch; later edits cannot replace the prepared snapshot. Poll editor_playtest_control with get to see whether the game is running, exited, or failed. A running process does not confirm that the game loaded the map. Retrying the same request will not start a second process. If a commit is interrupted, its result remains uncertain and the launch is not replayed automatically.",
            schema::<PlaytestLaunch>(),
            false,
        ),
        (
            "editor_playtest_control",
            "Use op=list/get/stop/log/artifacts/artifact_report/recheck/recovery_error/dismiss/forget to inspect and control this client's playtest launches. Logs are base64 pages; join by offset/cursor and restart from zero if the prefix changes. Artifact listings are fixed by inventory_ref; page through them or join artifact_report pages and verify the hash. Links are not followed. list finds launches after restart; recovery_error reads recovery details, and recheck verifies the process ID, start time, and executable. dismiss only acknowledges unresolved records without process identity. Resolve or save a recovery record before starting another game. forget applies only to finished records that have been saved and are no longer being read; poll until the record disappears or an error is returned. Receipts and outputs are retained. Retrying a request does not repeat its effects.",
            schema::<PlaytestControl>(),
            false,
        ),
        (
            "editor_playtest_report",
            "Read a ready preparation report in pages and verify report_sha256. It contains the frozen map, executable and control-file hashes, resources, options, and private folder. Game archives may remain shared. Reading the report does not start the game. Use editor_job for other task states.",
            schema::<PlaytestReport>(),
            true,
        ),
        (
            "editor_playtest_edit",
            "Update the supplied map's playtest settings atomically; omitted fields keep their values. Use the display index or ID returned by the editor. Preparation checks whether the game can start and freezes the map and settings. Running games and active preparations keep their captured settings. Manual changes invalidate older contexts. Retrying an earlier request does not overwrite later choices. This edit does not start a game or change map history.",
            schema::<PlaytestEdit>(),
            false,
        ),
        (
            "editor_composition_edit",
            "Edit the shared composition workspace. operation.op supports import/import_many, preview/apply, begin/cancel, show/fit/focus, camera_set/camera_pan/camera_zoom, and layers. Layer operations select, offset, rename, remove, or reorder a layer. Imports read file bytes in the background; import_many adds layers only if every file succeeds. preview prepares the current composition; poll until last_job finishes and agent_busy is false. Apply the latest preparation_id once to create one undo step; apply does not recalculate it. Camera changes do not invalidate the preparation. begin records the starting view; cancel discards this client's draft and restores that view. Retrying an earlier request will not repeat an import, apply, or cancellation over newer work.",
            schema::<CompositionEdit>(),
            false,
        ),
        (
            "editor_map_ui_view_edit",
            "Use operation.op=show/hide/fit/select/configure to control the shared artboard with view_context_id. show opens the map page and workspace; other operations leave the page unchanged. The full configuration is checked atomically. Operations are rejected while an interaction or import is unfinished. They do not commit drafts or change the map or its history. Manual edits and document or resource changes invalidate the context. Retrying a request returns its original receipt.",
            schema::<MapUiViewEdit>(),
            false,
        ),
        (
            "editor_map_ui_view_image",
            "Capture a PNG of the visible artboard after show and with a current view_context_id. Art must be ready, and no interaction can be in progress. The editor rechecks identity, DPI, and crop before returning the image; hidden or stale views are rejected. The image shows the clipped or zoomed artboard, not the full screen. Text measurements are estimates. Read the view state again before retrying a rejected request.",
            schema::<MapUiViewImage>(),
            true,
        ),
        (
            "editor_mission_graph_state",
            "Read graph_context_id and the trigger reference graph without opening it. Pages share snapshot_id; follow next_offset. If no edges are returned, request the edge page separately. The graph shows trigger and variable references, not execution order or every definition. Use the returned snapshot and index when referring to truncated names.",
            schema::<MissionGraphState>(),
            true,
        ),
        (
            "editor_mission_graph_edit",
            "Navigate the editor's trigger graph using graph_context_id. Use snapshot and index for long IDs and source edges. When changing the node page, set edge_page to zero. Coordinates are egui points relative to the graph viewport. show, open_definition, locate_source, and back use the GUI's navigation. The request is rejected while a form or item selection is unfinished. This operation does not change the map or its history. Read the graph again after manual edits or document changes.",
            schema::<MissionGraphEdit>(),
            false,
        ),
        (
            "editor_image",
            "Render the current map or a ready replacement candidate using its resources and application_context_id. A candidate uses the context that prepared it. Supply a rectangle of logical map cells, including both endpoints. Rendering leaves the active map unchanged; a failed render does not apply or discard the candidate. The image is returned to the client and is not shown in a separate editor window.",
            schema::<EditorImage>(),
            true,
        ),
        (
            "editor_random_state",
            "Read the GUI's map-generation recipe and draft_context_id without opening or generating a map. The recipe is separate from the current map and its history. Use the options, dimensions, and applicability information with editor_random_edit or document_edit.new_random.",
            schema::<RandomDraftState>(),
            true,
        ),
        (
            "editor_random_edit",
            "Edit only the generation recipe using draft_context_id. Partial changes preserve fields you omit. fresh_seed returns a new explicit seed. Use the full options with document_edit.new_random to create a map; this operation alone does not generate or replace one. Manual changes invalidate the context. Retrying a fresh_seed request returns the same seed.",
            schema::<RandomDraftEdit>(),
            false,
        ),
        (
            "edit_status",
            "Read the retained plan and generation. If its state is preparing, poll again before applying. A ready plan has not yet been published.",
            schema::<EditStatus>(),
            true,
        ),
        (
            "edit_apply",
            "Publish the specified plan and generation after checking the baseline and resources. It is not regenerated during apply. Use a new request_id that differs from the preparation request. On retry, resend the original arguments, context, and ID. If the result is uncertain, check editor_job. Edits return without rendering; use the returned image_query or editor_image when an image is needed.",
            schema::<EditApply>(),
            false,
        ),
        (
            "edit_discard",
            "Discard or cancel the specified pending plan and generation. If the plan was already applied, the response returns the current state; discard does not undo an applied change.",
            schema::<EditDiscard>(),
            false,
        ),
    ] {
        let description = if name == "terrain_edit" {
            format!("{CLIFF_AUTHORING_GUIDANCE} {GROUND_AUTHORING_GUIDANCE} {description}")
        } else {
            description.to_owned()
        };
        tools.push(json!({"name":name,"description":description,"inputSchema":input,"annotations":{"readOnlyHint":read}}));
    }
    tools
}

#[cfg(test)]
mod tests {
    #[test]
    fn catalog_contracts_compile_and_cached_definitions_cannot_be_mutated() {
        use super::*;
        let catalog = all();
        let names: std::collections::BTreeSet<_> = catalog
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(names.len(), catalog.len());
        assert_eq!(names.len(), 49);
        for tool in &catalog {
            jsonschema::validator_for(&tool["inputSchema"]).unwrap();
            if let Some(schema) = crate::output::schema(tool["name"].as_str().unwrap()) {
                jsonschema::validator_for(&schema).unwrap();
            }
        }
        let mut changed = all();
        changed[0]["name"] = json!("modified");
        assert_eq!(all(), catalog);
    }
    #[test]
    fn published_tools_explain_when_to_use_cliff_operations() {
        use super::*;

        let catalog = all();
        let tool = catalog
            .iter()
            .find(|tool| tool["name"] == "terrain_edit")
            .unwrap();
        let description = tool["description"].as_str().unwrap();
        for operation in [
            "plateau",
            "cliff_polyline",
            "cliff_cut_line",
            "plateau_cut_rectangle",
            "cliff_repair",
            "cliff_height_repair",
            "path_draft",
        ] {
            assert!(description.contains(operation), "missing {operation}");
            assert!(tool["inputSchema"].to_string().contains(operation));
        }
        assert!(description.starts_with(CLIFF_AUTHORING_GUIDANCE));
        assert!(description.contains(GROUND_AUTHORING_GUIDANCE));
        for example in tool["inputSchema"]["examples"].as_array().unwrap() {
            assert_eq!(example["operations"].as_array().unwrap().len(), 1);
            validate("terrain_edit", example).unwrap();
        }

        let view = catalog
            .iter()
            .find(|tool| tool["name"] == "editor_map_view_edit")
            .unwrap();
        let view_description = view["description"].as_str().unwrap();
        assert!(view_description.contains("terrain_path"));
        assert!(view["inputSchema"].to_string().contains("terrain_path"));

        let objects = catalog
            .iter()
            .find(|tool| tool["name"] == "objects_edit")
            .unwrap()["description"]
            .as_str()
            .unwrap();
        assert!(objects.contains("protection_policy to allow_mission"));

        let query = catalog
            .iter()
            .find(|tool| tool["name"] == "editor_query")
            .unwrap()["description"]
            .as_str()
            .unwrap();
        for kind in [
            "ini_entries",
            "mission_definitions",
            "mission_diagnostics",
            "mission_template_preview",
        ] {
            assert!(
                query.contains(kind),
                "editor_query: missing discoverability for {kind}"
            );
        }

        let settings = catalog
            .iter()
            .find(|tool| tool["name"] == "map_settings_edit")
            .unwrap()["description"]
            .as_str()
            .unwrap();
        assert!(settings.contains("players sets 2..120 slots"));
        assert!(settings.contains("House mission definitions are separate"));

        let validation = catalog
            .iter()
            .find(|tool| tool["name"] == "editor_validation_report")
            .unwrap()["description"]
            .as_str()
            .unwrap();
        for section in [
            "maps",
            "issues",
            "dependencies",
            "warnings",
            "files",
            "json",
        ] {
            assert!(
                validation.contains(section),
                "editor_validation_report: missing {section}"
            );
        }

        for (name, operation) in [
            ("editor_extension_edit", "project_create/open/check/build"),
            (
                "document_edit",
                "new_blank, new_random, open, restore_recovery, reload, close",
            ),
            (
                "editor_composition_edit",
                "camera_set/camera_pan/camera_zoom",
            ),
            ("editor_map_ui_view_edit", "show/hide/fit/select/configure"),
            (
                "editor_playtest_control",
                "list/get/stop/log/artifacts/artifact_report/recheck/recovery_error/dismiss/forget",
            ),
        ] {
            let description =
                catalog.iter().find(|tool| tool["name"] == name).unwrap()["description"]
                    .as_str()
                    .unwrap();
            assert!(
                description.contains(operation),
                "{name}: missing {operation}"
            );
        }

        let request = |operation| json!({"context_id":"map","request_id":"cliff","mode":"preview","operations":[operation]});
        assert!(validate(
            "terrain_edit",
            &request(json!({"op":"cliff_polyline","path":[[10,10],[20,20]],"base":4,"high_left":true}))
        )
        .is_ok());
        assert!(validate(
            "terrain_edit",
            &request(json!({"op":"path_draft","source_draft_id":"draft","source_content_id":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"}))
        )
        .is_ok());
    }

    #[test]
    fn object_scatter_and_extended_start_owner_contracts_match_editor_limits() {
        use super::*;
        let args = |operation| json!({"context_id":"map","request_id":"scatter","mode":"preview","operations":[operation]});
        for slot in [0, 31, 32, 119] {
            assert!(validate("objects_edit", &args(json!({"op":"patch","object_id":"1","properties":{"startup_owner":{"op":"set","slot":slot}}}))).is_ok());
        }
        assert!(validate("objects_edit", &args(json!({"op":"patch","object_id":"1","properties":{"startup_owner":{"op":"set","slot":120}}}))).is_err());
        let operation = json!({"op":"scatter","section":"Infantry","types":["E1"],"count":10,"seed":7,"spacing":2,"properties":{"health":128}});
        assert!(validate("objects_edit", &args(operation.clone())).is_ok());
        for (key, value) in [
            ("count", json!(0)),
            ("count", json!(1001)),
            ("spacing", json!(0)),
            ("spacing", json!(33)),
            ("types", json!([])),
            ("avoid", json!(vec![[20, 20]; 4097])),
            ("imaginary", json!(true)),
        ] {
            let mut invalid = operation.clone();
            invalid[key] = value;
            assert!(validate("objects_edit", &args(invalid)).is_err(), "{key}");
        }
    }
    use super::*;

    #[test]
    fn playtest_contracts_are_typed_bounded_and_do_not_accept_a_second_bot_control() {
        for input in [
            json!({"op":"list"}),
            json!({"op":"recheck","request_id":"retry"}),
            json!({"op":"dismiss","launch_id":"unresolved","request_id":"dismiss"}),
            json!({"op":"forget","launch_id":"finished","request_id":"clear"}),
            json!({"op":"recovery_error","offset":0}),
            json!({"op":"log","launch_id":"run","stream":"engine"}),
            json!({"op":"artifacts","launch_id":"run"}),
            json!({"op":"artifact_report","launch_id":"run","inventory_ref":"inventory"}),
        ] {
            assert!(
                validate("editor_playtest_control", &input).is_ok(),
                "{input}"
            );
        }
        for input in [
            json!({"op":"list","limit":3}),
            json!({"op":"recheck"}),
            json!({"op":"dismiss","launch_id":"unresolved"}),
            json!({"op":"forget","launch_id":"finished"}),
            json!({"op":"recovery_error","request_id":"unexpected"}),
            json!({"op":"log","launch_id":"run","stream":"../other"}),
            json!({"op":"log","launch_id":"run","stream":"stdout","limit":1537}),
            json!({"op":"artifacts","launch_id":"run","limit":0}),
            json!({"op":"artifact_report","launch_id":"run","inventory_ref":"inventory","path":"other"}),
        ] {
            assert!(
                validate("editor_playtest_control", &input).is_err(),
                "{input}"
            );
        }
        assert!(
            validate(
                "editor_playtest_launch",
                &json!({"job_id":"prepared","report_sha256":"a".repeat(64),"request_id":"launch"})
            )
            .is_ok()
        );
        assert!(
            validate(
                "editor_playtest_launch",
                &json!({"job_id":"prepared","report_sha256":"short","request_id":"launch"})
            )
            .is_err()
        );
        assert!(
            validate(
                "editor_playtest_control",
                &json!({"op":"get","launch_id":"run"})
            )
            .is_ok()
        );
        assert!(
            validate(
                "editor_playtest_control",
                &json!({"op":"stop","launch_id":"run"})
            )
            .is_err()
        );
        assert!(
            validate(
                "editor_playtest_control",
                &json!({"op":"stop","launch_id":"run","request_id":"stop"})
            )
            .is_ok()
        );
        assert!(
            validate(
                "editor_playtest_prepare",
                &json!({"context_ref":"map","settings_context_id":"settings","request_id":"start"})
            )
            .is_ok()
        );
        assert!(validate("editor_playtest_prepare", &json!({"context_ref":"map","settings_context_id":"settings","request_id":"start","launch":true})).is_err());
        assert!(
            validate(
                "editor_playtest_report",
                &json!({"job_id":"job","offset":0})
            )
            .is_ok()
        );
        assert!(validate("editor_playtest_state", &json!({})).is_ok());
        let good = json!({"context_id":"c","request_id":"r","patch":{"credits":10000,"display":{"op":"automatic"}}});
        assert!(validate("editor_playtest_edit", &good).is_ok());
        for patch in [
            json!({"ai_bot":"other.wasm"}),
            json!({"side":10}),
            json!({"ai":120}),
            json!({"credits":2147483648u32}),
            json!({"color":8}),
            json!({"seed":2147483648u32}),
            json!({"executable":"a".repeat(4097)}),
        ] {
            let mut bad = good.clone();
            bad["patch"] = patch;
            assert!(validate("editor_playtest_edit", &bad).is_err(), "{bad}");
        }
        assert!(validate("editor_playtest_state", &json!({"display_limit":0})).is_err());
    }

    #[test]
    fn snapshot_validation_contract_bounds_identity_and_options() {
        let good = json!({"context_id":"captured","request_id":"validate","candidate":{"plan_id":"preview","generation":1},"strict":true,"dependencies":false});
        assert!(validate("editor_validate", &good).is_ok());
        assert!(
            validate(
                "editor_validate",
                &json!({"context_id":"captured","request_id":"current"})
            )
            .is_ok()
        );
        for patch in [
            json!({"context_id":""}),
            json!({"request_id":""}),
            json!({"candidate":{"plan_id":"p","generation":0}}),
            json!({"candidate":{"plan_id":"p","generation":1,"extra":true}}),
            json!({"output":"map.map"}),
            json!({"strict":"yes"}),
        ] {
            let mut bad = good.clone();
            for (key, value) in patch.as_object().unwrap() {
                bad[key] = value.clone();
            }
            assert!(validate("editor_validate", &bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn composition_contracts_are_bounded_strict_and_require_exact_write_identity() {
        assert!(validate("editor_composition_state", &json!({})).is_ok());
        for bad in [
            json!({"limit":0}),
            json!({"limit":11}),
            json!({"offset":-1}),
            json!({"open":true}),
        ] {
            assert!(validate("editor_composition_state", &bad).is_err());
        }
        let good = json!({"context_id":"c","request_id":"r","operation":{"op":"layers","operations":[{"op":"offset","index":0,"value":[1,-2]}]}});
        assert!(validate("editor_composition_edit", &good).is_ok());
        for operation in [
            json!({"op":"import_many","paths":["C:/one.map","C:/two.map"]}),
            json!({"op":"camera_set","center_world":[1,2],"zoom":1}),
            json!({"op":"camera_pan","delta_world":[1,2]}),
            json!({"op":"camera_zoom","zoom":2}),
        ] {
            assert!(
                validate(
                    "editor_composition_edit",
                    &json!({"context_id":"c","request_id":"r","operation":operation})
                )
                .is_ok()
            );
        }
        for paths in [vec![], vec!["C:/map.map"; 17]] {
            assert!(validate("editor_composition_edit", &json!({"context_id":"c","request_id":"r","operation":{"op":"import_many","paths":paths}})).is_err());
        }
        for bad in [
            json!({"context_id":"c","operation":{"op":"begin"}}),
            json!({"context_id":"c","request_id":"r","operation":{"op":"apply"}}),
            json!({"context_id":"c","request_id":"r","operation":{"op":"layers","operations":[]}}),
            json!({"context_id":"c","request_id":"r","operation":{"op":"cancel","force":true}}),
        ] {
            assert!(validate("editor_composition_edit", &bad).is_err());
        }
    }
    #[test]
    fn map_ui_view_contract_is_strict_and_complete() {
        assert!(
            validate(
                "editor_map_ui_view_image",
                &json!({"view_context_id":"view"})
            )
            .is_ok()
        );
        for bad in [
            json!({}),
            json!({"view_context_id":"view","max_dimension":0}),
            json!({"view_context_id":"view","max_dimension":1025}),
            json!({"view_context_id":"view","open":true}),
        ] {
            assert!(validate("editor_map_ui_view_image", &bad).is_err());
        }
        assert!(validate("editor_map_ui_view_state", &json!({})).is_ok());
        assert!(validate("editor_map_ui_view_state", &json!({"open":true})).is_err());
        let value = json!({"context_id":"c","request_id":"r","operation":{"op":"configure","configuration":{"screen":[800,600],"zoom":1,"pan_points":[0,0],"preview_only":true,"grid":false,"snap":false,"grid_step":8}}});
        assert!(validate("editor_map_ui_view_edit", &value).is_ok());
        for field in [
            "screen",
            "zoom",
            "pan_points",
            "preview_only",
            "grid",
            "snap",
            "grid_step",
        ] {
            let mut bad = value.clone();
            bad["operation"]["configuration"]
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(validate("editor_map_ui_view_edit", &bad).is_err());
        }
        let mut bad = value;
        bad["operation"]["configuration"]["unknown"] = json!(true);
        assert!(validate("editor_map_ui_view_edit", &bad).is_err());
    }
    #[test]
    fn mission_library_contracts_are_strict_and_use_compact_template_references() {
        assert!(validate("editor_mission_library_state", &json!({})).is_ok());
        for bad in [
            json!({"limit":0}),
            json!({"limit":11}),
            json!({"offset":-1}),
            json!({"query":"x".repeat(257)}),
            json!({"path":"external"}),
        ] {
            assert!(validate("editor_mission_library_state", &bad).is_err());
        }
        let digest = "a".repeat(64);
        let save = json!({"context_id":"library","request_id":"save","operation":{"op":"save_current","document_context_id":"document","trigger":"TRIGGER","name":"中文模板"}});
        assert!(validate("editor_mission_library_edit", &save).is_ok());
        let remove = json!({"context_id":"library","request_id":"remove","operation":{"op":"remove","id":"ab-cd","expected_file_sha256":digest}});
        assert!(validate("editor_mission_library_edit", &remove).is_ok());
        let preview = json!({"context_id":"document","query":{"kind":"mission_template_preview","id":"ab-cd","expected_package_sha256":digest,"remaps":[]}});
        assert!(validate("editor_query", &preview).is_ok());
        let import = json!({"context_id":"document","request_id":"import","mode":"preview","operations":[{"op":"package_import_template","id":"ab-cd","expected_package_sha256":digest,"remaps":[]}]});
        assert!(validate("mission_edit", &import).is_ok());
        let mut bad = import;
        bad["operations"][0]["expected_package_sha256"] = json!("short");
        assert!(validate("mission_edit", &bad).is_err());
        let mut bad = save;
        bad["operation"]["directory"] = json!("other");
        assert!(validate("editor_mission_library_edit", &bad).is_err());
    }
    #[test]
    fn mission_graph_navigation_uses_strict_node_and_source_identity() {
        for operation in [
            json!({"op":"show"}),
            json!({"op":"hide"}),
            json!({"op":"back"}),
            json!({"op":"open_definition","node":{"kind":"variable","id":"7"}}),
            json!({"op":"locate_source","edge":{"snapshot_id":"s","index":0}}),
        ] {
            assert!(
                validate(
                    "editor_mission_graph_edit",
                    &json!({"context_id":"c","request_id":"r","operation":operation})
                )
                .is_ok()
            );
        }
        for operation in [
            json!({"op":"back","force":true}),
            json!({"op":"locate_source","edge":{"snapshot_id":"s","index":-1}}),
            json!({"op":"open_definition","node":null}),
            json!({"op":"locate_source","edge":{"index":0}}),
        ] {
            assert!(
                validate(
                    "editor_mission_graph_edit",
                    &json!({"context_id":"c","request_id":"r","operation":operation})
                )
                .is_err()
            );
        }
    }
    #[test]
    fn mission_graph_contracts_reject_ambiguous_or_unbounded_requests() {
        assert!(validate("editor_mission_graph_state", &json!({})).is_ok());
        assert!(
            validate(
                "editor_mission_graph_state",
                &json!({"nodes":{"snapshot_id":"s","limit":11}})
            )
            .is_err()
        );
        for node in [
            json!({"kind":"trigger","id":"T"}),
            json!({"snapshot_id":"s","index":3}),
            Value::Null,
        ] {
            assert!(validate("editor_mission_graph_edit",&json!({"context_id":"c","request_id":"r","operation":{"op":"focus","node":node}})).is_ok());
        }
        for node in [
            json!({"kind":"team","id":"T"}),
            json!({"snapshot_id":"s","index":3,"id":"x"}),
            json!({"snapshot_id":"s","index":-1}),
        ] {
            assert!(validate("editor_mission_graph_edit",&json!({"context_id":"c","request_id":"r","operation":{"op":"select","node":node}})).is_err());
        }
        assert!(validate("editor_mission_graph_edit",&json!({"context_id":"c","request_id":"r","operation":{"op":"camera_set","zoom":3,"pan_points":[0,0]}})).is_err());
    }

    #[test]
    fn sketch_bridge_only_accepts_empty_materials_without_mission_override() {
        let mut request =
            json!({"op":"apply_sketch","request_id":"r","sketch_id":"s","materials":[]});
        assert!(validate("editor_apply_sketch", &request).is_ok());
        request["allow_mission"] = json!(true);
        assert!(validate("editor_apply_sketch", &request).is_err());
        request.as_object_mut().unwrap().remove("allow_mission");
        request.as_object_mut().unwrap().remove("materials");
        assert!(validate("editor_apply_sketch", &request).is_err());
    }

    #[test]
    fn graded_ramp_accepts_sampled_endpoints_and_bounds_explicit_values() {
        let validate_ramp = |op| {
            validate(
                "terrain_edit",
                &json!({
                    "context_id":"c","request_id":"r","mode":"preview","operations":[op]
                }),
            )
        };
        let ramp = json!({"op":"graded_ramp","start":[50,50],"end":[63,54],"width":1});
        assert!(validate_ramp(ramp.clone()).is_ok());
        for (field, value) in [
            ("width", json!(0)),
            ("width", json!(51)),
            ("start_level", json!(-1)),
            ("end_level", json!(128)),
            ("base", json!(4)),
        ] {
            let mut invalid = ramp.clone();
            invalid[field] = value;
            assert!(validate_ramp(invalid).is_err());
        }
    }

    #[test]
    fn terrain_preferences_contract_is_complete_and_rejects_invented_fields_and_bounds() {
        let configuration = json!({"road_style":"paved","bridge_kind":"low_wood","bridge_repair_huts":true,"cliff_high_side":"right","cliff_repair_base":123,"cliff_brush_width":17,"shore_brush_width":29,"plateau_cut_method":"two_point","cut_side":"left","cut_height":{"mode":"fixed","level":126}});
        let arguments = |config| json!({"context_id":"c","request_id":"r","operations":[{"op":"terrain_options","configuration":config}]});
        assert!(validate("editor_map_view_edit", &arguments(configuration.clone())).is_ok());
        let mut two_point = configuration.clone();
        two_point["ramp"] = json!({"method":"two_point","width":50,"start_level":null,"end_level":127,"steep":true});
        assert!(validate("editor_map_view_edit", &arguments(two_point.clone())).is_ok());
        for (field, value) in [
            ("method", json!("freehand")),
            ("width", json!(0)),
            ("width", json!(51)),
            ("start_level", json!(128)),
            ("end_level", json!(-1)),
        ] {
            let mut invalid = two_point.clone();
            invalid["ramp"][field] = value;
            assert!(validate("editor_map_view_edit", &arguments(invalid)).is_err());
        }
        for (field, value) in [
            ("cliff_repair_base", json!(124)),
            ("cliff_brush_width", json!(0)),
            ("shore_brush_width", json!(51)),
            ("bridge_kind", json!("steel")),
            ("cut_height", json!({"mode":"fixed","level":127})),
            ("extra", json!(true)),
        ] {
            let mut invalid = configuration.clone();
            invalid[field] = value;
            assert!(validate("editor_map_view_edit", &arguments(invalid)).is_err());
        }
        let mut incomplete = configuration;
        incomplete.as_object_mut().unwrap().remove("cut_side");
        assert!(validate("editor_map_view_edit", &arguments(incomplete)).is_err());
    }

    #[test]
    fn generated_application_contracts_reject_invented_parameters() {
        let tunnel = json!({"context_id":"v","request_id":"tunnel","operations":[{"op":"tunnel","operation":{"op":"path","points":[],"exit_facing":7}}]});
        assert!(validate("editor_map_view_edit", &tunnel).is_ok());
        for operation in [
            json!({"op":"path","points":[[20,20]],"exit_facing":8}),
            json!({"op":"append","points":[]}),
            json!({"op":"truncate","keep":101}),
            json!({"op":"new","discard":true}),
            json!({"op":"configuration","configuration":{"auto_art":true,"art":{"mode":"family"}}}),
            json!({"op":"select","key":""}),
        ] {
            let mut invalid = tunnel.clone();
            invalid["operations"][0]["operation"] = operation;
            assert!(validate("editor_map_view_edit", &invalid).is_err());
        }
        let parameters = json!({"context_id":"view","request_id":"params","operations":[{"op":"tool_parameters","parameters":{"brush_size":7,"template_height":{"mode":"follow_ground"}}},{"op":"terrain_mode","mode":"height_fill"}]});
        assert!(validate("editor_map_view_edit", &parameters).is_ok());
        let materials = json!({"context_id":"view","request_id":"materials","operations":[{"op":"object_material","section":"Units","type_id":"E1"},{"op":"placement_owner","owner":"Neutral"},{"op":"overlay_material","type_id":"WALL"},{"op":"terrain_material","tile_id":0,"variant":0,"subtile":0,"subtiles":false}]});
        assert!(validate("editor_map_view_edit", &materials).is_ok());
        for patch in [
            json!({"op":"object_material","section":"Animations","type_id":"X"}),
            json!({"op":"overlay_material","index":0}),
            json!({"op":"terrain_material","tile_id":0,"variant":0,"subtile":0,"subtiles":true,"brush":0}),
        ] {
            let mut invalid = materials.clone();
            invalid["operations"][0] = patch;
            assert!(validate("editor_map_view_edit", &invalid).is_err());
        }
        for patch in [
            json!({"brush_size":0}),
            json!({"erase_brush_size":51}),
            json!({"height_step":0}),
            json!({"template_height":{"mode":"fixed","level":128}}),
            json!({"unknown":true}),
        ] {
            let mut invalid = parameters.clone();
            invalid["operations"][0]["parameters"] = patch;
            assert!(validate("editor_map_view_edit", &invalid).is_err());
        }
        let random = json!({"context_id":"draft","request_id":"seed","operations":[{"op":"parameters","parameters":{"vegetation":17}},{"op":"fresh_seed"}]});
        assert!(validate("editor_random_edit", &random).is_ok());
        let mut invalid_random = random.clone();
        invalid_random["operations"][0]["parameters"]["vegetation"] = json!(101);
        assert!(validate("editor_random_edit", &invalid_random).is_err());
        invalid_random = random.clone();
        invalid_random["operations"][0]["parameters"]["imaginary"] = json!(true);
        assert!(validate("editor_random_edit", &invalid_random).is_err());
        assert!(
            validate(
                "editor_random_edit",
                &json!({"context_id":"draft","request_id":"empty","operations":[]})
            )
            .is_err()
        );
        let layout = json!({"context_id":"c","request_id":"layout","mode":"preview","operations":[{"op":"create","name":"Box","kind":"Bar","layout":{"hold":"TopRight","x":24,"width":100,"height":20}}]});
        assert!(validate("map_ui_edit", &layout).is_ok());
        let mut invalid = layout.clone();
        invalid["operations"][0]["layout"]["anchor"] = json!("TopLeft");
        assert!(validate("map_ui_edit", &invalid).is_err());
        invalid = layout.clone();
        invalid["operations"][0]["layout"]["width"] = json!(0);
        assert!(validate("map_ui_edit", &invalid).is_err());
        let blank = json!({"context_id":"c","request_id":"r","mode":"preview","operation":{"op":"new_blank","directory":"D:/Game","options":{"title":"Map","theater":"SNOW","width":20,"height":20,"level":0,"players":2}}});
        assert!(validate("document_edit", &blank).is_ok());
        let mut unknown = blank.clone();
        unknown["operation"]["options"]["imaginary"] = json!(true);
        assert!(validate("document_edit", &unknown).is_err());
        let mut bounds = blank;
        bounds["operation"]["options"]["players"] = json!(121);
        assert!(validate("document_edit", &bounds).is_err());
        assert!(
            validate(
                "file_apply",
                &json!({"file_plan_id":"p","generation":1,"request_id":"r","path":"D:/other.map"})
            )
            .is_err()
        );
        assert!(validate("editor_job", &json!({"op":"cancel","reference":"p"})).is_err());
        let job = crate::contracts::job_schema();
        assert!(job["properties"]["op"].is_object());
        assert_eq!(
            job["properties"]["op"]["enum"],
            json!(["get", "cancel", "release"])
        );
        assert!(job["properties"]["reference"].is_object());
        assert!(job["properties"]["request_id"].is_object());
        assert!(job["oneOf"].is_array());
        assert!(validate("editor_job", &json!({"op":"get","reference":"p"})).is_ok());
        assert!(
            validate(
                "editor_job",
                &json!({"op":"get","reference":"p","request_id":"r"})
            )
            .is_err()
        );
        assert!(
            validate(
                "edit_apply",
                &json!({"plan_id":"p","generation":0,"request_id":"r"})
            )
            .is_err()
        );
    }
}
