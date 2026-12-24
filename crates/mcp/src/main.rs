//! The user's Agent starts this official-SDK stdio server. Stdout belongs to rmcp.
use anyhow::Result;
use clap::Parser;
use ra2_map_mcp::{
    Call, failure,
    session::{self, RpcClient, Session},
    tools,
    transport::{self, Endpoint},
};
use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    model::*,
    service::{RequestContext, RoleServer},
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

struct Bridge {
    client: String,
    bound: Arc<Mutex<Option<Endpoint>>>,
    session: Arc<Mutex<Session>>,
}

fn definitions() -> Vec<Tool> {
    session::tools()
        .into_iter()
        .map(|v| serde_json::from_value(v).expect("static tool schema"))
        .collect()
}

struct TransportRpc<'a> {
    client: &'a str,
    binding: &'a Mutex<Option<Endpoint>>,
    discovery_root: &'a Path,
}

impl<'a> RpcClient for TransportRpc<'a> {
    fn call(&mut self, name: &str, mut arguments: Value) -> Value {
        if let Err(error) = tools::validate(name, &arguments) {
            return error;
        }
        if name == "file_prepare"
            && !matches!(
                arguments["operation"]["op"].as_str(),
                Some(
                    "export_hd_preview"
                        | "import_ui_png"
                        | "save_map"
                        | "export_loaded_original"
                        | "export_preview_pack"
                )
            )
        {
            return failure(
                "unknown_tool",
                "This file operation is outside the map and WASM MCP interface",
            );
        }
        let selected = if matches!(name, "editor_get_context" | "editor_get_state") {
            arguments
                .as_object_mut()
                .and_then(|v| v.remove("instance_id"))
                .and_then(|v| v.as_str().map(str::to_owned))
        } else {
            None
        };
        let mut bound = self.binding.lock().unwrap();
        if matches!(name, "editor_get_context" | "editor_get_state") || bound.is_none() {
            let sessions = transport::sessions(self.discovery_root);
            if bound
                .as_ref()
                .is_some_and(|old| !sessions.iter().any(|s| s.instance_id == old.instance_id))
            {
                *bound = None;
            }
            if let Some(id) = selected {
                *bound = sessions.iter().find(|v| v.instance_id == id).cloned();
                if bound.is_none() {
                    return failure(
                        "instance_missing",
                        "Selected editor has closed; select again",
                    );
                }
            } else if bound.is_none() {
                match sessions.as_slice() {
                    [endpoint] => *bound = Some(endpoint.clone()),
                    [] => {
                        return failure(
                            "editor_not_running",
                            "Open the map editor and enable Agent access",
                        );
                    }
                    _ => {
                        return json!({
                            "error": {
                                "code": "choose_instance",
                                "message": "Several editors are open; call get_editor_state with instance_id"
                            },
                            "sessions": sessions.iter().map(Endpoint::public).collect::<Vec<_>>()
                        });
                    }
                }
            }
        }
        let endpoint = bound.as_ref().unwrap().clone();
        drop(bound);
        if endpoint.protocol != ra2_map_mcp::PROTOCOL {
            return json!({
                "error": {
                    "code": "protocol_incompatible",
                    "message": "Update the complete editor and MCP bridge package, then restart your Agent"
                },
                "editor_protocol": endpoint.protocol,
                "bridge_protocol": ra2_map_mcp::PROTOCOL,
                "editor_version": endpoint.version,
                "instance_id": endpoint.instance_id
            });
        }
        let request_id = arguments.get("request_id").cloned();
        let mut result = transport::request(
            &endpoint,
            Call {
                client: self.client.into(),
                tool: name.into(),
                arguments,
            },
        )
        .unwrap_or_else(|e| {
            let mut error = failure(
                "connection_error",
                format!("{e:#}; check get_editor_state before retrying"),
            );
            if let Some(reference) = request_id {
                error["request_id"] = reference.clone();
                error["error"]["recovery"] = json!({"tool":"manage_document","arguments":{"op":"job_status","reference":reference},"instruction":"Inspect the original request outcome before submitting another edit."});
            }
            error
        });
        if let Err(warning) = tools::validate_output(name, &result) {
            result["contract_warning"] = warning;
        }
        result
    }

