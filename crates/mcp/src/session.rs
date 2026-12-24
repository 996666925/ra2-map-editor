//! AI-first MCP session surface: 15 cohesive tools, preview tracking, validation, and dispatch.
use crate::{catalog, dispatch, failure, help, identity};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{LazyLock, Mutex},
    time::Duration,
};

pub fn tools() -> Vec<Value> {
    static CATALOG: LazyLock<Vec<Value>> = LazyLock::new(catalog::tools);
    CATALOG.clone()
}

pub fn instructions() -> String {
    help::instructions()
}

pub fn validate_public(name: &str, arguments: &Value) -> Result<(), Value> {
    static VALIDATORS: LazyLock<BTreeMap<String, jsonschema::Validator>> = LazyLock::new(|| {
        tools()
            .into_iter()
            .map(|tool| {
                (
                    tool["name"].as_str().unwrap().to_owned(),
                    jsonschema::validator_for(&tool["inputSchema"])
                        .expect("public tool schema must compile"),
                )
            })
            .collect()
    });
    let validator = VALIDATORS
        .get(name)
        .ok_or_else(|| failure("unknown_tool", name))?;
    let invalid = |error: jsonschema::ValidationError<'_>| {
        json!({
            "error": {
                "code": "invalid_arguments",
                "message": error.to_string(),
                "path": error.instance_path().to_string()
            }
        })
    };
    validator.validate(arguments).map_err(invalid)?;
    if let Some(op) = arguments["op"].as_str()
        && let Some(schema) = help::call_schema(name, op)
    {
        let mut normalized = arguments.clone();
        if (name == "manage_document" && op == "random_draft_edit")
            || (name == "editor_view" && op == "view_edit")
        {
            if normalized.get("operation").is_some() && normalized.get("operations").is_some() {
                return Err(failure(
                    "invalid_arguments",
                    "Provide operation or operations, not both",
                ));
            }
            if let Some(operation) = normalized.as_object_mut().unwrap().remove("operation") {
                normalized["operations"] = json!([operation]);
            }
        }
        jsonschema::validator_for(&schema)
            .expect("operation call schema compiles")
            .validate(&normalized)
            .map_err(invalid)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewKind {
    Domain,
    Document,
    Structure,
}

#[derive(Clone, Debug)]
pub struct PreviewHandle {
    pub plan_id: String,
    pub generation: u32,
    pub context_id: String,
    pub kind: PreviewKind,
}

#[derive(Default)]
pub struct Session {
    previews: BTreeMap<String, PreviewHandle>,
    order: VecDeque<String>,
}

impl Session {
    pub fn register_preview(&mut self, handle: PreviewHandle) -> String {
        let id = identity("preview");
        self.previews.insert(id.clone(), handle);
        self.order.push_back(id.clone());
        while self.order.len() > 64 {
            if let Some(old) = self.order.pop_front() {
                self.previews.remove(&old);
            }
        }
        id
    }

    pub fn get_preview(&self, id: &str) -> Option<&PreviewHandle> {
        self.previews.get(id)
    }

    pub fn remove_preview(&mut self, id: &str) {
        self.previews.remove(id);
        self.order.retain(|item| item != id);
    }
}

/// Abstract RPC client to the local editor instance, allowing deterministic unit testing.
pub trait RpcClient {
    fn call(&mut self, internal_tool: &str, arguments: Value) -> Value;
    fn list_sessions(&mut self) -> Value;
    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }
}

pub fn call<C: RpcClient>(
    session: &Mutex<Session>,
    rpc: &mut C,
    name: &str,
    arguments: Value,
) -> Value {
    if let Err(error) = validate_public(name, &arguments) {
        let attempted_op = arguments["op"]
            .as_str()
            .or_else(|| arguments["kind"].as_str());
        return help::enrich_error(name, attempted_op, error);
    }
    dispatch::dispatch(session, rpc, name, arguments)
}

