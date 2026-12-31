//! Select the document that owns a request before applying live-editor guards.
use super::*;
use ra2_map_mcp::contracts::SketchQuery;

impl AgentUi {
    pub(super) fn route_map(
        &mut self,
        call: &Call,
        resolved: Option<&Call>,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Response {
        let client = &call.client;
        let reference = call.arguments["ref"].as_str().unwrap_or_default();
        let plan = call.arguments["plan_id"].as_str().unwrap_or_default();
        let candidate = call.arguments["candidate"]["plan_id"].as_str();
        let live_candidate = || candidate.is_some_and(|id| self.state.owns_plan(client, id));

        match call.tool.as_str() {
            "plan_status" => Direct(if self.documents.owns(client, reference) {
                self.documents.status(client, reference, view)
            } else {
                self.state.plan_status(
                    client,
                    reference,
                    view.editor.document(),
                    view.scene.as_ref(),
                )
            }),
            "plan_discard" if self.documents.owns(client, reference) => {
                let discard = Call {
                    client: client.clone(),
                    tool: "edit_discard".into(),
                    arguments: json!({
                        "plan_id": reference,
                        "generation": 1,
                        "request_id": identity("discard"),
                    }),
                };
                Direct(outcome(
                    "candidate_rejected",
                    self.documents.discard(&discard, view),
                ))
            }
            "map_structure_report" => Direct(outcome(
                "structure_report_rejected",
                self.documents.structure_report(call),
            )),
            // Live edit plans take precedence over the document replacement route.
            "map_inspect" if live_candidate() => Direct(match &view.scene {
                Some(scene) => self.state.handle(call, &mut view.editor, scene),
                None => failure("no_map", "Open an editable map first"),
            }),
            "editor_get_context" if live_candidate() => Direct(outcome(
                "context_rejected",
                self.candidate_context(call, view),
            )),
            _ if self.documents.handles_shadow(call) => {
                let result = match resolved {
                    Some(resolved) => self
                        .documents
                        .handle_shadow_resolved(call, resolved, view, ctx),
                    None => self.documents.handle_shadow(call, view, ctx),
                };
                Record(outcome("candidate_rejected", result))
            }
            "editor_query" if candidate.is_some_and(|id| self.documents.owns(client, id)) => {
                Direct(outcome(
                    "query_rejected",
                    self.documents.query_candidate(call, view),
                ))
            }
            "editor_query" if call.arguments["query"]["kind"] == "recoveries" => Direct(outcome(
                "query_rejected",
                self.documents.recoveries(call, view),
            )),
            "document_edit" => Record(outcome(
                "document_rejected",
                self.documents.prepare(call, view, ctx),
            )),
            "map_structure_edit" => Record(outcome(
                "document_rejected",
                self.documents.prepare_structure(call, view, ctx),
            )),
            "edit_status" if self.documents.owns(client, plan) => {
                Record(self.documents.status(client, plan, view))
            }
            "edit_apply" if self.documents.owns(client, plan) => Record(outcome(
                "document_rejected",
                self.documents.apply(call, view, ctx),
            )),
            "edit_discard" if self.documents.owns(client, plan) => Record(outcome(
                "document_rejected",
                self.documents.discard(call, view),
            )),
            "edit_status" => Direct(self.state.plan_status(
                client,
                plan,
                view.editor.document(),
                view.scene.as_ref(),
            )),
            "file_prepare"
                if matches!(
                    call.arguments["operation"]["op"].as_str(),
                    Some("export_loaded_original" | "export_preview_pack")
                ) =>
            {
                Record(outcome(
                    "file_rejected",
                    self.prepare_export(call, view, ctx),
                ))
            }
            _ => self.live_map_request(call, resolved.unwrap_or(call), view, ctx),
        }
    }

    fn candidate_context(&mut self, call: &Call, view: &MapView) -> Result<Value> {
        let scene = view.scene.as_ref().context("Open an editable map first")?;
        let identity = Deserialize::deserialize(&call.arguments["candidate"])?;
        self.state.capture_candidate_context_scoped(
            &call.client,
            &identity,
            call.arguments.get("scope"),
            &view.editor,
            scene,
        )
    }

    // An original or preview pack can also come from a read-only application context.
    fn prepare_export(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.gesture_active()
                && !view.editor.refresh
                && !view.editor.structural_refresh_pending()
                && view.pending.is_none(),
            "Finish the active edit or wait for map loading, then retry"
        );
        let id = call.arguments["context_id"]
            .as_str()
            .context("Missing context_id")?;
        if self
            .documents
            .check_context(&call.client, id, view)
            .is_err()
        {
            let scene = view.scene.as_ref().context("Open a map first")?;
            self.state
                .check_context(&call.client, id, &view.editor, scene)?;
        }
        self.files.prepare(call, view, ctx)
    }

