//! Application commands and presentation state; request transport stays in app.rs.
use anyhow::{Context, Result, ensure};
use eframe::egui;
use ra2_map_mcp::{Call, contracts::*, identity};
use serde_json::{Value, json};

use std::collections::VecDeque;
#[cfg(test)]
mod terrain_path_tests;
mod ui_image;

struct Captured {
    id: String,
    client: String,
    state: Value,
}
// Identical read snapshots share a lease per client. Move reused entries to the
// back so pagination does not evict the active baseline.
fn capture_identity(
    contexts: &mut VecDeque<Captured>,
    client: &str,
    state: &Value,
    prefix: &str,
) -> String {
    if let Some(index) = contexts
        .iter()
        .position(|c| c.client == client && c.state == *state)
    {
        let captured = contexts.remove(index).unwrap();
        let id = captured.id.clone();
        contexts.push_back(captured);
        return id;
    }
    let id = identity(prefix);
    if contexts.len() >= 48 {
        contexts.pop_front();
    }
    contexts.push_back(Captured {
        id: id.clone(),
        client: client.into(),
        state: state.clone(),
    });
    id
}

// Geometry observes asynchronous art/font measurements. Completion changes the
// response, while selection, controls, document and resources still guard writes.
fn map_ui_view_baseline(mut state: Value) -> Value {
    state.as_object_mut().unwrap().remove("selected_geometry");
    state
}

// Pane layout can settle after a camera request. It does not change the map,
// camera or editing controls; operations such as Fit read the current viewport.
fn map_view_baseline(mut state: Value) -> Value {
    state.as_object_mut().unwrap().remove("viewport");
    state
}

#[derive(Default)]
pub(super) struct Surface {
    view_contexts: VecDeque<Captured>,
    graph_contexts: VecDeque<Captured>,
    map_ui_contexts: VecDeque<Captured>,
    composition_contexts: VecDeque<Captured>,
    image_workers: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ui_image: Option<ui_image::PendingImage>,
}
pub(super) fn set_page(show_map: &mut bool, map: bool) {
    *show_map = map;
}

// Only automatic raw-image frame advancement is ignored. A user restarting
// playback has a new session, and changes to source/options/camera stay guarded.

// Raw HVA natural ticks change only these three frame observations.

fn bound_composition_response(mut response: Value) -> Result<Value> {
    const MAX_BYTES: usize = 16384;
    response["max_response_utf8_bytes"] = json!(MAX_BYTES);
    while serde_json::to_vec(&response)?.len() > MAX_BYTES {
        let page = response
            .get_mut("source_page")
            .context("Composition metadata exceeds the 16KiB response budget")?;
        let text = page["text"].as_str().context("Missing source page text")?;
        let mut end = text.len() / 2;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        ensure!(
            end > 0,
            "Composition metadata exceeds the 16KiB response budget"
        );
        let text = text[..end].to_owned();
        let next = page["offset"].as_u64().context("Missing source offset")? + end as u64;
        page["text"] = json!(text);
        page["utf8_bytes"] = json!(end);
        page["next_offset"] = json!(next);
        page["next_arguments"] = json!({"source_page":{
            "layer_index":page["layer_index"],"content_id":page["content_id"],
            "offset":next,"limit":page["limit"]
        }});
    }
    Ok(response)
}

impl Surface {
    pub(super) fn handle_composition(
        &mut self,
        call: &Call,
        view: &mut crate::map_view::MapView,
        show_map: &mut bool,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ra2_map_mcp::tools::validate(&call.tool, &call.arguments)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let mut before = view.agent_composition_state(ctx);
        before["map_page"] = json!(*show_map);
        let mut document_effect = false;
        let mut job_id = None;
        let pages = if call.tool == "editor_composition_state" {
            let request: CompositionState = serde_json::from_value(call.arguments.clone())?;
            job_id = request.job_id;
            if let Some(source) = request.source_page {
                if job_id.is_some() {
                    view.agent_composition_observation(&call.client, job_id.as_deref())?;
                }
                return bound_composition_response(json!({
                    "source_page":view.agent_composition_source_page(&source)?,
                    "identity":{"draft_id":before["draft_id"],"draft_revision":before["draft_revision"],
                        "document":before["document"]},
                    "source":"retained_composition_source","effect":"read_only","undo_policy":"no_map_history"
                }));
            }
            view.agent_composition_observation(&call.client, job_id.as_deref())?;
            view.agent_composition_page(request.offset, request.limit)?
        } else {
            let request: CompositionEdit = serde_json::from_value(call.arguments.clone())?;
            ensure!(
                self.composition_contexts
                    .iter()
                    .any(|c| c.client == call.client
                        && c.id == request.context_id
                        && c.state == before),
                "Composition context expired, belongs to another client or changed; read editor_composition_state"
            );
            document_effect = matches!(request.operation, CompositionOperation::Apply { .. });
            view.agent_composition_edit(&request.operation, &call.client, show_map, ctx)?;
            json!({})
        };
        let mut state = view.agent_composition_state(ctx);
        state["map_page"] = json!(*show_map);
        let id = capture_identity(
            &mut self.composition_contexts,
            &call.client,
            &state,
            "composition-context",
        );
        let mut response = json!({"composition_context_id":id,"state":state,"effect":if document_effect{"document_edit"}else{"composition_draft"},"undo_policy":if document_effect{"single_map_transaction"}else{"no_map_history"},"edit_tool":"editor_composition_edit","observation":view.agent_composition_observation(&call.client,job_id.as_deref())?});
        if call.tool == "editor_composition_edit" {
            response["applied"] = json!(true);
            response["changed"] = json!(before != response["state"]);
        }
        if let Some(pages) = pages.as_object() {
            for (key, value) in pages {
                response[key] = value.clone();
            }
        }
        Ok(response)
    }