    fn list_sessions(&mut self) -> Value {
        json!(
            transport::sessions(self.discovery_root)
                .iter()
                .map(Endpoint::public)
                .collect::<Vec<_>>()
        )
    }
}

fn call(
    name: &str,
    arguments: Value,
    client: &str,
    binding: &Mutex<Option<Endpoint>>,
    session: &Mutex<Session>,
    discovery_root: &Path,
) -> Value {
    let mut rpc = TransportRpc {
        client,
        binding,
        discovery_root,
    };
    session::call(session, &mut rpc, name, arguments)
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "ra2-map-editor",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(session::instructions())
    }
    async fn list_tools(
        &self,
        _: Option<PaginatedRequestParams>,
        _: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(definitions()))
    }
    fn get_tool(&self, name: &str) -> Option<Tool> {
        definitions().into_iter().find(|v| v.name == name)
    }
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let client = self.client.clone();
        let bound = self.bound.clone();
        let session = self.session.clone();
        let mut value = tokio::task::spawn_blocking(move || {
            let root = transport::discovery_root();
            call(
                &request.name,
                Value::Object(request.arguments.unwrap_or_default()),
                &client,
                &bound,
                &session,
                &root,
            )
        })
        .await
        .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let image = value
            .get_mut("image")
            .and_then(Value::as_object_mut)
            .and_then(|v| v.remove("data"));
        let mut content = vec![ContentBlock::json(&value)?];
        if let Some(image) = image
            && let Some(data) = image.as_str()
        {
            content.push(ContentBlock::image(data, "image/png"));
        }
        let mut result = CallToolResult::success(content);
        result.is_error = Some(value.get("error").is_some());
        result.structured_content = Some(value);
        Ok(result.into())
    }
}