#[cfg(test)]
mod tests {
    #[test]
    fn terrain_discovery_uses_document_scope_and_preserves_refs_and_preview_snapshot() {
        use super::*;
        for kind in [
            PreviewKind::Domain,
            PreviewKind::Document,
            PreviewKind::Structure,
        ] {
            let session = Mutex::new(Session::default());
            let preview_id = session.lock().unwrap().register_preview(PreviewHandle {
                plan_id: "exact-terrain-candidate".into(),
                generation: 1,
                context_id: "original".into(),
                kind,
            });
            for (query, internal) in [
                (
                    json!({"kind":"terrain_catalog","view":"materials","filter":"沙地"}),
                    "editor_query",
                ),
                (
                    json!({"kind":"terrain_details","reference":"returned-material-ref"}),
                    "editor_query",
                ),
                (
                    json!({"kind":"terrain_atlas","references":["returned-material-ref"]}),
                    "editor_terrain_atlas",
                ),
                (
                    json!({"kind":"terrain_atlas","references":["returned-template-ref"],"mode":"geometry"}),
                    "editor_terrain_atlas",
                ),
            ] {
                let mut rpc = MockRpc::with_responses(vec![
                    json!({"context_ref":"resource-context"}),
                    json!({"ok":true}),
                ]);
                let mut args = query.clone();
                args["preview_id"] = json!(preview_id);
                let result = call(&session, &mut rpc, "query_map", args);
                assert_eq!(result["ok"], true, "{result}");
                assert_eq!(rpc.calls[0].0, "editor_get_context");
                assert_eq!(rpc.calls[0].1["scope"], json!({"kind":"document"}));
                assert_eq!(
                    rpc.calls[0].1["candidate"],
                    json!({"plan_id":"exact-terrain-candidate","generation":1})
                );
                assert_eq!(rpc.calls[1].0, internal);
                assert_eq!(rpc.calls[1].1["query"], query);
                assert_eq!(rpc.calls[1].1["candidate"], rpc.calls[0].1["candidate"]);
                assert_eq!(rpc.calls[1].1["limit"], 12);
                crate::tools::validate(internal, &rpc.calls[1].1).unwrap();
            }
        }
    }
    use super::*;
    use serde_json::json;
    use std::collections::VecDeque;

    struct MockRpc {
        calls: Vec<(String, Value)>,
        responses: VecDeque<Value>,
    }

    impl MockRpc {
        fn with_responses(responses: Vec<Value>) -> Self {
            Self {
                calls: Vec::new(),
                responses: responses.into(),
            }
        }
    }

    impl RpcClient for MockRpc {
        fn call(&mut self, internal_tool: &str, arguments: Value) -> Value {
            crate::tools::validate(internal_tool, &arguments).unwrap_or_else(|error| {
                panic!("Invalid RPC {internal_tool}: {arguments}\n{error}")
            });
            self.calls.push((internal_tool.to_owned(), arguments));
            self.responses
                .pop_front()
                .unwrap_or_else(|| json!({"ok": true}))
        }

        fn list_sessions(&mut self) -> Value {
            json!([{"instance_id": "editor-1", "title": "test.map"}])
        }

        fn sleep(&self, _duration: Duration) {}
    }

    #[test]
    fn catalog_has_15_cohesive_tools_and_compact_schemas() {
        let all_tools = tools();
        assert_eq!(all_tools.len(), 15);
        for tool in &all_tools {
            jsonschema::validator_for(&tool["inputSchema"]).unwrap();
        }
        let total_bytes = serde_json::to_vec(&all_tools).unwrap().len();
        assert!(
            total_bytes < 32_768,
            "expected compact catalog (<32 KiB), got {total_bytes} B"
        );
    }

