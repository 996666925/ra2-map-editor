//! High-level orchestration for the 15 AI-first MCP tools.
//! Translates clean AI calls into internal transactional editor RPCs,
//! automatically handling context acquisition, request_id, polling, and retries.
use crate::{
    failure, help, identity, response,
    session::{PreviewHandle, PreviewKind, RpcClient, Session},
};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const POLL_INTERVAL: Duration = Duration::from_millis(40);
const POLL_TIMEOUT: Duration = Duration::from_secs(60);

pub fn dispatch<C: RpcClient>(
    session: &Mutex<Session>,
    rpc: &mut C,
    tool: &str,
    args: Value,
) -> Value {
    let attempted_op = extract_attempted_op(tool, &args);
    let result = match tool {
        "help" => help::query(&args),
        "get_editor_state" => handle_editor_state(rpc, &args),
        "query_map" => handle_query_map(session, rpc, &args),
        "render_map" => handle_render_map(session, rpc, &args),
        "edit_terrain" if args["op"] == "apply_sketch" => {
            let mut request = args;
            let id = identity("req");
            request["request_id"] = json!(id);
            if let Err(error) = crate::tools::validate("editor_apply_sketch", &request) {
                error
            } else {
                let result = rpc.call("editor_apply_sketch", request);
                if result["status"] == "preparing" {
                    poll_job(rpc, &id)
                } else {
                    result
                }
            }
        }
        "edit_terrain" => handle_domain_edit(session, rpc, "terrain_edit", "expand", &args),
        "edit_objects" => handle_domain_edit(session, rpc, "objects_edit", "strict", &args),
        "edit_region" => handle_domain_edit(session, rpc, "region_edit", "expand", &args),
        "edit_map_settings" => {
            handle_domain_edit(session, rpc, "map_settings_edit", "strict", &args)
        }
        "edit_mission" => handle_edit_mission(session, rpc, &args),
        "edit_ui" => handle_edit_ui(session, rpc, &args),
        "manage_document" => handle_manage_document(session, rpc, &args),
        "save_or_export" => handle_save_or_export(rpc, &args),
        "validate_and_playtest" => handle_validate_and_playtest(session, rpc, &args),
        "editor_view" => handle_editor_view(rpc, &args),
        "wasm_extension" => handle_wasm_extension(rpc, &args),
        _ => failure("unknown_tool", format!("Unknown tool: {tool}")),
    };
    help::enrich_error(tool, attempted_op.as_deref(), result)
}

fn extract_attempted_op(tool: &str, args: &Value) -> Option<String> {
    if tool == "query_map" {
        return args["kind"].as_str().map(str::to_owned);
    }
    if let Some(op) = args["op"].as_str() {
        return Some(op.to_owned());
    }
    args["operations"]
        .as_array()
        .and_then(|ops| ops.first())
        .and_then(|first| first["op"].as_str())
        .map(str::to_owned)
}

fn is_error(v: &Value) -> bool {
    v.get("error").is_some()
}

fn stale_scope_refresh(v: &Value, context_id: &str) -> Option<Value> {
    let recovery = &v["error"]["recovery"];
    (recovery["tool"] == "editor_get_context"
        && recovery["same_scope"] == true
        && recovery["arguments"]["refresh_context_ref"] == context_id)
        .then(|| recovery["arguments"].clone())
}

fn normalize_scope(raw: Option<&Value>) -> Result<Value, Value> {
    let Some(raw) = raw else {
        return Ok(json!({"kind": "whole_map"}));
    };
    if let Some(s) = raw.as_str() {
        return match s {
            "whole_map" | "selection" | "document" => Ok(json!({"kind": s})),
            _ => Err(failure(
                "invalid_arguments",
                format!(
                    "Unknown scope shorthand '{s}'. Use 'whole_map', 'selection', 'document', or an object like {{rectangle: [[x1,y1],[x2,y2]]}}."
                ),
            )),
        };
    }
    let Some(obj) = raw.as_object() else {
        return Err(failure(
            "invalid_arguments",
            "scope must be a string ('whole_map'|'selection'|'document') or an object",
        ));
    };
    let mut normalized = obj.clone();
    if !normalized.contains_key("kind") {
        if normalized.contains_key("rectangle") {
            normalized.insert("kind".into(), json!("rectangle"));
        } else if normalized.contains_key("cells") {
            normalized.insert("kind".into(), json!("cells"));
        } else if normalized.contains_key("polygon") {
            normalized.insert("kind".into(), json!("polygon"));
        } else if normalized.contains_key("path") {
            normalized.insert("kind".into(), json!("path"));
        } else {
            normalized.insert("kind".into(), json!("whole_map"));
        }
    }
    Ok(Value::Object(normalized))
}

fn get_app_context<C: RpcClient>(rpc: &mut C) -> Result<String, Value> {
    let state = rpc.call("editor_get_state", json!({"capture_context": true}));
    if is_error(&state) {
        return Err(state);
    }
    state["application_context_id"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            failure(
                "context_unavailable",
                "Editor did not return application_context_id",
            )
        })
}

fn get_map_context<C: RpcClient>(
    rpc: &mut C,
    scope: Option<&Value>,
    candidate: Option<&PreviewHandle>,
) -> Result<Value, Value> {
    let mut req = Map::new();
    if let Some(scope) = scope {
        req.insert("scope".into(), normalize_scope(Some(scope))?);
    } else if candidate.is_none() {
        req.insert("scope".into(), json!({"kind": "whole_map"}));
    }
    if let Some(cand) = candidate {
        req.insert(
            "candidate".into(),
            json!({"plan_id": cand.plan_id, "generation": cand.generation}),
        );
    }
    let ctx = rpc.call("editor_get_context", Value::Object(req));
    if is_error(&ctx) {
        return Err(ctx);
    }
    Ok(ctx)
}

