//! Route one validated request. Only deferred handlers take ownership of Pending.
use super::*;
use ra2_map_document::document::MapDocument;
use ra2_map_mcp::contracts::{MissionLibraryEdit, MissionLibraryOperation, PlaytestPrepare};
use serde::Deserialize;

mod images;
mod map;
#[cfg(test)]
mod tests;

/// The editing agent keeps its own receipts. Only record results owned by the UI.
pub(super) enum Response {
    Direct(Value),
    Record(Value),
}

use Response::{Direct, Record};

fn outcome(code: &str, result: Result<Value>) -> Value {
    result.unwrap_or_else(|error| failure(code, format!("{error:#}")))
}

impl AgentUi {
    pub(super) fn dispatch(
        &mut self,
        pending: Pending,
        resolved: Option<&Call>,
        view: &mut MapView,
        ctx: &egui::Context,
    ) {
        let call = &pending.call;
        self.last_client.clone_from(&call.client);
        self.recent_clients.retain(|client| client != &call.client);
        self.recent_clients.push_front(call.client.clone());
        self.recent_clients.truncate(32);

        // Validate and replay using the original request, including after template resolution.
        if let Some(result) = self.retained_result(call) {
            return self.finish_request(pending, Direct(result));
        }

        // A handoff transfers the only reply channel to the receiving subsystem.
        match call.tool.as_str() {
            "editor_playtest_control"
                if matches!(
                    call.arguments["op"].as_str(),
                    Some("log" | "artifacts" | "artifact_report")
                ) =>
            {
                self.playtest_runs.read(pending, ctx)
            }
            "editor_mission_library_state" | "editor_mission_library_edit" => {
                self.submit_library(pending, view, ctx)
            }
            _ if resolved.is_none() && mission_library::needs_resolution(call) => {
                self.submit_library(pending, view, ctx)
            }
            "editor_map_view_state"
            | "editor_map_view_edit"
            | "editor_map_ui_view_state"
            | "editor_map_ui_view_edit"
            | "editor_map_ui_view_image"
            | "editor_composition_state"
            | "editor_composition_edit"
            | "editor_mission_graph_state"
            | "editor_mission_graph_edit" => {
                self.application_request = Some(pending);
            }
            "editor_terrain_atlas" => self.queue_atlas(pending, view, ctx),
            "editor_image" => self.queue_image(pending, view),
            _ => {
                let response = self.handle_call(call, resolved, view, ctx);
                self.finish_request(pending, response);
            }
        }
    }

    pub(super) fn retained_result(&self, call: &Call) -> Option<Value> {
        // Agent::retained also rejects invalid tools and arguments before dispatch.
        if let Some(result) = self.state.retained(call) {
            if call.tool == "job_get"
                && result["error"]["code"] == "unknown_request"
                && let Some(reference) = call.arguments["ref"].as_str()
                && let Some(saved) = self.files.receipt(&call.client, reference, None)
            {
                return Some(saved);
            }
            return Some(result);
        }
        // Write-tool request identities remain valid across editor restarts.
        let request = call.arguments["request_id"].as_str()?;
        self.files.receipt(&call.client, request, Some(call))
    }

    pub(super) fn finish_request(&mut self, pending: Pending, response: Response) {
        let result = match response {
            Direct(result) => result,
            Record(result) => {
                self.record_result(&pending.call, result.clone());
                result
            }
        };
        let _ = pending.reply.send(result);
    }

