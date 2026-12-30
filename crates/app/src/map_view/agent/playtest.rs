//! Shared playtest preferences. No launch, file read or document operation.
use super::*;
use ra2_map_mcp::contracts::{PlaytestDisplay, PlaytestEdit, PlaytestPath, PlaytestState};
use std::collections::VecDeque;
use vera20k_core::util::sha256::sha256_hex;

struct Captured {
    id: String,
    client: String,
    state: Value,
}
#[derive(Default)]
pub(super) struct Settings {
    contexts: VecDeque<Captured>,
}
pub(super) fn path_preview(value: &str) -> Value {
    json!({"value":value.chars().take(96).collect::<String>(),"total_chars":value.chars().count(),"truncated":value.chars().count()>96,"sha256":sha256_hex(value.as_bytes())})
}
impl Settings {
    pub(super) fn check(&self, client: &str, id: &str, state: &Value) -> Result<()> {
        ensure!(
            self.contexts
                .iter()
                .any(|captured| captured.client == client
                    && captured.id == id
                    && captured.state == *state),
            "Playtest settings changed or context belongs to another client; read editor_playtest_state"
        );
        Ok(())
    }
    fn capture(&mut self, client: &str, state: &Value) -> String {
        if let Some(index) = self
            .contexts
            .iter()
            .position(|captured| captured.client == client && captured.state == *state)
        {
            let captured = self.contexts.remove(index).unwrap();
            let id = captured.id.clone();
            self.contexts.push_back(captured);
            return id;
        }
        if self.contexts.len() >= 48 {
            self.contexts.pop_front();
        }
        let id = identity("playtest-context");
        self.contexts.push_back(Captured {
            id: id.clone(),
            client: client.into(),
            state: state.clone(),
        });
        id
    }
    fn response(&mut self, client: &str, before: &Value, request: &PlaytestState) -> Result<Value> {
        let id = self.capture(client, before);
        let mut state = before.clone();
        let executable = before["executable"].as_str().unwrap();
        let bot = before["options"]["ai_bot"].as_str().unwrap();
        state["executable"] = path_preview(executable);
        state["options"]["ai_bot"] = path_preview(bot);
        if let Some(display) = before["options"]["display"].as_str() {
            state["options"]["display"] = path_preview(display);
        }
        state.as_object_mut().unwrap().remove("displays");
        let displays = before["displays"].as_array().unwrap();
        let offset = request.display_offset as usize;
        ensure!(offset <= displays.len(), "Display offset is out of range");
        let mut items = Vec::new();
        let mut budget = 0;
        for display in displays
            .iter()
            .skip(offset)
            .take(request.display_limit as usize)
        {
            let mut item = display.clone();
            item["id"] = path_preview(display["id"].as_str().unwrap());
            item["label"] = path_preview(display["label"].as_str().unwrap());
            let bytes = serde_json::to_vec(&item)?.len();
            if budget + bytes > 2500 {
                break;
            }
            budget += bytes;
            items.push(item);
        }
        ensure!(
            offset == displays.len() || !items.is_empty(),
            "Display item exceeds response budget"
        );
        let end = offset + items.len();
        let mut response = json!({"playtest_context_id":id,"state":state,"displays":{"items":items,"total":displays.len(),"offset":offset,"next_offset":(end<displays.len()).then_some(end)},"effect":"preferences","undo_policy":"no_map_history","edit_tool":"editor_playtest_edit"});
        if let Some(path) = request.path {
            let value = match path {
                PlaytestPath::Executable => executable,
                PlaytestPath::Bot => bot,
            };
            let offset = request.path_offset as usize;
            let total = value.chars().count();
            ensure!(offset <= total, "Path character offset is out of range");
            let text: String = value.chars().skip(offset).take(256).collect();
            let end = offset + text.chars().count();
            response["path"] = json!({"field":path,"text":text,"offset":offset,"total_chars":total,"next_offset":(end<total).then_some(end),"sha256":sha256_hex(value.as_bytes())});
        } else {
            ensure!(
                request.path_offset == 0,
                "Select a path before using path_offset"
            );
        }
        Ok(response)
    }
    pub(super) fn handle(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        let before = view.editor.playtest_control_state();
        if call.tool == "editor_playtest_state" {
            let mut response = self.response(
                &call.client,
                &before,
                &serde_json::from_value(call.arguments.clone())?,
            )?;
            response["observation"] = json!({"map_loaded":view.editor.document().is_some(),"available_starts":view.editor.playtest_map_starts(),"launch_checks_required":true});
            return Ok(response);
        }
        let request: PlaytestEdit = serde_json::from_value(call.arguments.clone())?;
        ensure!(
            self.contexts
                .iter()
                .any(|captured| captured.client == call.client
                    && captured.id == request.context_id
                    && captured.state == before),
            "Playtest settings changed or context belongs to another client; read editor_playtest_state"
        );
        ensure!(
            !view.editor.gesture_active()
                && !view.editor.object_properties_dirty()
                && !view.workbench.canvas_drag.active()
                && !view.workbench.management.dragging()
                && view.pending.is_none()
                && !ctx.text_edit_focused()
                && !ctx.input(|input| input.pointer.any_down())
                && !crate::form_edit::popup_open(ctx)
                && !crate::map_ui_layout::modal_open(ctx),
            "Finish the active input, gesture or dialog"
        );
        let mut executable = view.editor.executable.clone();
        let mut options = serde_json::to_value(&view.editor.play_options)?;
        let patch = serde_json::to_value(&request.patch)?;
        for (field, value) in patch.as_object().unwrap() {
            match field.as_str() {
                "executable" => executable = value.as_str().unwrap().into(),
                "display" => {
                    let display = match request.patch.display.as_ref().unwrap() {
                        PlaytestDisplay::Automatic => None,
                        PlaytestDisplay::Named { id } => Some(id.clone()),
                        PlaytestDisplay::Index { index } => Some(
                            before["displays"]
                                .as_array()
                                .unwrap()
                                .get(*index as usize)
                                .context("Display index is out of range")?["id"]
                                .as_str()
                                .unwrap()
                                .into(),
                        ),
                    };
                    options["display"] = json!(display);
                }
                _ => options[field] = value.clone(),
            }
        }
        view.editor
            .configure_playtest(executable, serde_json::from_value(options)?)?;
        let after = view.editor.playtest_control_state();
        let mut response = self.response(&call.client, &after, &PlaytestState::default())?;
        response["applied"] = json!(true);
        response["changed"] = json!(before != after);
        response["observation"] = json!({"map_loaded":view.editor.document().is_some(),"available_starts":view.editor.playtest_map_starts(),"launch_checks_required":true});
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn call(tool: &str, client: &str, arguments: Value) -> Call {
        Call {
            tool: tool.into(),
            client: client.into(),
            arguments,
        }
    }
    #[test]
    fn playtest_preferences_work_without_a_map_reject_atomically_and_keep_full_contexts() {
        let (mut view, root) = crate::test_support::map_view();
        view.editor.replace_document_for_test(None);
        let ctx = egui::Context::default();
        let mut settings = Settings::default();
        let before = view.editor.playtest_control_state();
        let initial = settings
            .handle(
                &call("editor_playtest_state", "a", json!({})),
                &mut view,
                &ctx,
            )
            .unwrap();
        assert!(view.editor.document().is_none());
        let edit = |context: &Value, patch: Value| {
            call(
                "editor_playtest_edit",
                "a",
                json!({"context_id":context["playtest_context_id"],"request_id":"r","patch":patch}),
            )
        };
        for patch in [
            json!({"seed":9,"speed":7}),
            json!({"executable":"ok","zoom":101}),
            json!({"display":{"op":"named","id":"missing"}}),
            json!({"display":{"op":"index","index":0}}),
            json!({"executable":"bad\npath"}),
        ] {
            assert!(
                settings
                    .handle(&edit(&initial, patch), &mut view, &ctx)
                    .is_err()
            );
            assert_eq!(view.editor.playtest_control_state(), before);
        }
        let mut foreign = edit(&initial, json!({"seed":8}));
        foreign.client = "b".into();
        assert!(settings.handle(&foreign, &mut view, &ctx).is_err());
        let changed=settings.handle(&edit(&initial,json!({"executable":"D:/游戏/尚未安装.exe","mission":true,"observer":true,"full_screen":true,"zoom":200,"mission_difficulty":2,"side":9,"color":7,"start":119,"ai":119,"ai_side":8,"difficulty":3,"credits":2147483647u32,"speed":8,"units":255,"tech":0,"superweapons":false,"dropship_loadout":true,"automation_allowed":true,"crates":true,"short_game":true,"fog_of_war":"off","seed":-7,"display":{"op":"automatic"}})),&mut view,&ctx).unwrap();
        assert_eq!(changed["changed"], true);
        assert_eq!(view.editor.play_options.ai, 119);
        assert!(view.editor.play_options.dropship_loadout);
        assert!(view.editor.play_options.automation_allowed);
        assert_eq!(view.editor.play_options.seed, -7);
        assert_eq!(changed["state"]["options"]["fog_of_war"], "off");
        assert!(view.editor.process.is_none() && !view.editor.launching);
        assert!(view.editor.document().is_none());
        let actual = view.editor.playtest_control_state();
        assert!(
            settings
                .handle(&edit(&initial, json!({"seed":3})), &mut view, &ctx)
                .is_err()
        );
        assert_eq!(view.editor.playtest_control_state(), actual);
        // An external Bot choice is part of the complete preferences baseline.
        view.editor.play_options.ai_bot = "C:/chosen.wasm".into();
        assert!(
            settings
                .handle(&edit(&changed, json!({"seed":4})), &mut view, &ctx)
                .is_err()
        );
        view.editor.launching = true;
        view.workbench.playtest = true;
        let preparing = settings
            .handle(
                &call("editor_playtest_state", "a", json!({})),
                &mut view,
                &ctx,
            )
            .unwrap();
        settings
            .handle(&edit(&preparing, json!({"seed":-18})), &mut view, &ctx)
            .unwrap();
        assert!(view.editor.launching && view.editor.process.is_none());
        assert_eq!(view.editor.play_options.seed, -18);
        view.editor.launching = false;
        drop(view);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn playtest_long_path_pages_keep_complete_text_hash_and_response_budget() {
        let mut settings = Settings::default();
        let path = "中\\\"".repeat(1365);
        let state = json!({"executable":path,"options":{"ai_bot":path,"display":null},"launch_state":"idle","displays":(0..19).map(|index|json!({"index":index,"id":"名\\\"".repeat(1000),"label":"长\\\"".repeat(1000),"size":[1920,1080],"primary":index==0})).collect::<Vec<_>>()});
        let first = settings
            .response("a", &state, &PlaytestState::default())
            .unwrap();
        assert!(serde_json::to_vec(&first).unwrap().len() < 7168);
        for field in [PlaytestPath::Executable, PlaytestPath::Bot] {
            let mut offset = 0;
            let mut restored = String::new();
            loop {
                let page = settings
                    .response(
                        "a",
                        &state,
                        &PlaytestState {
                            path: Some(field),
                            path_offset: offset,
                            ..Default::default()
                        },
                    )
                    .unwrap();
                assert_eq!(page["playtest_context_id"], first["playtest_context_id"]);
                assert!(serde_json::to_vec(&page).unwrap().len() < 7168);
                restored.push_str(page["path"]["text"].as_str().unwrap());
                match page["path"]["next_offset"].as_u64() {
                    Some(next) => offset = next as u32,
                    None => break,
                }
            }
            assert_eq!(restored, path);
        }
        let mut offset = 0;
        let mut indices = Vec::new();
        loop {
            let page = settings
                .response(
                    "a",
                    &state,
                    &PlaytestState {
                        display_offset: offset,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert!(serde_json::to_vec(&page).unwrap().len() < 7168);
            for item in page["displays"]["items"].as_array().unwrap() {
                indices.push(item["index"].as_u64().unwrap());
            }
            match page["displays"]["next_offset"].as_u64() {
                Some(next) => offset = next as u32,
                None => break,
            }
        }
        assert_eq!(indices, (0..19).collect::<Vec<_>>());
        assert!(
            settings
                .response(
                    "a",
                    &state,
                    &PlaytestState {
                        path_offset: 1,
                        ..Default::default()
                    }
                )
                .is_err()
        );
        assert!(
            settings
                .response(
                    "a",
                    &state,
                    &PlaytestState {
                        display_offset: 20,
                        ..Default::default()
                    }
                )
                .is_err()
        );
        assert_eq!(settings.contexts.len(), 1);
    }
}