#[derive(Parser, Debug)]
#[command(
    name = "ra2-map-mcp",
    args_override_self = true,
    version = format!("{} / bridge {}", env!("CARGO_PKG_VERSION"), ra2_map_mcp::PROTOCOL),
    about = "Official rmcp stdio server. Enable Agent access in the editor and configure this executable in your Agent."
)]
struct Cli {
    /// Stable name for this client.
    #[arg(long, value_name = "NAME", default_value = "user-agent")]
    client_id: String,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            // Even help and version output must stay off the MCP transport.
            eprint!("{error}");
            if error.use_stderr() {
                std::process::exit(1);
            }
            return Ok(());
        }
    };
    Bridge {
        client: cli.client_id,
        bound: Arc::new(Mutex::new(None)),
        session: Arc::new(Mutex::new(Session::default())),
    }
    .serve(rmcp::transport::stdio())
    .await?
    .waiting()
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_parses_stable_client_name_and_rejects_incomplete_options() {
        assert_eq!(
            Cli::try_parse_from(["bridge"]).unwrap().client_id,
            "user-agent"
        );
        assert_eq!(
            Cli::try_parse_from(["bridge", "--client-id", "test"])
                .unwrap()
                .client_id,
            "test"
        );
        assert!(Cli::try_parse_from(["bridge", "--client-id"]).is_err());
        assert!(Cli::try_parse_from(["bridge", "--invalid"]).is_err());
    }

    #[test]
    fn mcp_catalog_exposes_15_ai_first_tools() {
        let catalog = definitions();
        let names: Vec<_> = catalog.iter().map(|tool| tool.name.clone()).collect();
        assert_eq!(names.len(), 15, "update the public count in the guides");
        for required in [
            "help",
            "get_editor_state",
            "query_map",
            "render_map",
            "edit_terrain",
            "edit_objects",
            "edit_region",
            "edit_map_settings",
            "edit_mission",
            "edit_ui",
            "manage_document",
            "save_or_export",
            "validate_and_playtest",
            "editor_view",
            "wasm_extension",
        ] {
            assert!(
                names.iter().any(|name| name == required),
                "missing {required}"
            );
        }
    }

    #[test]
    fn edit_terrain_orchestrates_context_and_summary_over_loopback() {
        let root = tempfile::tempdir().unwrap();
        let server = transport::Server::start(root.path(), || {}).unwrap();
        let bound = Arc::new(Mutex::new(Some(server.endpoint.clone())));
        let session = Arc::new(Mutex::new(Session::default()));
        let handle = std::thread::spawn(move || {
            let ctx_req = server
                .requests
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            assert_eq!(ctx_req.call.tool, "editor_get_context");
            assert_eq!(ctx_req.call.arguments["scope"]["kind"], "rectangle");
            ctx_req
                .reply
                .send(json!({"context_ref": "ctx-loopback"}))
                .unwrap();

            let edit_req = server
                .requests
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            assert_eq!(edit_req.call.tool, "terrain_edit");
            assert_eq!(edit_req.call.arguments["context_id"], "ctx-loopback");
            assert_eq!(edit_req.call.arguments["mode"], "apply");
            assert_eq!(edit_req.call.arguments["scope_policy"], "expand");
            edit_req
                .reply
                .send(json!({
                    "request_id": edit_req.call.arguments["request_id"],
                    "job_ref": "job",
                    "basis_ref": "basis",
                    "candidate_ref": null,
                    "plan_id": "plan",
                    "generation": 1,
                    "applied": true,
                    "changed_targets": 9,
                    "placed": 0,
                    "preview_status": "not_requested",
                    "transaction_ref": "tx",
                    "results": [{
                        "operation": {"op": "height_fill", "seed": [20, 20], "level": 4},
                        "result": {"cells": [[1,1],[2,2],[3,3],[4,4],[5,5],[6,6],[7,7],[8,8],[9,9]]}
                    }],
                    "ancestors": []
                }))
                .unwrap();
        });
        let result = call(
            "edit_terrain",
            json!({
                "op": "height_fill",
                "scope": {"rectangle": [[1, 1], [9, 9]]},
                "seed": [20, 20],
                "level": 4
            }),
            "test-client",
            &bound,
            &session,
            root.path(),
        );
        handle.join().unwrap();
        assert_eq!(result["applied"], true, "{result}");
        assert!(result["results"][0].get("operation").is_none());
        assert_eq!(result["results"][0]["op"], "height_fill");
        assert_eq!(
            result["results"][0]["result"]["cells"]
                .as_array()
                .unwrap()
                .len(),
            8
        );
    }

    #[test]
    fn concurrent_call_can_finish_while_render_map_waits_for_image() {
        let root = tempfile::tempdir().unwrap();
        let server = transport::Server::start(root.path(), || {}).unwrap();
        let bound = Arc::new(Mutex::new(Some(server.endpoint.clone())));
        let session = Arc::new(Mutex::new(Session::default()));

        let first_bound = bound.clone();
        let first_session = session.clone();
        let first_root = root.path().to_path_buf();
        let first = std::thread::spawn(move || {
            call(
                "render_map",
                json!({"rectangle": [[0, 0], [1, 1]]}),
                "test",
                &first_bound,
                &first_session,
                &first_root,
            )
        });
        let ctx_req = server
            .requests
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert_eq!(ctx_req.call.tool, "editor_get_context");
        ctx_req
            .reply
            .send(json!({"context_ref": "map-ctx"}))
            .unwrap();

        let image_req = server
            .requests
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert_eq!(image_req.call.tool, "editor_image");

        let second_bound = bound.clone();
        let second_session = session.clone();
        let second_root = root.path().to_path_buf();
        let second = std::thread::spawn(move || {
            call(
                "editor_view",
                json!({"op": "view_state"}),
                "test",
                &second_bound,
                &second_session,
                &second_root,
            )
        });
        let view_req = server
            .requests
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert_eq!(view_req.call.tool, "editor_map_view_state");
        view_req
            .reply
            .send(json!({"active_tool": "select"}))
            .unwrap();
        assert_eq!(second.join().unwrap()["active_tool"], "select");

        image_req
            .reply
            .send(json!({"preview_status": "ready"}))
            .unwrap();
        assert_eq!(first.join().unwrap()["preview_status"], "ready");
    }
}