fn lookup_preview(
    session: &Mutex<Session>,
    id: Option<&str>,
) -> Result<Option<PreviewHandle>, Value> {
    let Some(id) = id else {
        return Ok(None);
    };
    session
        .lock()
        .unwrap()
        .get_preview(id)
        .cloned()
        .map(Some)
        .ok_or_else(|| failure("unknown_preview", format!("Unknown preview_id: {id}")))
}

fn handle_editor_state<C: RpcClient>(rpc: &mut C, args: &Value) -> Value {
    let sessions = args["list_sessions"]
        .as_bool()
        .unwrap_or(false)
        .then(|| rpc.list_sessions());
    let mut req = json!({"capture_context": true});
    if let Some(id) = args["instance_id"].as_str() {
        req["instance_id"] = json!(id);
    }
    let state = rpc.call("editor_get_state", req);
    if is_error(&state) {
        let mut state = state;
        if let Some(sessions) = sessions {
            state["sessions"] = sessions;
        }
        return state;
    }
    let mut out = json!({
        "status": state["status"],
        "instance_id": state["instance_id"],
        "version": state["version"],
        "map": state["map"],
        "document": state["document"],
        "busy": state["busy"],
        "sketch": state["sketch"],
        "last_error": state["last_error"],
    });
    if let Some(doc) = state.get("document").and_then(Value::as_object) {
        out["can_undo"] = json!(doc.get("undo_token").is_some_and(Value::is_string));
        out["can_redo"] = json!(doc.get("redo_token").is_some_and(Value::is_string));
    }
    if let Some(geom) = state.pointer("/context/map/geometry") {
        out["geometry"] = geom.clone();
    }
    if let Some(sel) = state.get("selection") {
        out["selection"] = sel.clone();
    }
    if let Some(sessions) = sessions {
        out["sessions"] = sessions;
    }
    response::Options::default().format("editor_get_state", &json!({}), out)
}

fn handle_query_map<C: RpcClient>(session: &Mutex<Session>, rpc: &mut C, args: &Value) -> Value {
    let Some(kind) = args["kind"].as_str() else {
        return failure("invalid_arguments", "Missing required field `kind`");
    };
    if kind == "sketch" {
        if let Err(error) = crate::tools::validate("editor_sketch", args) {
            return error;
        }
        return rpc.call("editor_sketch", args.clone());
    }
    let preview = match lookup_preview(session, args["preview_id"].as_str()) {
        Ok(p) => p,
        Err(e) => return e,
    };

    let resource_query = matches!(
        kind,
        "terrain_catalog" | "terrain_details" | "terrain_atlas"
    );
    let default_scope = json!({"kind": if resource_query { "document" } else { "whole_map" }});
    let scope = Some(args.get("scope").unwrap_or(&default_scope));
    if kind == "cells" {
        let ctx = match get_map_context(rpc, scope, preview.as_ref()) {
            Ok(c) => c,
            Err(e) => return e,
        };
        let Some(context_ref) = ctx["context_ref"].as_str() else {
            return failure("context_unavailable", "Editor did not return context_ref");
        };
        let mut req = json!({
            "context_ref": context_ref,
            "offset": args["offset"].as_u64().unwrap_or(0),
        });
        if let Some(p) = &preview {
            req["candidate"] = json!({"plan_id": p.plan_id, "generation": p.generation});
        }
        return rpc.call("map_inspect", req);
    }

    if kind == "recoveries" {
        let app_ctx = match get_app_context(rpc) {
            Ok(c) => c,
            Err(e) => return e,
        };
        return rpc.call(
            "editor_query",
            json!({
                "context_id": app_ctx,
                "query": {"kind": "recoveries"},
                "offset": args["offset"].as_u64().unwrap_or(0),
                "limit": args["limit"].as_u64().unwrap_or(50),
            }),
        );
    }

    let ctx = match get_map_context(rpc, scope, preview.as_ref()) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(context_id) = ctx["context_ref"].as_str() else {
        return failure("context_unavailable", "Editor did not return context_ref");
    };
    let mut query_obj = Map::new();
    if let Some(map) = args.as_object() {
        for (k, v) in map {
            if !matches!(k.as_str(), "scope" | "preview_id" | "offset" | "limit") {
                query_obj.insert(k.clone(), v.clone());
            }
        }
    }
    let mut req = json!({
        "context_id": context_id,
        "query": Value::Object(query_obj),
        "offset": args["offset"].as_u64().unwrap_or(0),
        "limit": args["limit"].as_u64().unwrap_or(if resource_query {12} else {50}),
    });
    if let Some(p) = &preview {
        req["candidate"] = json!({"plan_id": p.plan_id, "generation": p.generation});
    }
    rpc.call(
        if kind == "terrain_atlas" {
            "editor_terrain_atlas"
        } else {
            "editor_query"
        },
        req,
    )
}

fn handle_render_map<C: RpcClient>(session: &Mutex<Session>, rpc: &mut C, args: &Value) -> Value {
    let Some(rect) = args.get("rectangle") else {
        return failure("invalid_arguments", "Missing required field `rectangle`");
    };
    let preview = match lookup_preview(session, args["preview_id"].as_str()) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let ctx = match get_map_context(rpc, Some(&json!({"rectangle": rect})), preview.as_ref()) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let Some(context_id) = ctx["context_ref"].as_str() else {
        return failure("context_unavailable", "Editor did not return context_ref");
    };
    let mut req = json!({
        "context_id": context_id,
        "rectangle": rect,
    });
    if let Some(p) = preview {
        req["candidate"] = json!({"plan_id": p.plan_id, "generation": p.generation});
    }
    rpc.call("editor_image", req)
}