    pub(super) fn handle_map_ui_view(
        &mut self,
        call: &Call,
        view: &mut crate::map_view::MapView,
        show_map: &mut bool,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ra2_map_mcp::tools::validate(&call.tool, &call.arguments)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let current = view.agent_map_ui_view_state(ctx)?;
        let current_baseline = map_ui_view_baseline(current.clone());
        if call.tool == "editor_map_ui_view_edit" {
            let request: MapUiViewEdit = serde_json::from_value(call.arguments.clone())?;
            ensure!(
                self.map_ui_contexts.iter().any(|c| c.client == call.client
                    && c.id == request.context_id
                    && c.state == current_baseline),
                "Map UI view context expired, belongs to another client or changed; read editor_map_ui_view_state"
            );
            view.agent_map_ui_view_edit(&request.operation, ctx)?;
            if matches!(request.operation, MapUiViewOperation::Show) {
                set_page(show_map, true);
            }
        }
        let state = if call.tool == "editor_map_ui_view_edit" {
            view.agent_map_ui_view_state(ctx)?
        } else {
            current
        };
        let next_baseline = map_ui_view_baseline(state.clone());
        let id = capture_identity(
            &mut self.map_ui_contexts,
            &call.client,
            &next_baseline,
            "map-ui-view-context",
        );
        let mut response = json!({"view_context_id":id,"state":state,"effect":"presentation_only","edit_tool":"editor_map_ui_view_edit"});
        response["image_availability"] = Self::ui_image_availability(view, *show_map, ctx);
        if call.tool == "editor_map_ui_view_edit" {
            response["applied"] = json!(true);
            response["changed"] = json!(next_baseline != current_baseline);
            response["undo_policy"] = json!("no_map_history");
        }
        Ok(response)
    }
    pub(super) fn handle_graph(
        &mut self,
        call: &Call,
        view: &mut crate::map_view::MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ra2_map_mcp::tools::validate(&call.tool, &call.arguments)
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        let current = view.agent_graph_state()?;
        let pages = if call.tool == "editor_mission_graph_state" {
            let request: MissionGraphState = serde_json::from_value(call.arguments.clone())?;
            view.agent_graph_pages(&request)?
        } else {
            ensure!(
                call.tool == "editor_mission_graph_edit",
                "Unknown mission graph tool"
            );
            let request: MissionGraphEdit = serde_json::from_value(call.arguments.clone())?;
            let baseline=self.graph_contexts.iter().find(|c|c.id==request.context_id&&c.client==call.client).context("Graph context expired or belongs to another client; read editor_mission_graph_state")?;
            ensure!(
                baseline.state == current,
                "Mission document or graph changed; read editor_mission_graph_state"
            );
            view.agent_graph_edit(&request.operation)?;
            ctx.request_repaint();
            json!({})
        };
        let state = view.agent_graph_state()?;
        let id = capture_identity(
            &mut self.graph_contexts,
            &call.client,
            &state,
            "graph-context",
        );
        let mut response = json!({"graph_context_id":id,"state":state,"effect":"presentation_only","edit_tool":"editor_mission_graph_edit"});
        if call.tool == "editor_mission_graph_edit" {
            response["applied"] = json!(true);
            response["changed"] = json!(current != response["state"]);
            response["undo_policy"] = json!("no_map_history");
        }
        for (key, value) in pages.as_object().unwrap() {
            response[key] = value.clone();
        }
        Ok(response)
    }