    fn handle_call(
        &mut self,
        call: &Call,
        resolved: Option<&Call>,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Response {
        match call.tool.as_str() {
            "editor_job" => Record(self.handle_job(call, view, ctx)),
            "editor_playtest_launch" | "editor_playtest_control" => Record(outcome(
                "playtest_launch_rejected",
                self.launch_or_control(call, view, ctx),
            )),
            "editor_playtest_prepare" | "editor_playtest_report" => Record(outcome(
                "playtest_preparation_rejected",
                self.prepare_or_report(call, view, ctx),
            )),
            "editor_playtest_state" | "editor_playtest_edit" => Record(outcome(
                "playtest_settings_rejected",
                self.playtest.handle(call, view, ctx),
            )),
            "editor_validate" => Record(outcome(
                "validation_rejected",
                self.validate_snapshot(call, view, ctx),
            )),
            "editor_validation_report" => Direct(outcome(
                "validation_report_rejected",
                self.validation_report(call),
            )),
            tool if tool.starts_with("editor_extension_") => {
                let result = self
                    .files
                    .journal()
                    .context("Durable operation receipt store unavailable")
                    .and_then(|journal| view.agent_extension_call(call, ctx, journal));
                Record(outcome("editor_operation_rejected", result))
            }
            "file_apply" => Record(outcome("file_rejected", self.files.apply(call, view))),
            "editor_apply_sketch" => Record(outcome(
                "sketch_rejected",
                self.apply_sketch(call, view, ctx),
            )),
            "editor_sketch" => Direct(outcome("sketch_unavailable", Self::read_sketch(call, view))),
            "editor_get_state" => Direct(self.editor_state(call, view)),
            "editor_random_state" | "editor_random_edit" => Record(outcome(
                "random_draft_rejected",
                self.random.handle(call, view),
            )),
            _ => self.route_map(call, resolved, view, ctx),
        }
    }

    fn validation_report(&self, call: &Call) -> Result<Value> {
        let request = Deserialize::deserialize(&call.arguments)?;
        self.batches.report(&call.client, request)
    }

    fn launch_or_control(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        if call.tool == "editor_playtest_launch" {
            self.playtest_runs.launch(
                call,
                Deserialize::deserialize(&call.arguments)?,
                view,
                self.files
                    .journal()
                    .context("Durable launch receipt store unavailable")?,
                ctx,
            )
        } else {
            self.playtest_runs.control(
                call,
                Deserialize::deserialize(&call.arguments)?,
                view,
                self.files
                    .journal()
                    .context("Durable stop receipt store unavailable")?,
            )
        }
    }

    fn prepare_or_report(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        if call.tool == "editor_playtest_report" {
            let request = Deserialize::deserialize(&call.arguments)?;
            return self.playtest_runs.report(&call.client, request);
        }
        let request = PlaytestPrepare::deserialize(&call.arguments)?;
        self.playtest.check(
            &call.client,
            &request.settings_context_id,
            &view.editor.playtest_control_state(),
        )?;
        let scene = view.scene.as_ref().context("Open an editable map first")?;
        self.state
            .check_context(&call.client, &request.context_ref, &view.editor, scene)?;
        let directory = self
            .preference
            .parent()
            .context("Editor settings directory unavailable")?
            .join("agent-playtests");
        self.playtest_runs.start(call, view, directory, ctx)
    }

    fn submit_library(&mut self, pending: Pending, view: &mut MapView, ctx: &egui::Context) {
        let document = match self.library_document(&pending.call, view) {
            Ok(document) => document,
            Err(error) => {
                return self.finish_request(
                    pending,
                    Direct(failure("library_rejected", format!("{error:#}"))),
                );
            }
        };
        let Some(journal) = self.files.journal() else {
            return self.finish_request(
                pending,
                Direct(failure(
                    "library_unavailable",
                    "Durable receipt store unavailable",
                )),
            );
        };
        let Some(root) = self.preference.parent() else {
            return self.finish_request(
                pending,
                Direct(failure(
                    "library_unavailable",
                    "Editor settings directory unavailable",
                )),
            );
        };
        self.library.submit(pending, document, root, journal, ctx);
    }

    fn library_document(
        &self,
        call: &Call,
        view: &mut MapView,
    ) -> Result<Option<Box<MapDocument>>> {
        if call.tool != "editor_mission_library_edit" {
            return Ok(None);
        }
        let request = MissionLibraryEdit::deserialize(&call.arguments)?;
        let MissionLibraryOperation::SaveCurrent {
            document_context_id,
            ..
        } = request.operation
        else {
            return Ok(None);
        };
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.gesture_active()
                && !view.editor.refresh
                && !view.editor.structural_refresh_pending()
                && !view.editor.saving
                && view.pending.is_none()
                && !view.editing_blocked()
                && view.editor.check_property_draft(),
            "Finish the active edit or wait for map loading before saving a template"
        );
        if self
            .documents
            .check_context(&call.client, &document_context_id, view)
            .is_err()
        {
            let scene = view.scene.as_ref().context("Open an editable map first")?;
            self.state
                .check_context(&call.client, &document_context_id, &view.editor, scene)?;
        }
        let document = view
            .editor
            .document()
            .context("Open an editable map first")?;
        Ok(Some(Box::new(document.fork())))
    }
}