fn extract_operations(args: &Value, envelope_keys: &[&str]) -> Result<Vec<Value>, Value> {
    if args.get("op").is_some() && args.get("operations").is_some() {
        return Err(failure(
            "invalid_arguments",
            "Provide either `op` or `operations`, not both",
        ));
    }
    if let Some(ops) = args.get("operations").and_then(Value::as_array) {
        if let Some(key) = args.as_object().and_then(|fields| {
            fields
                .keys()
                .find(|key| !envelope_keys.contains(&key.as_str()))
        }) {
            return Err(failure(
                "invalid_arguments",
                format!("Put operation field `{key}` inside the `operations` array"),
            ));
        }
        if ops.is_empty() {
            return Err(failure(
                "invalid_arguments",
                "`operations` must contain at least one operation",
            ));
        }
        return Ok(ops.clone());
    }
    if args.get("op").and_then(Value::as_str).is_some() {
        let mut single = Map::new();
        if let Some(obj) = args.as_object() {
            for (k, v) in obj {
                if !envelope_keys.contains(&k.as_str()) {
                    single.insert(k.clone(), v.clone());
                }
            }
        }
        return Ok(vec![Value::Object(single)]);
    }
    Err(failure(
        "invalid_arguments",
        "Provide either `op` (with its fields) or an `operations` array",
    ))
}

fn handle_domain_edit<C: RpcClient>(
    session: &Mutex<Session>,
    rpc: &mut C,
    internal_tool: &str,
    default_scope_policy: &str,
    args: &Value,
) -> Value {
    const ENVELOPE: &[&str] = &[
        "operations",
        "scope",
        "mode",
        "parent_preview_id",
        "label",
        "scope_policy",
        "protection_policy",
    ];
    let operations = match extract_operations(args, ENVELOPE) {
        Ok(ops) => ops,
        Err(e) => return e,
    };
    let mode = args["mode"].as_str().unwrap_or("apply");
    let scope_policy = args["scope_policy"]
        .as_str()
        .unwrap_or(default_scope_policy);
    let protection_policy = args["protection_policy"]
        .as_str()
        .unwrap_or("preserve_mission");
    let parent = match lookup_preview(session, args["parent_preview_id"].as_str()) {
        Ok(p) => p,
        Err(e) => return e,
    };

    let default_scope = json!("document");
    let scope = args.get("scope").or_else(|| {
        matches!(
            internal_tool,
            "map_settings_edit" | "mission_edit" | "map_ui_edit"
        )
        .then_some(&default_scope)
    });
    let mut refreshed_context = None;
    for attempt in 0..2 {
        let ctx = match refreshed_context
            .take()
            .map(Ok)
            .unwrap_or_else(|| get_map_context(rpc, scope, parent.as_ref()))
        {
            Ok(c) => c,
            Err(e) => return e,
        };
        let Some(context_id) = ctx["context_ref"].as_str() else {
            return failure("context_unavailable", "Editor did not return context_ref");
        };
        let mut req = json!({
            "context_id": context_id,
            "request_id": identity("req"),
            "mode": mode,
            "operations": operations,
            "scope_policy": scope_policy,
            "protection_policy": protection_policy,
        });
        if let Some(p) = &parent {
            req["parent"] = json!({"plan_id": p.plan_id, "generation": p.generation});
        }
        if let Some(label) = args["label"].as_str() {
            req["label"] = json!(label);
        }
        if let Err(error) = crate::tools::validate(internal_tool, &req) {
            return error;
        }
        let mut res = rpc.call(internal_tool, req.clone());
        if is_error(&res) {
            if attempt == 0
                && parent.is_none()
                && let Some(refresh) = stale_scope_refresh(&res, context_id)
            {
                let context = rpc.call("editor_get_context", refresh);
                if is_error(&context) {
                    return context;
                }
                refreshed_context = Some(context);
                continue;
            }
            return res;
        }
        res = response::Options::default().format(internal_tool, &req, res);
        if mode == "preview"
            && let Some(plan_id) = res["plan_id"].as_str()
        {
            let generation = res["generation"].as_u64().unwrap_or(1) as u32;
            let preview_id = session.lock().unwrap().register_preview(PreviewHandle {
                plan_id: plan_id.to_owned(),
                generation,
                context_id: context_id.to_owned(),
                kind: PreviewKind::Domain,
            });
            res["preview_id"] = json!(preview_id);
        }
        return res;
    }
    failure(
        "stale_context",
        "Context changed repeatedly; retry the edit",
    )
}

