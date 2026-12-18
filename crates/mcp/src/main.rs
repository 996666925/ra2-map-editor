//! The user's Agent starts this official-SDK stdio server. Stdout belongs to rmcp.
use anyhow::Result;
use clap::Parser;
use ra2_map_mcp::{
    Call, failure, tools,
    transport::{self, Endpoint},
};
use rmcp::{
    ErrorData, ServerHandler, ServiceExt,
    model::*,
    service::{RequestContext, RoleServer},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

struct Bridge {
    client: String,
    bound: Arc<Mutex<Option<Endpoint>>>,
}

fn definitions() -> Vec<Tool> {
    tools::list()
        .into_iter()
        .map(|v| serde_json::from_value(v).expect("static tool schema"))
        .collect()
}
fn call(
    name: &str,
    mut arguments: Value,
    client: &str,
    binding: &Mutex<Option<Endpoint>>,
) -> Value {
    if let Err(error) = tools::validate_public(name, &arguments) {
        return error;
    }
    let options = match ra2_map_mcp::response::Options::take(name, &mut arguments) {
        Ok(options) => options,
        Err(error) => return error,
    };
    let result = execute(name, arguments.clone(), client, binding);
    let mut result = options.format(name, &arguments, result);
    if let Err(warning) = tools::validate_output(name, &result) {
        // Retain the operation evidence even if an editor/bridge contract drifts.
        result["contract_warning"] = warning;
    }
    result
}
fn execute(
    name: &str,
    mut arguments: Value,
    client: &str,
    binding: &Mutex<Option<Endpoint>>,
) -> Value {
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
    if name == "editor_list_sessions" {
        return json!({"sessions":transport::sessions(&transport::discovery_root()).iter().map(Endpoint::public).collect::<Vec<_>>()});
    }
    if !tools::list().iter().any(|tool| tool["name"] == name) {
        return failure("unknown_tool", name);
    }
    let selected = if matches!(name, "editor_get_context" | "editor_get_state") {
        arguments
            .as_object_mut()
            .and_then(|v| v.remove("instance_id"))
            .and_then(|v| v.as_str().map(str::to_owned))
    } else {
        None
    };
    let mut bound = binding.lock().unwrap();
    if matches!(name, "editor_get_context" | "editor_get_state") || bound.is_none() {
        let sessions = transport::sessions(&transport::discovery_root());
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
                    return json!({"error":{"code":"choose_instance","message":"Several editors are open; call editor_get_context with instance_id"},"sessions":sessions.iter().map(Endpoint::public).collect::<Vec<_>>()});
                }
            }
        }
    }
    let endpoint = bound.as_ref().unwrap().clone();
    drop(bound);
    if endpoint.protocol != ra2_map_mcp::PROTOCOL {
        return json!({"error":{"code":"protocol_incompatible","message":"Update the complete editor and MCP bridge package, then restart your Agent","editor_protocol":endpoint.protocol,"bridge_protocol":ra2_map_mcp::PROTOCOL,"editor_version":endpoint.version,"instance_id":endpoint.instance_id}});
    }
    transport::request(&endpoint, Call {client:client.into(),tool:name.into(),arguments})
        .unwrap_or_else(|e| failure("connection_error", format!("{e:#}; query the original request_id before retrying an edit. If the editor restarted, obtain a new context first")))
}