    #[test]
    fn help_returns_on_demand_op_schema_guides_and_capabilities() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![]);

        let overview = call(&session, &mut rpc, "help", json!({}));
        assert_eq!(overview["topic"], "overview");
        assert!(rpc.calls.is_empty());

        let caps = call(
            &session,
            &mut rpc,
            "help",
            json!({"topic": "capabilities", "query": "terrain"}),
        );
        assert_eq!(caps["topic"], "capabilities");
        assert!(caps["total"].as_u64().unwrap() >= 1);

        let plateau = call(
            &session,
            &mut rpc,
            "help",
            json!({"topic": "terrain", "op": "plateau"}),
        );
        assert_eq!(plateau["op"], "plateau");
        assert_eq!(plateau["schema"]["properties"]["op"]["const"], "plateau");
        assert_eq!(plateau["example"]["op"], "plateau");
    }

    #[test]
    fn edit_terrain_auto_acquires_context_defaults_expand_and_applies() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref": "ctx-1"}),
            json!({
                "request_id": "req-1",
                "plan_id": "plan-1",
                "generation": 1,
                "applied": true,
                "changed_targets": 42,
                "results": [{"operation": {"op": "plateau"}, "result": {"cells": [[40, 40]]}}]
            }),
        ]);

        let res = call(
            &session,
            &mut rpc,
            "edit_terrain",
            json!({
                "op": "plateau",
                "scope": {"rectangle": [[40, 40], [56, 56]]},
                "base": 0,
                "cut": false
            }),
        );
        assert_eq!(res["applied"], true);
        assert_eq!(rpc.calls.len(), 2);
        assert_eq!(rpc.calls[0].0, "editor_get_context");
        assert_eq!(rpc.calls[0].1["scope"]["kind"], "rectangle");
        assert_eq!(rpc.calls[1].0, "terrain_edit");
        assert_eq!(rpc.calls[1].1["context_id"], "ctx-1");
        assert_eq!(rpc.calls[1].1["mode"], "apply");
        assert_eq!(rpc.calls[1].1["scope_policy"], "expand");
        assert_eq!(rpc.calls[1].1["operations"][0]["op"], "plateau");
        assert!(res["results"][0].get("operation").is_none());
        assert_eq!(res["results"][0]["op"], "plateau");
    }

    #[test]
    fn preview_flow_tracks_preview_id_and_applies_via_manage_document() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref": "ctx-1"}),
            json!({"plan_id": "plan-9", "generation": 1, "applied": false, "results": []}),
            json!({"plan_id": "plan-9", "generation": 1, "applied": true, "results": []}),
        ]);

        let preview = call(
            &session,
            &mut rpc,
            "edit_objects",
            json!({
                "mode": "preview",
                "op": "place",
                "scope": "whole_map",
                "section": "Structures",
                "type_id": "GAPOWR",
                "cell": [50, 50]
            }),
        );
        let preview_id = preview["preview_id"].as_str().unwrap().to_owned();
        assert!(preview_id.starts_with("preview-"));

        let applied = call(
            &session,
            &mut rpc,
            "manage_document",
            json!({"op": "apply_preview", "preview_id": preview_id}),
        );
        assert_eq!(applied["applied"], true);
        assert_eq!(rpc.calls[2].0, "edit_apply");
        assert_eq!(rpc.calls[2].1["plan_id"], "plan-9");
        assert_eq!(rpc.calls[2].1["generation"], 1);
        assert!(rpc.calls[2].1.get("context_id").is_none());
    }

    #[test]
    fn preview_reads_capture_requested_scope_instead_of_edit_scope() {
        let session = Mutex::new(Session::default());
        let preview_id = session.lock().unwrap().register_preview(PreviewHandle {
            plan_id: "narrow-plan".into(),
            generation: 1,
            context_id: "edit-context".into(),
            kind: PreviewKind::Domain,
        });
        let candidate = json!({"plan_id":"narrow-plan","generation":1});
        for (tool, args, scope, internal) in [
            (
                "query_map",
                json!({"kind":"cells"}),
                json!({"kind":"whole_map"}),
                "map_inspect",
            ),
            (
                "query_map",
                json!({"kind":"cells","scope":{"cells":[[22,20]]}}),
                json!({"kind":"cells","cells":[[22,20]]}),
                "map_inspect",
            ),
            (
                "query_map",
                json!({"kind":"objects"}),
                json!({"kind":"whole_map"}),
                "editor_query",
            ),
            (
                "render_map",
                json!({"rectangle":[[22,20],[23,21]]}),
                json!({"kind":"rectangle","rectangle":[[22,20],[23,21]]}),
                "editor_image",
            ),
        ] {
            let mut args = args;
            args["preview_id"] = json!(preview_id);
            let mut rpc = MockRpc::with_responses(vec![
                json!({"context_ref":"read-context"}),
                json!({"ok":true}),
            ]);
            let result = call(&session, &mut rpc, tool, args);
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(
                rpc.calls[0],
                (
                    "editor_get_context".into(),
                    json!({"scope":scope,"candidate":candidate})
                )
            );
            assert_eq!(rpc.calls[1].0, internal);
            assert_eq!(
                rpc.calls[1].1[if internal == "map_inspect" {
                    "context_ref"
                } else {
                    "context_id"
                }],
                "read-context"
            );
            assert_eq!(rpc.calls[1].1["candidate"], candidate);
            assert_eq!(
                session
                    .lock()
                    .unwrap()
                    .get_preview(&preview_id)
                    .unwrap()
                    .context_id,
                "edit-context"
            );
        }
    }

    #[test]
    fn save_or_export_auto_prepares_polls_and_applies() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref": "ctx-doc"}),
            json!({"file_plan_id": "fplan-1", "status": "preparing"}),
            json!({"job_id": "fplan-1", "status": "preparing"}),
            json!({"job_id": "fplan-1", "status": "ready"}),
            json!({"status": "saving"}),
            json!({"status": "complete", "path": "C:/maps/out.map"}),
        ]);

        let res = call(
            &session,
            &mut rpc,
            "save_or_export",
            json!({"op": "save_map", "path": "C:/maps/out.map"}),
        );
        assert_eq!(res["status"], "complete");
        assert_eq!(rpc.calls[1].0, "file_prepare");
        assert_eq!(rpc.calls[1].1["operation"]["overwrite"], "if_unchanged");
        assert_eq!(rpc.calls[4].0, "file_apply");
        assert_eq!(rpc.calls[4].1["file_plan_id"], "fplan-1");
    }

    #[test]
    fn manage_document_undo_fetches_token_automatically() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref": "ctx-u", "undo_token": "tok-42"}),
            json!({"applied": true, "direction": "undo"}),
        ]);

        let res = call(&session, &mut rpc, "manage_document", json!({"op": "undo"}));
        assert_eq!(res["applied"], true);
        assert_eq!(rpc.calls[1].0, "history_step");
        assert_eq!(rpc.calls[1].1["expected_token"], "tok-42");
    }

    #[test]
    fn invalid_arguments_error_includes_self_healing_hint_and_op_schema() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref": "ctx-1"}),
            json!({"error": {"code": "invalid_arguments", "message": "missing field `base`"}}),
        ]);

        let res = call(
            &session,
            &mut rpc,
            "edit_terrain",
            json!({"op": "plateau", "scope": "whole_map"}),
        );
        assert!(res["error"]["hint"].as_str().unwrap().contains("op_schema"));
        assert_eq!(
            res["error"]["op_schema"]["properties"]["op"]["const"],
            "plateau"
        );
    }

    #[test]
    fn stale_context_is_retried_transparently_once() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref": "ctx-stale"}),
            json!({"error": {"code": "edit_rejected", "recovery":{"tool":"editor_get_context","same_scope":true,"arguments":{"refresh_context_ref":"ctx-stale"}}}}),
            json!({"context_ref": "ctx-fresh"}),
            json!({"plan_id": "p-2", "generation": 1, "applied": true, "results": []}),
        ]);

        let res = call(
            &session,
            &mut rpc,
            "edit_map_settings",
            json!({"op": "players", "count": 4}),
        );
        assert_eq!(res["applied"], true);
        assert_eq!(rpc.calls.len(), 4);
        assert_eq!(rpc.calls[2].1, json!({"refresh_context_ref":"ctx-stale"}));
        assert_eq!(rpc.calls[3].1["context_id"], "ctx-fresh");
    }

    #[test]
    fn published_examples_reach_valid_editor_operations() {
        for (topic, tool) in [
            ("terrain", "edit_terrain"),
            ("objects", "edit_objects"),
            ("region", "edit_region"),
            ("settings", "edit_map_settings"),
        ] {
            let guide = crate::help::query(&json!({"topic":topic}));
            for example in guide["examples"].as_array().unwrap() {
                let mut rpc = MockRpc::with_responses(vec![
                    json!({"context_ref":"ctx"}),
                    json!({"applied":true}),
                ]);
                let result = call(
                    &Mutex::new(Session::default()),
                    &mut rpc,
                    tool,
                    example.clone(),
                );
                assert_eq!(result["applied"], true, "{topic}: {example}\n{result}");
            }
        }
    }

    #[test]
    fn session_discovery_survives_missing_or_ambiguous_binding() {
        let mut rpc = MockRpc::with_responses(vec![failure("choose_instance", "Choose an editor")]);
        let result = call(
            &Mutex::new(Session::default()),
            &mut rpc,
            "get_editor_state",
            json!({"list_sessions":true}),
        );
        assert_eq!(result["sessions"][0]["instance_id"], "editor-1");
    }

    #[test]
    fn ambiguous_batches_and_invalid_fields_never_write() {
        for args in [
            json!({"op":"players","count":4,"operations":[{"op":"players","count":8}]}),
            json!({"op":"players","count":4,"invented":true}),
        ] {
            let mut rpc = MockRpc::with_responses(vec![json!({"context_ref":"ctx"})]);
            let result = call(
                &Mutex::new(Session::default()),
                &mut rpc,
                "edit_map_settings",
                args,
            );
            assert_eq!(result["error"]["code"], "invalid_arguments");
            assert!(
                rpc.calls
                    .iter()
                    .all(|(name, _)| name == "editor_get_context")
            );
        }
    }

    #[test]
    fn library_delete_uses_remove_and_preserves_hash() {
        let mut rpc = MockRpc::with_responses(vec![
            json!({"library_context_id":"lib"}),
            json!({"removed":true}),
        ]);
        let result = call(
            &Mutex::new(Session::default()),
            &mut rpc,
            "edit_mission",
            json!({"op":"library_delete","id":"template","expected_file_sha256":"a".repeat(64)}),
        );
        assert_eq!(result["removed"], true);
        assert_eq!(rpc.calls[1].1["operation"]["op"], "remove");
    }

    #[test]
    fn document_preparation_and_preview_apply_poll_to_completion() {
        let session = Mutex::new(Session::default());
        let mut rpc = MockRpc::with_responses(vec![
            json!({"application_context_id":"app"}),
            json!({"plan_id":"doc","generation":1,"status":"preparing"}),
            json!({"status":"preparing"}),
            json!({"status":"ready"}),
            json!({"status":"applying"}),
            json!({"status":"applied","applied":true}),
        ]);
        let preview = call(
            &session,
            &mut rpc,
            "manage_document",
            json!({"op":"open","directory":"C:/RA2","path":"C:/maps/in.map","mode":"preview"}),
        );
        let applied = call(
            &session,
            &mut rpc,
            "manage_document",
            json!({"op":"apply_preview","preview_id":preview["preview_id"]}),
        );
        assert_eq!(applied["applied"], true, "{preview}\n{applied}");
        assert_eq!(rpc.calls[1].1["operation"]["path"], "C:/maps/in.map");
    }

    #[test]
    fn pending_file_commit_is_polled_before_reporting_success() {
        let mut rpc = MockRpc::with_responses(vec![
            json!({"context_ref":"ctx"}),
            json!({"file_plan_id":"file"}),
            json!({"status":"ready"}),
            json!({"status":"committing"}),
            json!({"status":"committing"}),
            json!({"status":"complete","applied":true}),
        ]);
        let result = call(
            &Mutex::new(Session::default()),
            &mut rpc,
            "save_or_export",
            json!({"op":"save_map","path":"C:/maps/out.map"}),
        );
        assert_eq!(result["status"], "complete");
        assert_eq!(rpc.calls.len(), 6);
    }

    #[test]
    fn playtest_launch_reads_all_report_pages_and_verifies_hash() {
        use sha2::{Digest, Sha256};
        let report = "{\"title\":\"中文地图\",\"files\":[1,2]}";
        let digest = format!("{:x}", Sha256::digest(report.as_bytes()));
        let first = "{\"title\":\"中文地图\",";
        let second = "\"files\":[1,2]}";
        for valid in [true, false] {
            let mut rpc = MockRpc::with_responses(vec![
                json!({"playtest_context_id":"settings"}),
                json!({"context_ref":"map"}),
                json!({"job_id":"preparation"}),
                json!({"status":"ready"}),
                json!({"page":{"text":first,"next_offset":first.chars().count(),"report_sha256":digest}}),
                json!({"page":{"text":if valid { second } else { "bad" },"next_offset":null,"report_sha256":digest}}),
                json!({"status":"launched"}),
            ]);
            let result = call(
                &Mutex::new(Session::default()),
                &mut rpc,
                "validate_and_playtest",
                json!({"op":"playtest_run"}),
            );
            if valid {
                assert_eq!(result["status"], "launched", "{result}");
                assert_eq!(rpc.calls.last().unwrap().1["report_sha256"], digest);
            } else {
                assert_eq!(result["error"]["code"], "report_hash_mismatch");
                assert!(
                    rpc.calls
                        .iter()
                        .all(|(name, _)| name != "editor_playtest_launch")
                );
            }
        }
    }

    #[test]
    fn summary_recovery_uses_public_tools_and_preserves_all_cells() {
        let source = json!({"plan_id":"p","results":[{"operation":{"op":"ground"},"result":{"cells":vec![[40,40];20]}}]});
        let mut rpc =
            MockRpc::with_responses(vec![json!({"context_ref":"ctx"}), source.clone(), source]);
        let session = Mutex::new(Session::default());
        let summary = call(
            &session,
            &mut rpc,
            "edit_terrain",
            json!({"op":"ground","material":1}),
        );
        let recovery = &summary["response_details"]["arrays"][0]["read"];
        assert_eq!(recovery["tool"], "manage_document");
        let page = call(
            &session,
            &mut rpc,
            "manage_document",
            recovery["arguments"].clone(),
        );
        assert_eq!(page["items"].as_array().unwrap().len(), 20);
    }

    #[test]
    fn special_workspace_operations_obey_editor_contracts() {
        for (tool, args, context, expected) in [
            (
                "edit_ui",
                json!({"op":"view_image","max_dimension":512}),
                json!({"view_context_id":"ui"}),
                "editor_map_ui_view_image",
            ),
            (
                "manage_document",
                json!({"op":"random_draft_edit","operation":{"op":"fresh_seed"}}),
                json!({"draft_context_id":"draft"}),
                "editor_random_edit",
            ),
            (
                "editor_view",
                json!({"op":"view_edit","operation":{"op":"camera_pan","delta_world":[10,20]}}),
                json!({"view_context_id":"view"}),
                "editor_map_view_edit",
            ),
            (
                "validate_and_playtest",
                json!({"op":"playtest_edit","patch":{}}),
                json!({"playtest_context_id":"settings"}),
                "editor_playtest_edit",
            ),
            (
                "edit_mission",
                json!({"op":"library_save_current","trigger":"01000001","name":"Example"}),
                json!({"library_context_id":"library"}),
                "editor_mission_library_edit",
            ),
        ] {
            let responses = if tool == "edit_mission" {
                vec![
                    context,
                    json!({"application_context_id":"app"}),
                    json!({"ok":true}),
                ]
            } else {
                vec![context, json!({"ok":true})]
            };
            let mut rpc = MockRpc::with_responses(responses);
            let result = call(&Mutex::new(Session::default()), &mut rpc, tool, args);
            assert_eq!(result["ok"], true, "{tool}: {result}");
            assert_eq!(rpc.calls.last().unwrap().0, expected);
        }
    }

    #[test]
    fn all_documented_operations_have_compilable_help_schemas() {
        for topic in [
            "terrain",
            "objects",
            "region",
            "settings",
            "mission",
            "ui",
            "document",
            "files",
            "query",
            "view",
            "composition",
            "playtest",
            "extension",
        ] {
            for op in crate::help::list_ops(topic) {
                let schema = crate::help::find_op_schema(topic, &op)
                    .unwrap_or_else(|| panic!("Missing {topic}/{op}"));
                jsonschema::validator_for(&schema)
                    .unwrap_or_else(|error| panic!("Invalid {topic}/{op}: {error}"));
            }
        }
    }

    #[test]
    fn stale_document_errors_are_not_retried_against_another_map() {
        let rejected = json!({"error":{"code":"edit_rejected","message":"Context changed","recovery":{"tool":"editor_get_context","same_scope":false,"arguments":{}}}});
        let mut rpc = MockRpc::with_responses(vec![json!({"context_ref":"old-map"}), rejected]);
        let result = call(
            &Mutex::new(Session::default()),
            &mut rpc,
            "edit_map_settings",
            json!({"op":"players","count":4}),
        );
        assert!(result.get("error").is_some());
        assert_eq!(rpc.calls.len(), 2);
    }

    #[test]
    fn wrapper_operations_reject_ignored_flags_before_any_rpc() {
        for (tool, args) in [
            ("manage_document", json!({"op":"undo","imaginary":true})),
            (
                "edit_mission",
                json!({"op":"library_delete","id":"template","expected_file_sha256":"a".repeat(64),"mode":"preview"}),
            ),
            (
                "validate_and_playtest",
                json!({"op":"playtest_run","do_not_launch":true}),
            ),
        ] {
            let mut rpc = MockRpc::with_responses(vec![]);
            let result = call(&Mutex::new(Session::default()), &mut rpc, tool, args);
            assert_eq!(result["error"]["code"], "invalid_arguments");
            assert!(rpc.calls.is_empty());
        }
    }
}