    fn live_map_request(
        &mut self,
        call: &Call,
        resolved: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Response {
        let Some(scene) = view.scene.as_ref() else {
            return Direct(failure("no_map", "Open an editable map first"));
        };
        if view.loading
            || view.sprite_library_pending
            || (call.tool == "history_step" && view.editor.saving)
            || (view.editor.gesture_active() && !allows_terrain_path(call, view))
            || view.editor.refresh
            || view.editor.structural_refresh_pending()
            || view.pending.is_some()
        {
            return Direct(failure(
                "editor_busy",
                "Finish the active edit or wait for map loading, then retry",
            ));
        }
        if writes_map(&call.tool) && (view.editing_blocked() || !view.editor.check_property_draft())
        {
            return Direct(failure(
                "editor_busy",
                "Finish or close the active editor dialog before applying Agent edits",
            ));
        }
        if call.tool == "file_prepare" {
            let result = call.arguments["context_id"]
                .as_str()
                .context("Missing context_id")
                .and_then(|id| {
                    self.state
                        .check_context(&call.client, id, &view.editor, scene)
                })
                .and_then(|_| self.files.prepare(call, view, ctx));
            return Record(outcome("file_rejected", result));
        }
        Direct(
            self.state
                .handle_resolved(call, resolved, &mut view.editor, scene),
        )
    }

    pub(super) fn read_sketch(call: &Call, view: &MapView) -> Result<Value> {
        ensure!(
            !view.loading && view.pending.is_none() && !view.editor.structural_refresh_pending(),
            "Wait for the current map to finish loading"
        );
        let scene = view.scene.as_ref().context("Open an editable map first")?;
        let query = SketchQuery::deserialize(&call.arguments)?;
        view.editor.sketch_snapshot(
            scene,
            query.region_id.as_deref(),
            query.sketch_id.as_deref(),
        )
    }

    pub(super) fn editor_state(&mut self, call: &Call, view: &mut MapView) -> Value {
        let editor = &view.editor;
        let mut result = json!({
            "status": if view.loading { "loading" } else if view.scene.is_some() { "ready" } else { "no_document" },
            "instance_id": self.server.as_ref().map(|server| &server.endpoint.instance_id),
            "version": env!("CARGO_PKG_VERSION"),
            "protocol": ra2_map_mcp::PROTOCOL,
            "map": view.scene.as_ref().map(|scene| json!({
                "name": editor.document_name(),
                "source_name": scene.source.name,
                "target": editor.target(),
                "title": scene.source.title,
                "theater": scene.source.header.theater,
                "resource_revision": scene.revision.id(),
            })),
            "document": editor.document().map(|document| json!({
                "document_id": document.id.to_string(),
                "revision": document.edit_revision().to_string(),
                "dirty": editor.dirty(),
                "target": editor.target(),
                "undo_token": document.history_token(false),
                "redo_token": document.history_token(true),
            })),
            "selection": {"cells": editor.agent_selection()},
            "busy": {
                "loading": view.loading,
                "assets": view.sprite_library_pending,
                "gesture": editor.gesture_active(),
                "refresh": editor.refresh || editor.structural_refresh_pending(),
                "dialog": view.editing_blocked(),
                "saving": editor.saving,
            },
            "sketch": view.scene.as_ref().and_then(|scene| editor.sketch_revision(scene)).map(|id| json!({
                "active": editor.sketch.active,
                "dirty": editor.sketch.dirty(),
                "has_visible_marks": editor.sketch.has_visible_marks(),
                "sketch_id": id,
                "read": {"tool": "query_map", "kind": "sketch"},
            })),
            "last_error": view.error,
            "help_tool": "help",
            "retention": self.state.retention(),
        });
        if call.arguments["capture_context"] == true {
            let application = self.documents.capture(&call.client, view);
            result["application_context_id"] = application["context_id"].clone();
            result["application_context"] = application;
            result["context"] = self.capture_live_context(call, view);
        }
        result
    }

    fn capture_live_context(&mut self, call: &Call, view: &mut MapView) -> Value {
        let Some(scene) = view.scene.as_ref().filter(|_| {
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.structural_refresh_pending()
        }) else {
            return failure(
                "context_unavailable",
                "Wait for an editable map to finish loading",
            );
        };
        let mut arguments = json!({});
        if let Some(scope) = call.arguments.get("scope") {
            arguments["scope"] = scope.clone();
        }
        let context = Call {
            client: call.client.clone(),
            tool: "editor_get_context".into(),
            arguments,
        };
        self.state.handle(&context, &mut view.editor, scene)
    }
}

fn domain_edit(tool: &str) -> bool {
    matches!(
        tool,
        "map_settings_edit"
            | "mission_edit"
            | "objects_edit"
            | "terrain_edit"
            | "region_edit"
            | "map_ui_edit"
    )
}

fn writes_map(tool: &str) -> bool {
    domain_edit(tool)
        || matches!(
            tool,
            "plan_create"
                | "plan_revise"
                | "plan_apply"
                | "history_step"
                | "edit_apply"
                | "edit_discard"
        )
}

fn allows_terrain_path(call: &Call, view: &MapView) -> bool {
    view.editor.terrain_path_candidate_allowed()
        && !view.workbench.canvas_drag.active()
        && (matches!(
            call.tool.as_str(),
            "editor_get_context"
                | "editor_query"
                | "map_inspect"
                | "terrain_edit"
                | "edit_apply"
                | "edit_discard"
                | "history_step"
        ) || (call.arguments["parent"].is_object() && domain_edit(&call.tool)))
}