fn handle_edit_mission<C: RpcClient>(session: &Mutex<Session>, rpc: &mut C, args: &Value) -> Value {
    match args["op"].as_str() {
        Some("library_list") => {
            let mut req = args.as_object().cloned().unwrap_or_default();
            req.remove("op");
            rpc.call("editor_mission_library_state", Value::Object(req))
        }
        Some("library_save_current") => {
            let lib = rpc.call("editor_mission_library_state", json!({}));
            if is_error(&lib) {
                return lib;
            }
            let Some(lib_ctx) = lib["library_context_id"].as_str() else {
                return failure("context_unavailable", "Missing library_context_id");
            };
            let doc_ctx = match get_app_context(rpc) {
                Ok(c) => c,
                Err(e) => return e,
            };
            let mut op = Map::new();
            op.insert("op".into(), json!("save_current"));
            op.insert("document_context_id".into(), json!(doc_ctx));
            if let Some(obj) = args.as_object() {
                for (k, v) in obj {
                    if !matches!(k.as_str(), "op" | "mode" | "offset") {
                        op.insert(k.clone(), v.clone());
                    }
                }
            }
            rpc.call(
                "editor_mission_library_edit",
                json!({
                    "context_id": lib_ctx,
                    "request_id": identity("req"),
                    "operation": Value::Object(op),
                }),
            )
        }
        Some("library_delete") => {
            let lib = rpc.call("editor_mission_library_state", json!({}));
            if is_error(&lib) {
                return lib;
            }
            let Some(lib_ctx) = lib["library_context_id"].as_str() else {
                return failure("context_unavailable", "Missing library_context_id");
            };
            let mut op = Map::new();
            op.insert("op".into(), json!("remove"));
            if let Some(obj) = args.as_object() {
                for (k, v) in obj {
                    if !matches!(k.as_str(), "op" | "mode" | "offset") {
                        op.insert(k.clone(), v.clone());
                    }
                }
            }
            rpc.call(
                "editor_mission_library_edit",
                json!({
                    "context_id": lib_ctx,
                    "request_id": identity("req"),
                    "operation": Value::Object(op),
                }),
            )
        }
        Some("graph_state") => {
            let mut req = Map::new();
            if let Some(obj) = args.as_object() {
                for (k, v) in obj {
                    if k != "op" {
                        req.insert(k.clone(), v.clone());
                    }
                }
            }
            rpc.call("editor_mission_graph_state", Value::Object(req))
        }
        Some("graph_edit") => {
            let state = rpc.call("editor_mission_graph_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["graph_context_id"].as_str() else {
                return failure("context_unavailable", "Missing graph_context_id");
            };
            let Some(operation) = args.get("operation") else {
                return failure(
                    "invalid_arguments",
                    "graph_edit requires `operation` object",
                );
            };
            rpc.call(
                "editor_mission_graph_edit",
                json!({
                    "context_id": ctx_id,
                    "request_id": identity("req"),
                    "operation": operation,
                }),
            )
        }
        _ => handle_domain_edit(session, rpc, "mission_edit", "strict", args),
    }
}

fn handle_edit_ui<C: RpcClient>(session: &Mutex<Session>, rpc: &mut C, args: &Value) -> Value {
    match args["op"].as_str() {
        Some("view_state") => rpc.call("editor_map_ui_view_state", json!({})),
        Some("view_edit") => {
            let state = rpc.call("editor_map_ui_view_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["view_context_id"].as_str() else {
                return failure("context_unavailable", "Missing view_context_id");
            };
            let Some(operation) = args.get("operation") else {
                return failure("invalid_arguments", "view_edit requires `operation` object");
            };
            rpc.call(
                "editor_map_ui_view_edit",
                json!({
                    "context_id": ctx_id,
                    "request_id": identity("req"),
                    "operation": operation,
                }),
            )
        }
        Some("view_image") => {
            let state = rpc.call("editor_map_ui_view_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["view_context_id"].as_str() else {
                return failure("context_unavailable", "Missing view_context_id");
            };
            let mut req = json!({"view_context_id":ctx_id});
            if let Some(value) = args.get("max_dimension") {
                req["max_dimension"] = value.clone();
            }
            rpc.call("editor_map_ui_view_image", req)
        }
        _ => handle_domain_edit(session, rpc, "map_ui_edit", "strict", args),
    }
}

fn poll_edit_status<C: RpcClient>(rpc: &mut C, plan_id: &str) -> Value {
    let deadline = Instant::now() + POLL_TIMEOUT;
    loop {
        let status = rpc.call("edit_status", json!({"plan_id": plan_id}));
        if is_error(&status) {
            return status;
        }
        let state = status["status"].as_str().unwrap_or("");
        if !matches!(
            state,
            "preparing" | "running" | "validating" | "saving" | "applying"
        ) {
            return status;
        }
        if Instant::now() >= deadline {
            return poll_timeout(plan_id, state);
        }
        rpc.sleep(POLL_INTERVAL);
    }
}

fn poll_job<C: RpcClient>(rpc: &mut C, reference: &str) -> Value {
    let deadline = Instant::now() + POLL_TIMEOUT;
    loop {
        let job = rpc.call("editor_job", json!({"op": "get", "reference": reference}));
        if is_error(&job) {
            return job;
        }
        let state = job["status"].as_str().unwrap_or("");
        if !matches!(
            state,
            "preparing" | "running" | "validating" | "saving" | "cancelling" | "committing"
        ) {
            return job;
        }
        if Instant::now() >= deadline {
            return poll_timeout(reference, state);
        }
        rpc.sleep(POLL_INTERVAL);
    }
}

fn poll_timeout(reference: &str, state: &str) -> Value {
    let mut error = failure(
        "poll_timeout",
        format!("Timed out waiting for {reference} (last status: {state})"),
    );
    error["reference"] = json!(reference);
    error["error"]["recovery"] =
        json!({"tool":"manage_document","arguments":{"op":"job_status","reference":reference}});
    error
}

fn collect_structure_report<C: RpcClient>(
    rpc: &mut C,
    plan_id: &str,
    generation: u32,
) -> Result<Value, Value> {
    collect_report(
        rpc,
        "map_structure_report",
        json!({"plan_id": plan_id, "generation": generation}),
    )
    .map(|(report, _)| report)
}