impl ServerHandler for Bridge {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("ra2-map-editor", env!("CARGO_PKG_VERSION")))
            .with_instructions(format!("{} {}", tools::CLIFF_AUTHORING_GUIDANCE,
                "This server supports map creation, editing, validation, testing, delivery, and WASM extension authoring. Act on the user's request by calling the matching tools; do not wait for a separate request to use them. Start with editor_get_state and editor_get_context. RA2 Size width and height describe a diamond-shaped playable area, not a rectangular [0,width) x [0,height) grid. Read map.geometry.boundary and cell_grid_side from the editor context; its coordinate rule and grid limit define legal cells, while scope.bounds is only an enclosing rectangle. Do not infer legal coordinates from Size text or a short whole_map sample. whole_map captures the complete playable-cell scope; its cells list is only a preview, and truncated=true means that preview was shortened. Use map_inspect with next_offset to read full data. map_structure_edit prepares a resize, translation, or crop; it is not a read-only size query. Spatial edits need an explicit frozen scope. For cliff cuts, use cliff_cut_line or plateau_cut_rectangle; cliff_repair and cliff_height_repair repair cliffs. Use an editor_map_view_edit terrain_path draft, read its draft and content ids with editor_map_view_state, then submit terrain_edit.path_draft only when an open or pit path needs explicit symmetry. A partial capability group may still list callable actions under implemented_actions. Use editor_capabilities when the requested operation is unclear or you need to check availability. Preview when asked; otherwise apply the requested change directly. If editor_busy, read editor_get_state and wait for blocking work to finish. If a context expires, reacquire context for the same live map or candidate; do not restart or replace the map to rediscover its bounds. After a connection error, query the original request_id before retrying; retries must use the exact original arguments and context. Use the latest returned context only for a new operation. A map image failure does not reverse an applied map edit."
            ))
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
        let mut value = tokio::task::spawn_blocking(move || {
            call(
                &request.name,
                Value::Object(request.arguments.unwrap_or_default()),
                &client,
                &bound,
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
    fn mcp_catalog_contains_only_map_and_wasm_workflows() {
        let catalog = definitions();
        let names: Vec<_> = catalog.iter().map(|tool| tool.name.clone()).collect();
        assert_eq!(names.len(), 47, "update the public count in the guides");
        for required in [
            "terrain_edit",
            "objects_edit",
            "mission_edit",
            "document_edit",
            "editor_validate",
            "editor_validation_report",
            "editor_extension_edit",
            "editor_playtest_prepare",
        ] {
            assert!(
                names.iter().any(|name| name == required),
                "missing {required}"
            );
        }
    }

    #[test]
    fn response_options_do_not_change_the_request_sent_to_the_editor() {
        let root = tempfile::tempdir().unwrap();
        let server = transport::Server::start(root.path(), || {}).unwrap();
        let bound = Arc::new(Mutex::new(Some(server.endpoint.clone())));
        let arguments = json!({"context_id":"c","request_id":"same-edit","mode":"apply","operations":[{"op":"height_fill","seed":[20,20],"level":4}]});
        let response = ra2_map_mcp::output::value(ra2_map_mcp::output::EditReceipt {
            request_id: "same-edit".into(),
            job_ref: "same-edit".into(),
            basis_ref: "p".into(),
            candidate_ref: None,
            plan_id: "p".into(),
            generation: 1,
            applied: true,
            changed_targets: 1000,
            placed: 1000,
            preview_status: ra2_map_mcp::output::ImageState::NotRequested,
            transaction_ref: Some("tx".into()),
            ancestors: vec![],
            results: vec![
                json!({"operation":arguments["operations"][0],"result":{"cells":vec![[20,20];1000],"placed":1000}}),
            ],
        });
        for verbosity in ["summary", "full"] {
            let mut wire = arguments.clone();
            wire["verbosity"] = json!(verbosity);
            let binding = bound.clone();
            let task = std::thread::spawn(move || call("terrain_edit", wire, "test", &binding));
            let pending = server
                .requests
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap();
            assert_eq!(pending.call.arguments, arguments);
            pending.reply.send(response.clone()).unwrap();
            let result = task.join().unwrap();
            if verbosity == "full" {
                assert_eq!(result, response);
            } else {
                assert_eq!(
                    result["results"][0]["result"]["cells"]
                        .as_array()
                        .unwrap()
                        .len(),
                    8
                );
            }
        }
    }

    #[test]
    fn receipt_query_can_finish_while_another_call_waits_for_an_image() {
        let root = tempfile::tempdir().unwrap();
        let server = transport::Server::start(root.path(), || {}).unwrap();
        let bound = Arc::new(Mutex::new(Some(server.endpoint.clone())));
        let first_binding = bound.clone();
        let first = std::thread::spawn(move || {
            call(
                "editor_image",
                json!({"context_id":"test","rectangle":[[0,0],[1,1]]}),
                "test",
                &first_binding,
            )
        });
        let image = server
            .requests
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let query = std::thread::spawn(move || {
            call(
                "editor_job",
                json!({"op":"get","reference":"test"}),
                "test",
                &bound,
            )
        });
        let recovery = server
            .requests
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        assert_eq!(recovery.call.tool, "editor_job");
        recovery.reply.send(json!({"applied":true})).unwrap();
        assert_eq!(query.join().unwrap()["applied"], true);
        image.reply.send(json!({"preview_status":"ready"})).unwrap();
        assert_eq!(first.join().unwrap()["preview_status"], "ready");
    }
}