    fn capture_view(&mut self, client: &str, state: Value) -> Value {
        let id = capture_identity(
            &mut self.view_contexts,
            client,
            &map_view_baseline(state.clone()),
            "view-context",
        );
        json!({"view_context_id":id,"state":state,"effect":"presentation_only","edit_tool":"editor_map_view_edit"})
    }
    pub(super) fn handle_view(
        &mut self,
        call: &Call,
        view: &mut crate::map_view::MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ra2_map_mcp::tools::validate(&call.tool, &call.arguments)
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let current = view.agent_view_state();
        if call.tool == "editor_map_view_state" {
            let request: MapViewState = serde_json::from_value(call.arguments.clone())?;
            let page = request
                .clipboard
                .as_ref()
                .map(|page| view.agent_clipboard_page(page))
                .transpose()?;
            let terrain_path_page = request
                .terrain_path
                .as_ref()
                .map(|page| view.agent_terrain_path_page(page))
                .transpose()?;
            let mut response = self.capture_view(&call.client, current);
            if let Some(page) = page {
                response["clipboard_page"] = page;
            }
            if let Some(page) = terrain_path_page {
                response["state"]["terrain_path"]["page"] = page;
            }
            return Ok(response);
        }
        ensure!(
            call.tool == "editor_map_view_edit",
            "Unknown map view command"
        );
        let request: MapViewEdit = serde_json::from_value(call.arguments.clone())?;
        let baseline = self
            .view_contexts
            .iter()
            .find(|context| context.id == request.context_id && context.client == call.client)
            .context(
                "View context expired or belongs to another client; read editor_map_view_state",
            )?;
        ensure!(
            baseline.state == map_view_baseline(current.clone()),
            "Map document or view changed; read editor_map_view_state before editing"
        );
        view.agent_view_edit(&request.operations)?;
        ctx.request_repaint();
        let next = view.agent_view_state();
        let cancel = matches!(
            request.operations.as_slice(),
            [MapViewOperation::CancelInteraction]
        );
        Ok(
            json!({"applied":true,"changed":next!=current,"effect":if cancel {"interaction_cancel"}else{"presentation_only"},"undo_policy":if cancel {"no_committed_history"}else{"no_map_history"},"rollback_pending_only":cancel,"context":self.capture_view(&call.client,next)}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn composition_source_envelope_budget_keeps_utf8_and_continuation_exact() {
        let text = format!("{}{}", "\u{0001}".repeat(1800), "中文来源".repeat(20));
        let digest = vera20k_core::util::sha256::sha256_hex(text.as_bytes());
        let response = json!({"state":{"metadata":"x".repeat(8000)},"source_page":{
            "layer_index":2,"content_id":digest,"full_sha256":digest,
            "offset":0,"limit":2048,"text":text,"utf8_bytes":text.len(),
            "total_utf8_bytes":text.len(),"next_offset":null,"next_arguments":null
        }});
        assert!(serde_json::to_vec(&response).unwrap().len() > 16384);
        let bounded = bound_composition_response(response).unwrap();
        assert!(serde_json::to_vec(&bounded).unwrap().len() <= 16384);
        let page = &bounded["source_page"];
        let count = page["utf8_bytes"].as_u64().unwrap() as usize;
        assert!(count > 0 && count < text.len() && text.is_char_boundary(count));
        assert_eq!(page["text"], &text[..count]);
        assert_eq!(page["next_offset"], count);
        assert_eq!(
            page["next_arguments"]["source_page"],
            json!({
                "layer_index":2,"content_id":digest,"offset":count,"limit":2048
            })
        );
        assert_eq!(page["full_sha256"], digest);
        assert_eq!(page["total_utf8_bytes"], text.len());
        assert!(bound_composition_response(json!({"state":"x".repeat(17000)})).is_err());
    }

    #[test]
    fn composition_source_route_ignores_large_retained_import_output_and_preserves_normal_reads() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.editor.refresh = false;
        let mut surface = Surface::default();
        let mut map_page = false;
        let read = call("editor_composition_state", json!({}));
        let initial = surface
            .handle_composition(&read, &mut view, &mut map_page, &ctx)
            .unwrap();
        surface.handle_composition(&call("editor_composition_edit", json!({
            "context_id":initial["composition_context_id"],"request_id":"begin-source-read","operation":{"op":"begin"}
        })), &mut view, &mut map_page, &ctx).unwrap();
        let path = format!("H:\\{}\\source.map", "中文来源目录".repeat(1400));
        assert!(path.len() > 16384);
        let index = view.agent_fixture_composition_retained_source(&read.client, &path);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let normal = surface
            .handle_composition(&read, &mut view, &mut map_page, &ctx)
            .unwrap();
        assert!(serde_json::to_vec(&normal).unwrap().len() > 16384);
        assert_eq!(normal["observation"]["last_job"]["output"]["source"], path);
        assert!(normal.get("max_response_utf8_bytes").is_none());
        let digest = vera20k_core::util::sha256::sha256_hex(path.as_bytes());
        let mut arguments = json!({"source_page":{
            "layer_index":index,"content_id":digest,"offset":0,"limit":2048
        }});
        let mut collected = String::new();
        let mut pages = 0;
        loop {
            let response = surface
                .handle_composition(
                    &call("editor_composition_state", arguments),
                    &mut view,
                    &mut map_page,
                    &ctx,
                )
                .unwrap();
            assert!(serde_json::to_vec(&response).unwrap().len() <= 16384);
            assert_eq!(response["effect"], "read_only");
            assert_eq!(
                response["identity"]["draft_id"],
                normal["state"]["draft_id"]
            );
            assert_eq!(
                response["identity"]["draft_revision"],
                normal["state"]["draft_revision"]
            );
            assert!(response.get("observation").is_none());
            assert!(response.get("state").is_none());
            assert!(response.get("layers").is_none());
            let page = &response["source_page"];
            assert_eq!(page["offset"], collected.len());
            assert_eq!(page["full_sha256"], digest);
            assert_eq!(page["total_utf8_bytes"], path.len());
            let text = page["text"].as_str().unwrap();
            assert_eq!(page["utf8_bytes"], text.len());
            collected.push_str(text);
            pages += 1;
            if page["next_offset"].is_null() {
                break;
            }
            assert_eq!(page["next_offset"], collected.len());
            arguments = page["next_arguments"].clone();
        }
        assert!(pages > 1);
        assert_eq!(collected, path);
        let shown = surface.handle_composition(&call("editor_composition_edit", json!({
            "context_id":normal["composition_context_id"],"request_id":"show-large-import","operation":{"op":"show"}
        })), &mut view, &mut map_page, &ctx).unwrap();
        assert_eq!(shown["applied"], true);
        assert!(map_page);
        assert_eq!(shown["observation"]["last_job"]["output"]["source"], path);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn composition_surface_contexts_are_client_bound_paginated_and_stale_safe() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.editor.refresh = false;
        let mut surface = Surface::default();
        let mut page = false;
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let read = call("editor_composition_state", json!({}));
        let initial = surface
            .handle_composition(&read, &mut view, &mut page, &ctx)
            .unwrap();
        assert_eq!(initial["state"]["open"], false);
        assert_eq!(initial["layers"]["total"], 0);
        let begin = call(
            "editor_composition_edit",
            json!({"context_id":initial["composition_context_id"],"request_id":"begin","operation":{"op":"begin"}}),
        );
        let mut foreign = begin.clone();
        foreign.client = "other".into();
        assert!(
            surface
                .handle_composition(&foreign, &mut view, &mut page, &ctx)
                .is_err()
        );
        let opened = surface
            .handle_composition(&begin, &mut view, &mut page, &ctx)
            .unwrap();
        assert_eq!(opened["state"]["open"], true);
        assert!(!page);
        assert!(
            surface
                .handle_composition(&begin, &mut view, &mut page, &ctx)
                .is_err()
        );
        let page1 = surface
            .handle_composition(
                &call("editor_composition_state", json!({"limit":1})),
                &mut view,
                &mut page,
                &ctx,
            )
            .unwrap();
        assert_eq!(
            page1["composition_context_id"],
            opened["composition_context_id"]
        );
        assert_eq!(page1["layers"]["items"][0]["index"], 0);
        let edit = call(
            "editor_composition_edit",
            json!({"context_id":opened["composition_context_id"],"request_id":"offset","operation":{"op":"layers","operations":[{"op":"offset","index":0,"value":[7,-9]}]}}),
        );
        let changed = surface
            .handle_composition(&edit, &mut view, &mut page, &ctx)
            .unwrap();
        assert_ne!(
            changed["composition_context_id"],
            opened["composition_context_id"]
        );
        assert!(
            surface
                .handle_composition(&edit, &mut view, &mut page, &ctx)
                .is_err()
        );
        let cancelled=surface.handle_composition(&call("editor_composition_edit",json!({"context_id":changed["composition_context_id"],"request_id":"cancel","operation":{"op":"cancel"}})),&mut view,&mut page,&ctx).unwrap();
        assert_eq!(cancelled["state"], initial["state"]);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert!(!page);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    fn call(tool: &str, arguments: Value) -> Call {
        Call {
            client: "surface-test".into(),
            tool: tool.into(),
            arguments,
        }
    }

    #[test]
    fn map_ui_view_context_survives_async_art_measurement_and_reports_complete_state() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        view.editor.refresh = false;
        let fixture = ra2_map_assets::test_support::Fixture::new();
        let pcx = vera20k_core::assets::pcx_file::encode_direct_rgb(
            37,
            19,
            &[55, 130, 205].repeat(37 * 19),
        )
        .unwrap();
        std::fs::write(fixture.0.join("logo.pcx"), pcx).unwrap();
        let install = fixture.install();
        let mut scene = crate::test_support::terrain_scene();
        scene.mission_resources = install.mission_resources();
        view.scene = Some(scene);
        let doc = view.editor.document_mut_for_test().unwrap();
        doc.set_ini("VeraUI", "Parts", Some(b"Logo".to_vec()))
            .unwrap();
        doc.set_ini("VeraUI.Logo", "Type", Some(b"Image".to_vec()))
            .unwrap();
        doc.set_ini("VeraUI.Logo", "Art", Some(b"logo.pcx".to_vec()))
            .unwrap();
        crate::map_ui_layout::begin_session(&ctx, doc.id);
        crate::map_ui_layout::view::select(
            &ctx,
            &crate::map_ui_layout::Draft::read(doc),
            Some("Logo"),
        )
        .unwrap();
        let original = doc.snapshot().bytes().unwrap();
        let revision = doc.edit_revision();
        let mut surface = Surface::default();
        let mut show_map = false;
        let read = call("editor_map_ui_view_state", json!({}));
        let pending = surface
            .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert_eq!(
            pending["state"]["selected_geometry"]["art_status"],
            "pending"
        );
        assert_eq!(
            pending["state"]["selected_geometry"]["natural_size"],
            json!([0, 0])
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        loop {
            let state = view.agent_map_ui_view_state(&ctx).unwrap();
            if state["selected_geometry"]["art_status"] == "ready" {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "art preview did not finish: {state}"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Apply the original lease before taking another Surface read. A no-op
        // fit must not claim that asynchronous measurement changed the controls.
        let fit = call(
            "editor_map_ui_view_edit",
            json!({"context_id":pending["view_context_id"],"request_id":"fit-after-art","operation":{"op":"fit"}}),
        );
        let ready = surface
            .handle_map_ui_view(&fit, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert_eq!(ready["applied"], true);
        assert_eq!(ready["changed"], false);
        assert_eq!(ready["view_context_id"], pending["view_context_id"]);
        assert_eq!(ready["state"]["selected_geometry"]["art_status"], "ready");
        assert_eq!(
            ready["state"]["selected_geometry"]["natural_size"],
            json!([37, 19])
        );
        assert_eq!(ready["state"]["selected_geometry"]["size"], json!([37, 19]));
        assert_eq!(
            surface
                .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
                .unwrap()["view_context_id"],
            pending["view_context_id"]
        );
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_ui_view_context_still_rejects_manual_selection_configuration_document_and_resources() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        view.editor.refresh = false;
        view.scene = Some(crate::test_support::terrain_scene());
        let doc = view.editor.document_mut_for_test().unwrap();
        doc.set_ini("VeraUI", "Parts", Some(b"First,Second".to_vec()))
            .unwrap();
        for name in ["First", "Second"] {
            doc.set_ini(&format!("VeraUI.{name}"), "Type", Some(b"Bar".to_vec()))
                .unwrap();
        }
        crate::map_ui_layout::begin_session(&ctx, doc.id);
        let draft = crate::map_ui_layout::Draft::read(doc);
        crate::map_ui_layout::view::select(&ctx, &draft, Some("First")).unwrap();
        let mut surface = Surface::default();
        let mut show_map = false;
        let read = call("editor_map_ui_view_state", json!({}));
        for change in ["selection", "configuration", "document", "resources"] {
            let before = surface
                .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
                .unwrap();
            match change {
                "selection" => {
                    crate::map_ui_layout::view::select(&ctx, &draft, Some("Second")).unwrap()
                }
                "configuration" => {
                    let mut configuration = crate::map_ui_layout::view::Configuration::read(&ctx);
                    configuration.zoom = 2.;
                    configuration.publish(&ctx).unwrap();
                }
                "document" => {
                    let doc = view.editor.document_mut_for_test().unwrap();
                    doc.set_ini("Basic", "Name", Some(b"manual edit".to_vec()))
                        .unwrap();
                    doc.commit("manual edit");
                }
                "resources" => {
                    let scene = view.scene.as_mut().unwrap();
                    let mut revision = scene.revision.as_ref().clone();
                    revision.resources.push_str("-refreshed");
                    scene.revision = std::sync::Arc::new(revision);
                }
                _ => unreachable!(),
            }
            let fit = call(
                "editor_map_ui_view_edit",
                json!({"context_id":before["view_context_id"],"request_id":format!("stale-{change}"),"operation":{"op":"fit"}}),
            );
            let error = surface
                .handle_map_ui_view(&fit, &mut view, &mut show_map, &ctx)
                .unwrap_err();
            assert!(
                error.to_string().contains("context expired"),
                "{change}: {error:#}"
            );
            let after = surface
                .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
                .unwrap();
            assert_ne!(
                before["view_context_id"], after["view_context_id"],
                "{change}"
            );
        }
        assert_eq!(
            crate::map_ui_layout::view::Configuration::read(&ctx).zoom,
            2.
        );
        assert_eq!(
            crate::map_ui_layout::view::selected(&ctx, &draft).as_deref(),
            Some("Second")
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_ui_view_is_shared_atomic_client_bound_and_preserves_document() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        view.editor.refresh = false;
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("VeraUI", "Parts", Some(b"Actual".to_vec()))
            .unwrap();
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini("VeraUI.Actual", "Type", Some(b"Bar".to_vec()))
            .unwrap();
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let revision = view.editor.document().unwrap().edit_revision();
        let dirty = view.editor.dirty();
        let mut surface = Surface::default();
        let mut show_map = false;
        let read = call("editor_map_ui_view_state", json!({}));
        let initial = surface
            .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert!(!view.layout_workspace_active() && !show_map);
        let configure = call(
            "editor_map_ui_view_edit",
            json!({"context_id":initial["view_context_id"],"request_id":"configure","operation":{"op":"configure","configuration":{"screen":[1234,987],"zoom":2.5,"pan_points":[42,-77],"preview_only":true,"grid":false,"snap":false,"grid_step":16}}}),
        );
        let mut foreign = configure.clone();
        foreign.client = "other".into();
        assert!(
            surface
                .handle_map_ui_view(&foreign, &mut view, &mut show_map, &ctx)
                .is_err()
        );
        let configured = surface
            .handle_map_ui_view(&configure, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert_eq!(
            serde_json::from_value::<crate::map_ui_layout::view::Configuration>(
                configured["state"]["configuration"].clone()
            )
            .unwrap(),
            serde_json::from_value::<crate::map_ui_layout::view::Configuration>(
                configure.arguments["operation"]["configuration"].clone()
            )
            .unwrap()
        );
        assert_eq!(
            crate::map_ui_layout::view::Configuration::read(&ctx).screen,
            [1234, 987]
        );
        assert!(
            surface
                .handle_map_ui_view(&configure, &mut view, &mut show_map, &ctx)
                .is_err(),
            "stale baseline accepted"
        );
        let mut bad = configure.clone();
        bad.arguments["context_id"] = configured["view_context_id"].clone();
        bad.arguments["operation"]["configuration"]["screen"] = json!([1, 987]);
        assert!(
            surface
                .handle_map_ui_view(&bad, &mut view, &mut show_map, &ctx)
                .is_err()
        );
        assert_eq!(
            surface
                .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
                .unwrap()["state"],
            configured["state"]
        );
        let select = call(
            "editor_map_ui_view_edit",
            json!({"context_id":configured["view_context_id"],"request_id":"select","operation":{"op":"select","name":"actual"}}),
        );
        let selected = surface
            .handle_map_ui_view(&select, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert_eq!(selected["state"]["selected"], "Actual");
        let show = call(
            "editor_map_ui_view_edit",
            json!({"context_id":selected["view_context_id"],"request_id":"show","operation":{"op":"show"}}),
        );
        surface
            .handle_map_ui_view(&show, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert!(show_map && view.layout_workspace_active());
        let state = surface
            .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
            .unwrap();
        let hide = call(
            "editor_map_ui_view_edit",
            json!({"context_id":state["view_context_id"],"request_id":"hide","operation":{"op":"hide"}}),
        );
        surface
            .handle_map_ui_view(&hide, &mut view, &mut show_map, &ctx)
            .unwrap();
        assert!(!view.layout_workspace_active() && show_map);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert_eq!(view.editor.dirty(), dirty);
        view.editor.replace_document_for_test(None);
        assert!(
            surface
                .handle_map_ui_view(&read, &mut view, &mut show_map, &ctx)
                .is_err()
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn graph_response_with_workspace_and_two_pages_stays_under_client_budget() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let doc = view.editor.document_mut_for_test().unwrap();
        for i in 0..12 {
            let id = format!("T{i:02}");
            doc.set_ini(
                "Triggers",
                &id,
                Some(format!("Neutral,<none>,{},0,1,1,1,0", "中".repeat(100)).into_bytes()),
            )
            .unwrap();
            doc.set_ini(
                "Actions",
                &id,
                Some(
                    ra2_map_document::mission::encode_list(&[
                        ra2_map_document::mission::action(22, "T00"),
                        ra2_map_document::mission::action(22, "T01"),
                    ])
                    .into_bytes(),
                ),
            )
            .unwrap();
        }
        let mut surface = Surface::default();
        let capture = surface
            .handle_graph(
                &call("editor_mission_graph_state", json!({})),
                &mut view,
                &ctx,
            )
            .unwrap();
        let snapshot = capture["state"]["snapshot_id"].clone();
        let result=surface.handle_graph(&call("editor_mission_graph_state",json!({"nodes":{"snapshot_id":snapshot,"offset":0,"limit":10},"edges":{"snapshot_id":snapshot,"offset":0,"limit":10}})),&mut view,&ctx).unwrap();
        assert!(
            serde_json::to_vec(&result).unwrap().len() < 7168,
            "{}",
            serde_json::to_vec(&result).unwrap().len()
        );
        assert!(result["nodes_page"]["next_offset"].is_number());
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn graph_context_guards_manual_navigation_document_changes_and_clients() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let mut surface = Surface::default();
        let read = call("editor_mission_graph_state", json!({}));
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let captured = surface.handle_graph(&read, &mut view, &ctx).unwrap();
        let edit = |context: &Value| {
            call(
                "editor_mission_graph_edit",
                json!({"context_id":context,"request_id":identity("graph-test"),"operation":{"op":"pan","delta_points":[10,20]}}),
            )
        };
        let mut foreign = edit(&captured["graph_context_id"]);
        foreign.client = "other".into();
        assert!(surface.handle_graph(&foreign, &mut view, &ctx).is_err());
        view.agent_graph_edit(&GraphOperation::Pan {
            delta_points: [3., 4.],
        })
        .unwrap();
        let manual = view.agent_graph_state().unwrap();
        assert!(
            surface
                .handle_graph(&edit(&captured["graph_context_id"]), &mut view, &ctx)
                .is_err()
        );
        assert_eq!(view.agent_graph_state().unwrap(), manual);
        let captured = surface.handle_graph(&read, &mut view, &ctx).unwrap();
        let applied = surface
            .handle_graph(&edit(&captured["graph_context_id"]), &mut view, &ctx)
            .unwrap();
        assert_eq!(applied["applied"], true);
        assert_eq!(applied["undo_policy"], "no_map_history");
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let capture = surface.handle_graph(&read, &mut view, &ctx).unwrap();
        view.scene = Some(crate::test_support::terrain_scene());
        view.agent_graph_edit(&GraphOperation::Show).unwrap();
        let shown = view.agent_graph_state().unwrap();
        assert!(
            surface
                .handle_graph(&edit(&capture["graph_context_id"]), &mut view, &ctx)
                .is_err()
        );
        assert_eq!(view.agent_graph_state().unwrap(), shown);
        let capture = surface.handle_graph(&read, &mut view, &ctx).unwrap();
        // Manual pending mission bytes are part of the graph write baseline.
        view.editor
            .document_mut_for_test()
            .unwrap()
            .set_ini(
                "Triggers",
                "MANUAL",
                Some(b"Neutral,<none>,Manual,0,1,1,1,0".to_vec()),
            )
            .unwrap();
        assert!(
            surface
                .handle_graph(&edit(&capture["graph_context_id"]), &mut view, &ctx)
                .is_err()
        );
        view.editor.refresh = true;
        assert!(surface.handle_graph(&read, &mut view, &ctx).is_err());
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_tunnel_preferences_and_uncommitted_paths_expire_view_context() {
        use ra2_map_mcp::contracts::{TunnelArt, TunnelConfiguration, TunnelDraftOperation as Op};
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let bytes = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut surface = Surface::default();
        for operation in [
            Op::Configuration {
                configuration: TunnelConfiguration {
                    auto_art: false,
                    art: TunnelArt::Auto,
                },
            },
            Op::New,
            Op::Path {
                points: vec![[20, 20], [23, 20]],
                exit_facing: 6,
            },
            Op::Truncate { keep: 2 },
        ] {
            let capture = surface
                .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
                .unwrap();
            let mut draft = view.editor.tunnel_draft();
            draft
                .plan_operation(
                    view.editor.document().unwrap(),
                    view.scene.as_ref().unwrap(),
                    &operation,
                )
                .unwrap();
            view.editor.publish_tunnel_draft(draft);
            assert!(surface.handle_view(&call("editor_map_view_edit",json!({"context_id":capture["view_context_id"],"request_id":identity("manual"),"operations":[{"op":"camera_pan","delta_world":[1,1]}]})),&mut view,&ctx).is_err());
        }
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            bytes
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancel_interaction_only_discards_the_captured_sketch_stroke() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.editor.sketch.active = true;
        let mut surface = Surface::default();
        let read = call("editor_map_view_state", json!({}));
        let cancel = |capture: &Value| {
            call(
                "editor_map_view_edit",
                json!({
                    "context_id":capture["view_context_id"],
                    "request_id":identity("cancel"),
                    "operations":[{"op":"cancel_interaction"}]
                }),
            )
        };
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = view.editor.document().unwrap().history_token(false);
        view.editor.sketch_pointer(Some([19, 20]), true, true, true);
        assert!(!view.editor.sketch.is_empty());
        let committed = view.editor.sketch_id();
        let idle = surface.handle_view(&read, &mut view, &ctx).unwrap();
        assert_eq!(idle["state"]["interaction"]["active"], false);

        view.editor
            .sketch_pointer(Some([20, 20]), true, true, false);
        let first = surface.handle_view(&read, &mut view, &ctx).unwrap();
        assert_eq!(first["state"]["available"], false);
        assert_eq!(first["state"]["interaction"]["active"], true);
        assert_eq!(first["state"]["interaction"]["gesture"], "sketch");
        view.editor
            .sketch_pointer(Some([21, 20]), false, true, false);
        assert!(
            surface
                .handle_view(&cancel(&first), &mut view, &ctx)
                .is_err()
        );
        assert!(view.editor.sketch.drawing());

        // A replacement stroke can cover the same cells as the original press.
        view.editor.cancel_operation(view.scene.as_ref().unwrap());
        view.editor
            .sketch_pointer(Some([20, 20]), true, true, false);
        assert!(
            surface
                .handle_view(&cancel(&first), &mut view, &ctx)
                .is_err()
        );
        assert!(view.editor.sketch.drawing());
        let current = surface.handle_view(&read, &mut view, &ctx).unwrap();
        let result = surface
            .handle_view(&cancel(&current), &mut view, &ctx)
            .unwrap();
        assert_eq!(result["changed"], true);
        assert_eq!(result["context"]["state"], idle["state"]);
        assert!(view.editor.sketch.active);
        assert!(!view.editor.sketch.drawing());
        view.editor
            .sketch_pointer(Some([21, 20]), false, false, true);
        assert_eq!(view.editor.sketch_id(), committed);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn cancel_interaction_uses_gui_rollback_and_rejects_old_or_mixed_requests() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let mut scene = crate::test_support::terrain_scene();
        scene.brushes[0].raw = 1;
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.editor.tool = crate::editing::Tool::Terrain;
        view.editor.terrain_mode = ra2_map_scene::terrain_tools::TerrainMode::Subtile;
        view.editor.auto_lat = false;
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = view.editor.document().unwrap().history_token(false);
        view.editor.pointer(
            view.scene.as_ref().unwrap(),
            Some([20, 20]),
            true,
            true,
            false,
            None,
        );
        assert_ne!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        let mut surface = Surface::default();
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        assert_eq!(capture["state"]["available"], false);
        assert_eq!(capture["state"]["interaction"]["gesture"], "brush");
        assert!(surface.handle_view(&call("editor_map_view_edit",json!({"context_id":capture["view_context_id"],"request_id":"mixed","operations":[{"op":"cancel_interaction"},{"op":"camera_pan","delta_world":[1,1]}]})),&mut view,&ctx).is_err());
        assert!(view.editor.gesture_active());
        let result=surface.handle_view(&call("editor_map_view_edit",json!({"context_id":capture["view_context_id"],"request_id":"cancel","operations":[{"op":"cancel_interaction"}]})),&mut view,&ctx).unwrap();
        assert_eq!(result["effect"], "interaction_cancel");
        assert_eq!(result["rollback_pending_only"], true);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        assert_eq!(view.agent_view_state()["available"], true);

        view.editor.activate_tool(crate::editing::Tool::Tunnel);
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let first_draft = capture["state"]["interaction"]["tunnel"]["id"].clone();
        view.editor.cancel_operation(view.scene.as_ref().unwrap());
        view.editor.activate_tool(crate::editing::Tool::Tunnel);
        assert_ne!(first_draft, view.editor.interaction_state()["tunnel"]["id"]);
        assert!(surface.handle_view(&call("editor_map_view_edit",json!({"context_id":capture["view_context_id"],"request_id":"replaced-draft","operations":[{"op":"cancel_interaction"}]})),&mut view,&ctx).is_err());
        view.editor.pointer(
            view.scene.as_ref().unwrap(),
            Some([20, 20]),
            true,
            true,
            false,
            None,
        );
        assert!(surface.handle_view(&call("editor_map_view_edit",json!({"context_id":capture["view_context_id"],"request_id":"stale","operations":[{"op":"cancel_interaction"}]})),&mut view,&ctx).is_err());
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        surface.handle_view(&call("editor_map_view_edit",json!({"context_id":capture["view_context_id"],"request_id":"tunnel-cancel","operations":[{"op":"cancel_interaction"}]})),&mut view,&ctx).unwrap();
        let idle = view.agent_view_state();
        assert_eq!(idle["interaction"]["active"], false);
        view.agent_view_edit(&[MapViewOperation::CancelInteraction])
            .unwrap();
        assert_eq!(idle, view.agent_view_state());
        view.show_new_map();
        assert!(
            view.agent_view_edit(&[MapViewOperation::CancelInteraction])
                .is_err()
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn returned_view_context_chains_camera_writes_across_pane_layout_changes() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let scene = crate::test_support::terrain_scene();
        view.editor.attach(&scene);
        view.scene = Some(scene);
        view.agent_view_edit(&[MapViewOperation::CameraPan {
            delta_world: [0.0, 0.0],
        }])
        .unwrap();
        let mut surface = Surface::default();
        let mut state = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        for step in 0..3 {
            crate::map_view::test_support::set_canvas_size(
                &mut view,
                egui::vec2(640.0 + step as f32, 480.0),
            );
            let read = surface
                .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
                .unwrap();
            assert_eq!(read["view_context_id"], state["view_context_id"]);
            let result = surface.handle_view(&call("editor_map_view_edit", json!({"context_id":state["view_context_id"],"request_id":format!("pan-{step}"),"operations":[{"op":"camera_pan","delta_world":[10,20]}]})), &mut view, &ctx).unwrap();
            assert_ne!(
                result["context"]["view_context_id"],
                state["view_context_id"]
            );
            state = result["context"].clone();
        }
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn map_view_context_is_client_bound_and_detects_manual_view_and_document_changes() {
        let ctx = egui::Context::default();
        let (mut view, root) = crate::test_support::map_view();
        let mut scene = crate::test_support::terrain_scene();
        std::sync::Arc::make_mut(&mut scene.catalog).overlays =
            vec!["FIRST".into(), "SECOND".into()];
        let mut second = scene.brushes[0].clone();
        second.key.variant = 1;
        scene.brushes.push(second);
        view.editor.attach(&scene);
        view.scene = Some(scene);
        let mut surface = Surface::default();
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let edit = |id: &Value| {
            call(
                "editor_map_view_edit",
                json!({"context_id":id,"request_id":identity("view-test"),"operations":[{"op":"camera_pan","delta_world":[10,20]}]}),
            )
        };
        let mut foreign = edit(&capture["view_context_id"]);
        foreign.client = "other-client".into();
        assert!(surface.handle_view(&foreign, &mut view, &ctx).is_err());
        view.editor.lighting = !view.editor.lighting;
        let center = view.agent_view_state()["camera"].clone();
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_err()
        );
        assert_eq!(view.agent_view_state()["camera"], center);
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        view.editor.symmetry = crate::editing::SymmetryMode::Horizontal;
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_err()
        );
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let cell = view.scene.as_ref().unwrap().cells[0].clone();
        view.editor
            .set_view_selection(std::collections::BTreeSet::from([[cell.rx, cell.ry]]), None)
            .unwrap();
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_err()
        );
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        view.editor.radius += 1;
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_err()
        );
        for manual in 0..4 {
            let capture = surface
                .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
                .unwrap();
            match manual {
                0 => view.editor.type_id.push_str("_manual"),
                1 => view.editor.owner = "Special".into(),
                2 => view.editor.brush += 1,
                _ => view.editor.overlay_id = view.editor.overlay_id.wrapping_add(1),
            };
            assert!(
                surface
                    .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                    .is_err()
            );
        }
        for manual in 0..3 {
            let capture = surface
                .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
                .unwrap();
            let mut options = view.editor.region_configuration();
            match manual {
                0 => options.custom = !options.custom,
                1 => options.selection_action = ra2_map_mcp::contracts::SelectionAction::Add,
                _ => options.layers.aircraft = !options.layers.aircraft,
            };
            view.editor.set_region_configuration(&options);
            assert!(
                surface
                    .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                    .is_err()
            );
        }
        for manual in 0..10 {
            let capture = surface
                .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
                .unwrap();
            let mut options = view.editor.terrain_configuration();
            use ra2_map_mcp::contracts::{
                BridgeKind, CutHeight, PlateauCutMethod, RoadStyle, TerrainSide,
            };
            match manual {
                0 => options.bridge_kind = BridgeKind::LowConcrete,
                1 => options.bridge_repair_huts = !options.bridge_repair_huts,
                2 => options.cliff_high_side = TerrainSide::Right,
                3 => options.cliff_repair_base += 1,
                4 => options.cliff_brush_width += 1,
                5 => options.shore_brush_width += 1,
                6 => options.plateau_cut_method = PlateauCutMethod::TwoPoint,
                7 => options.cut_side = TerrainSide::Right,
                8 => options.cut_height = CutHeight::Fixed { level: 12 },
                _ => options.road_style = RoadStyle::Dirt,
            }
            view.editor.publish_terrain_configuration(&options);
            assert!(
                surface
                    .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                    .is_err()
            );
        }
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let clip = ra2_map_document::region::Clipboard::capture(
            view.editor.document().unwrap(),
            &std::collections::BTreeSet::from([[20, 20]]),
            Default::default(),
        )
        .unwrap();
        view.editor
            .publish_region_clipboard(Some(std::sync::Arc::new(clip)));
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_err()
        );
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let page = surface.handle_view(&call("editor_map_view_state",json!({"clipboard":{"content_id":capture["state"]["clipboard"]["content_id"],"offset":0,"limit":16}})),&mut view,&ctx).unwrap();
        assert_eq!(page["state"], capture["state"]);
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_ok()
        );
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let document = view.editor.document_mut_for_test().unwrap();
        document
            .set_ini("Basic", "Name", Some(b"manual document change".to_vec()))
            .unwrap();
        assert!(
            surface
                .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
                .is_err()
        );
        let capture = surface
            .handle_view(&call("editor_map_view_state", json!({})), &mut view, &ctx)
            .unwrap();
        let result = surface
            .handle_view(&edit(&capture["view_context_id"]), &mut view, &ctx)
            .unwrap();
        assert_eq!(
            result["context"]["state"]["camera"]["center_world"],
            json!([20., 40.])
        );
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
}