fn collect_report<C: RpcClient>(
    rpc: &mut C,
    tool: &str,
    mut arguments: Value,
) -> Result<(Value, String), Value> {
    let mut text = String::new();
    let mut offset = 0u64;
    let mut digest = None;
    loop {
        arguments["offset"] = json!(offset);
        let response = rpc.call(tool, arguments.clone());
        if is_error(&response) {
            return Err(response);
        }
        let page = response.get("page").unwrap_or(&response);
        let Some(chunk) = page["text"].as_str() else {
            return Err(failure("report_incomplete", "Report page has no text"));
        };
        let Some(sha) = page
            .get("report_sha256")
            .or_else(|| page.get("sha256"))
            .or_else(|| response.get("report_sha256"))
            .and_then(Value::as_str)
        else {
            return Err(failure("report_incomplete", "Report page has no SHA-256"));
        };
        if digest.as_deref().is_some_and(|expected| expected != sha) {
            return Err(failure("report_changed", "Report changed between pages"));
        }
        digest = Some(sha.to_owned());
        if text.len().saturating_add(chunk.len()) > crate::MAX_MESSAGE as usize {
            return Err(failure(
                "report_too_large",
                "Report exceeds the bridge message limit",
            ));
        }
        text.push_str(chunk);
        match page["next_offset"].as_u64() {
            Some(next) if next > offset && !chunk.is_empty() => offset = next,
            Some(_) => {
                return Err(failure(
                    "report_incomplete",
                    "Report pagination did not advance",
                ));
            }
            None => break,
        }
    }
    let digest = digest.unwrap();
    if format!("{:x}", Sha256::digest(text.as_bytes())) != digest {
        return Err(failure(
            "report_hash_mismatch",
            "Report bytes do not match their SHA-256",
        ));
    }
    serde_json::from_str(&text)
        .map(|report| (report, digest))
        .map_err(|error| failure("report_incomplete", error))
}

fn handle_manage_document<C: RpcClient>(
    session: &Mutex<Session>,
    rpc: &mut C,
    args: &Value,
) -> Value {
    let Some(op) = args["op"].as_str() else {
        return failure("invalid_arguments", "Missing required field `op`");
    };
    match op {
        "job_status" | "job_cancel" | "job_release" => {
            let Some(reference) = args["reference"].as_str() else {
                return failure("invalid_arguments", "Missing required field `reference`");
            };
            let action = match op {
                "job_status" => "get",
                "job_cancel" => "cancel",
                _ => "release",
            };
            let mut req = json!({"op": action, "reference": reference});
            if action != "get" {
                req["request_id"] = json!(identity("req"));
            }
            let mut options = json!({"op": action});
            for key in ["verbosity", "result_page"] {
                if let Some(value) = args.get(key) {
                    options[key] = value.clone();
                }
            }
            let options = match response::Options::take("editor_job", &mut options) {
                Ok(options) => options,
                Err(error) => return error,
            };
            let result = rpc.call("editor_job", req.clone());
            options.format("editor_job", &req, result)
        }
        "undo" | "redo" => {
            let ctx = match get_map_context(rpc, Some(&json!({"kind": "document"})), None) {
                Ok(c) => c,
                Err(e) => return e,
            };
            let Some(context_ref) = ctx["context_ref"].as_str() else {
                return failure("context_unavailable", "Missing context_ref");
            };
            let token_key = if op == "undo" {
                "undo_token"
            } else {
                "redo_token"
            };
            let Some(token) = ctx[token_key].as_str() else {
                return failure(
                    "nothing_to_step",
                    format!("No {op} step is available in map history"),
                );
            };
            rpc.call(
                "history_step",
                json!({
                    "context_ref": context_ref,
                    "direction": op,
                    "expected_token": token,
                }),
            )
        }
        "apply_preview" | "discard_preview" | "preview_status" => {
            let Some(preview_id) = args["preview_id"].as_str() else {
                return failure("invalid_arguments", "Missing required field `preview_id`");
            };
            let handle = match lookup_preview(session, Some(preview_id)) {
                Ok(Some(h)) => h,
                Ok(None) => unreachable!(),
                Err(e) => return e,
            };
            match op {
                "preview_status" => rpc.call("edit_status", json!({"plan_id": handle.plan_id})),
                "discard_preview" => {
                    let res = rpc.call(
                        "edit_discard",
                        json!({
                            "plan_id": handle.plan_id,
                            "generation": handle.generation,
                            "request_id": identity("req"),
                        }),
                    );
                    if !is_error(&res) {
                        session.lock().unwrap().remove_preview(preview_id);
                    }
                    res
                }
                "apply_preview" => {
                    let res = rpc.call(
                        "edit_apply",
                        json!({
                            "plan_id": handle.plan_id,
                            "generation": handle.generation,
                            "request_id": identity("req"),
                        }),
                    );
                    if is_error(&res) {
                        return res;
                    }
                    let final_res =
                        if matches!(handle.kind, PreviewKind::Document | PreviewKind::Structure) {
                            poll_edit_status(rpc, &handle.plan_id)
                        } else {
                            res
                        };
                    if final_res["applied"] == true || final_res["status"] == "applied" {
                        session.lock().unwrap().remove_preview(preview_id);
                    }
                    final_res
                }
                _ => unreachable!(),
            }
        }
        "random_draft_state" => rpc.call("editor_random_state", json!({})),
        "random_draft_edit" => {
            let state = rpc.call("editor_random_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["draft_context_id"].as_str() else {
                return failure("context_unavailable", "Missing draft_context_id");
            };
            let operations = if let Some(operations) = args.get("operations") {
                operations.clone()
            } else if let Some(operation) = args.get("operation") {
                json!([operation])
            } else {
                return failure(
                    "invalid_arguments",
                    "random_draft_edit requires `operation` or `operations`",
                );
            };
            rpc.call(
                "editor_random_edit",
                json!({
                    "context_id": ctx_id,
                    "request_id": identity("req"),
                    "operations": operations,
                }),
            )
        }
        "new_blank" | "new_random" | "open" | "reload" | "restore_recovery" | "close" => {
            let app_ctx = match get_app_context(rpc) {
                Ok(c) => c,
                Err(e) => return e,
            };
            let mode = args["mode"].as_str().unwrap_or("apply");
            let dirty_policy = args["dirty_policy"].as_str().unwrap_or("reject");
            let mut op_obj = Map::new();
            if let Some(obj) = args.as_object() {
                for (k, v) in obj {
                    if !matches!(k.as_str(), "mode" | "dirty_policy" | "preview_id") {
                        op_obj.insert(k.clone(), v.clone());
                    }
                }
            }
            let prepared = rpc.call(
                "document_edit",
                json!({
                    "context_id": app_ctx,
                    "request_id": identity("req"),
                    "mode": mode,
                    "dirty_policy": dirty_policy,
                    "operation": Value::Object(op_obj),
                }),
            );
            if is_error(&prepared) {
                return prepared;
            }
            let Some(plan_id) = prepared["plan_id"].as_str() else {
                return prepared;
            };
            let generation = prepared["generation"].as_u64().unwrap_or(1) as u32;
            let status = poll_edit_status(rpc, plan_id);
            if is_error(&status) {
                return status;
            }
            if mode == "apply" && status["status"].as_str() == Some("ready") {
                let applied = rpc.call(
                    "edit_apply",
                    json!({
                        "plan_id": plan_id,
                        "generation": generation,
                        "request_id": identity("req"),
                    }),
                );
                if is_error(&applied) {
                    return applied;
                }
                return poll_edit_status(rpc, plan_id);
            }
            let mut out = status;
            if mode == "preview" && out["status"].as_str() == Some("ready") {
                let preview_id = session.lock().unwrap().register_preview(PreviewHandle {
                    plan_id: plan_id.to_owned(),
                    generation,
                    context_id: app_ctx,
                    kind: PreviewKind::Document,
                });
                out["preview_id"] = json!(preview_id);
            }
            out
        }
        "resize" => {
            let app_ctx = match get_app_context(rpc) {
                Ok(c) => c,
                Err(e) => return e,
            };
            let mode = args["mode"].as_str().unwrap_or("apply");
            let protection_policy = args["protection_policy"]
                .as_str()
                .unwrap_or("preserve_mission");
            let reveal = args["reveal"].as_bool().unwrap_or(false);
            let mut op_obj = Map::new();
            if let Some(obj) = args.as_object() {
                for (k, v) in obj {
                    if !matches!(
                        k.as_str(),
                        "mode" | "dirty_policy" | "preview_id" | "protection_policy" | "reveal"
                    ) {
                        op_obj.insert(k.clone(), v.clone());
                    }
                }
            }
            let prepared = rpc.call(
                "map_structure_edit",
                json!({
                    "context_id": app_ctx,
                    "request_id": identity("req"),
                    "mode": mode,
                    "operation": Value::Object(op_obj),
                    "protection_policy": protection_policy,
                    "reveal": reveal,
                }),
            );
            if is_error(&prepared) {
                return prepared;
            }
            let Some(plan_id) = prepared["plan_id"].as_str() else {
                return prepared;
            };
            let generation = prepared["generation"].as_u64().unwrap_or(1) as u32;
            let status = poll_edit_status(rpc, plan_id);
            if is_error(&status) {
                return status;
            }
            let report = match collect_structure_report(rpc, plan_id, generation) {
                Ok(report) => report,
                Err(error) => return error,
            };
            if mode == "apply" && status["status"].as_str() == Some("ready") {
                let applied = rpc.call(
                    "edit_apply",
                    json!({
                        "plan_id": plan_id,
                        "generation": generation,
                        "request_id": identity("req"),
                    }),
                );
                if is_error(&applied) {
                    return applied;
                }
                let mut done = poll_edit_status(rpc, plan_id);
                done["structure_report"] = report;
                return done;
            }
            let mut out = status;
            out["structure_report"] = report;
            if mode == "preview" && out["status"].as_str() == Some("ready") {
                let preview_id = session.lock().unwrap().register_preview(PreviewHandle {
                    plan_id: plan_id.to_owned(),
                    generation,
                    context_id: app_ctx,
                    kind: PreviewKind::Structure,
                });
                out["preview_id"] = json!(preview_id);
            }
            out
        }
        _ => failure(
            "invalid_arguments",
            format!("Unknown manage_document op: {op}"),
        ),
    }
}

fn handle_save_or_export<C: RpcClient>(rpc: &mut C, args: &Value) -> Value {
    let Some(op) = args["op"].as_str() else {
        return failure("invalid_arguments", "Missing required field `op`");
    };
    let context_id = if matches!(op, "export_loaded_original" | "export_preview_pack") {
        match get_app_context(rpc) {
            Ok(c) => c,
            Err(e) => return e,
        }
    } else {
        let ctx = match get_map_context(rpc, Some(&json!({"kind": "document"})), None) {
            Ok(c) => c,
            Err(e) => return e,
        };
        match ctx["context_ref"].as_str() {
            Some(id) => id.to_owned(),
            None => return failure("context_unavailable", "Missing context_ref"),
        }
    };

    let mut op_obj = args.as_object().cloned().unwrap_or_default();
    if op != "import_ui_png" && !op_obj.contains_key("overwrite") {
        op_obj.insert("overwrite".into(), json!("if_unchanged"));
    }
    let prepared = rpc.call(
        "file_prepare",
        json!({
            "context_id": context_id,
            "request_id": identity("req"),
            "operation": Value::Object(op_obj),
        }),
    );
    if is_error(&prepared) {
        return prepared;
    }
    let Some(plan_id) = prepared["file_plan_id"].as_str() else {
        return prepared;
    };
    let ready = poll_job(rpc, plan_id);
    if is_error(&ready) {
        return ready;
    }
    if ready["status"].as_str() != Some("ready") {
        return ready;
    }
    let apply_req_id = identity("req");
    let applied = rpc.call(
        "file_apply",
        json!({
            "file_plan_id": plan_id,
            "generation": 1,
            "request_id": apply_req_id,
        }),
    );
    if is_error(&applied) {
        return applied;
    }
    if matches!(applied["status"].as_str(), Some("complete" | "failed")) {
        return applied;
    }
    poll_job(rpc, &apply_req_id)
}

fn handle_validate_and_playtest<C: RpcClient>(
    session: &Mutex<Session>,
    rpc: &mut C,
    args: &Value,
) -> Value {
    let Some(op) = args["op"].as_str() else {
        return failure("invalid_arguments", "Missing required field `op`");
    };
    match op {
        "validation_report" | "playtest_report" => {
            let mut request = args.as_object().cloned().unwrap_or_default();
            request.remove("op");
            rpc.call(
                if op == "validation_report" {
                    "editor_validation_report"
                } else {
                    "editor_playtest_report"
                },
                Value::Object(request),
            )
        }
        "validate" => {
            let preview = match lookup_preview(session, args["preview_id"].as_str()) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let ctx =
                match get_map_context(rpc, Some(&json!({"kind": "document"})), preview.as_ref()) {
                    Ok(c) => c,
                    Err(e) => return e,
                };
            let Some(context_id) = ctx["context_ref"].as_str() else {
                return failure("context_unavailable", "Missing context_ref");
            };
            let mut req = json!({
                "context_id": context_id,
                "request_id": identity("req"),
                "strict": args["strict"].as_bool().unwrap_or(false),
                "dependencies": args["dependencies"].as_bool().unwrap_or(true),
            });
            if let Some(p) = &preview {
                req["candidate"] = json!({"plan_id": p.plan_id, "generation": p.generation});
            }
            let started = rpc.call("editor_validate", req);
            if is_error(&started) {
                return started;
            }
            let Some(job_id) = started["job_id"].as_str() else {
                return started;
            };
            let done = poll_job(rpc, job_id);
            if is_error(&done) || done["status"].as_str() == Some("failed") {
                return done;
            }
            let maps = rpc.call(
                "editor_validation_report",
                json!({"job_id": job_id, "section": "maps", "offset": 0, "limit": 10}),
            );
            let issues = rpc.call(
                "editor_validation_report",
                json!({"job_id": job_id, "section": "issues", "map_index": 0, "offset": 0, "limit": 10}),
            );
            let warnings = rpc.call(
                "editor_validation_report",
                json!({"job_id": job_id, "section": "warnings", "map_index": 0, "offset": 0, "limit": 10}),
            );
            json!({
                "job_id": job_id,
                "status": done["status"],
                "maps": maps,
                "issues": issues,
                "warnings": warnings,
            })
        }
        "playtest_state" => {
            let mut request = args.as_object().cloned().unwrap_or_default();
            request.remove("op");
            rpc.call("editor_playtest_state", Value::Object(request))
        }
        "playtest_edit" => {
            let state = rpc.call("editor_playtest_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["playtest_context_id"].as_str() else {
                return failure("context_unavailable", "Missing playtest_context_id");
            };
            let Some(patch) = args.get("patch") else {
                return failure("invalid_arguments", "playtest_edit requires `patch` object");
            };
            rpc.call(
                "editor_playtest_edit",
                json!({
                    "context_id": ctx_id,
                    "request_id": identity("req"),
                    "patch": patch,
                }),
            )
        }
        "playtest_prepare" | "playtest_run" => {
            let pt_state = rpc.call("editor_playtest_state", json!({}));
            if is_error(&pt_state) {
                return pt_state;
            }
            let Some(settings_ctx) = pt_state["playtest_context_id"].as_str() else {
                return failure("context_unavailable", "Missing playtest_context_id");
            };
            let map_ctx = match get_map_context(rpc, Some(&json!({"kind": "document"})), None) {
                Ok(c) => c,
                Err(e) => return e,
            };
            let Some(context_ref) = map_ctx["context_ref"].as_str() else {
                return failure("context_unavailable", "Missing context_ref");
            };
            let started = rpc.call(
                "editor_playtest_prepare",
                json!({
                    "context_ref": context_ref,
                    "settings_context_id": settings_ctx,
                    "request_id": identity("req"),
                }),
            );
            if is_error(&started) {
                return started;
            }
            let Some(job_id) = started["job_id"].as_str() else {
                return started;
            };
            let ready = poll_job(rpc, job_id);
            if is_error(&ready) || ready["status"].as_str() != Some("ready") {
                return ready;
            }
            let (report, sha) =
                match collect_report(rpc, "editor_playtest_report", json!({"job_id": job_id})) {
                    Ok(report) => report,
                    Err(error) => return error,
                };
            if op == "playtest_prepare" {
                return json!({"job_id": job_id, "status": "ready", "report": report, "report_sha256": sha});
            }
            rpc.call(
                "editor_playtest_launch",
                json!({
                    "job_id": job_id,
                    "report_sha256": sha,
                    "request_id": identity("req"),
                }),
            )
        }
        "playtest_control" => {
            let mut req = if let Some(inner) = args.get("control").and_then(Value::as_object) {
                inner.clone()
            } else {
                let mut m = args.as_object().cloned().unwrap_or_default();
                m.remove("op");
                if let Some(action) = m.remove("action") {
                    m.insert("op".into(), action);
                }
                m
            };
            if matches!(
                req.get("op").and_then(Value::as_str),
                Some("stop" | "recheck" | "dismiss" | "forget")
            ) && !req.contains_key("request_id")
            {
                req.insert("request_id".into(), json!(identity("req")));
            }
            rpc.call("editor_playtest_control", Value::Object(req))
        }
        _ => failure(
            "invalid_arguments",
            format!("Unknown validate_and_playtest op: {op}"),
        ),
    }
}

fn handle_editor_view<C: RpcClient>(rpc: &mut C, args: &Value) -> Value {
    let Some(op) = args["op"].as_str() else {
        return failure("invalid_arguments", "Missing required field `op`");
    };
    match op {
        "view_state" => {
            let mut req = args.as_object().cloned().unwrap_or_default();
            req.remove("op");
            rpc.call("editor_map_view_state", Value::Object(req))
        }
        "view_edit" => {
            let state = rpc.call("editor_map_view_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["view_context_id"].as_str() else {
                return failure("context_unavailable", "Missing view_context_id");
            };
            let ops = if let Some(arr) = args.get("operations").and_then(Value::as_array) {
                arr.clone()
            } else if let Some(single) = args.get("operation") {
                vec![single.clone()]
            } else {
                return failure(
                    "invalid_arguments",
                    "view_edit requires `operation` or `operations`",
                );
            };
            rpc.call(
                "editor_map_view_edit",
                json!({
                    "context_id": ctx_id,
                    "request_id": identity("req"),
                    "operations": ops,
                }),
            )
        }
        "composition_state" => {
            let mut req = args.as_object().cloned().unwrap_or_default();
            req.remove("op");
            rpc.call("editor_composition_state", Value::Object(req))
        }
        "composition_edit" => {
            let state = rpc.call("editor_composition_state", json!({}));
            if is_error(&state) {
                return state;
            }
            let Some(ctx_id) = state["composition_context_id"].as_str() else {
                return failure("context_unavailable", "Missing composition_context_id");
            };
            let Some(operation) = args.get("operation") else {
                return failure(
                    "invalid_arguments",
                    "composition_edit requires `operation` object",
                );
            };
            let res = rpc.call(
                "editor_composition_edit",
                json!({
                    "context_id": ctx_id,
                    "request_id": identity("req"),
                    "operation": operation,
                }),
            );
            if is_error(&res) {
                return res;
            }
            if operation["op"].as_str() == Some("preview") {
                let deadline = Instant::now() + POLL_TIMEOUT;
                loop {
                    let st = rpc.call("editor_composition_state", json!({}));
                    if is_error(&st) {
                        return st;
                    }
                    let job_status = st.pointer("/last_job/status").and_then(Value::as_str);
                    let busy = st["agent_busy"].as_bool().unwrap_or(false);
                    if !busy && !matches!(job_status, Some("preparing" | "running")) {
                        return st;
                    }
                    if Instant::now() >= deadline {
                        return failure(
                            "poll_timeout",
                            "Timed out waiting for composition preview",
                        );
                    }
                    rpc.sleep(POLL_INTERVAL);
                }
            }
            res
        }
        _ => failure("invalid_arguments", format!("Unknown editor_view op: {op}")),
    }
}

fn handle_wasm_extension<C: RpcClient>(rpc: &mut C, args: &Value) -> Value {
    let Some(op) = args["op"].as_str() else {
        return failure("invalid_arguments", "Missing required field `op`");
    };
    if matches!(op, "state" | "report") {
        let mut req = args.as_object().cloned().unwrap_or_default();
        req.remove("op");
        return rpc.call(
            if op == "state" {
                "editor_extension_state"
            } else {
                "editor_extension_report"
            },
            Value::Object(req),
        );
    }
    let state = rpc.call("editor_extension_state", json!({}));
    if is_error(&state) {
        return state;
    }
    let Some(ctx_id) = state["extension_context_id"].as_str() else {
        return failure("context_unavailable", "Missing extension_context_id");
    };
    let res = rpc.call(
        "editor_extension_edit",
        json!({
            "context_id": ctx_id,
            "request_id": identity("req"),
            "operation": args,
        }),
    );
    if is_error(&res) {
        return res;
    }
    let Some(job_id) = res["job_id"].as_str() else {
        return res;
    };
    let done = poll_job(rpc, job_id);
    if is_error(&done) {
        return done;
    }
    let (report, sha) =
        match collect_report(rpc, "editor_extension_report", json!({"job_id": job_id})) {
            Ok(report) => report,
            Err(error) => return error,
        };
    json!({
        "job_id": job_id,
        "status": done["status"],
        "report": report,
        "report_sha256": sha,
    })
}
