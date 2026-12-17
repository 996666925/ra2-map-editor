//! Extension project tasks share the extension window's selected project and modules.
use super::*;
use ra2_map_mcp::{contracts::EditorJob, journal::Journal};

impl MapView {
    pub(crate) fn agent_extension_call(
        &mut self,
        call: &Call,
        ctx: &egui::Context,
        journal: Journal,
    ) -> Result<Value> {
        self.workbench.wasm_mission.agent_handle(
            call,
            &journal,
            ctx,
            &mut self.editor,
            self.scene.as_ref(),
        )
    }

    pub(crate) fn agent_extension_poll(&mut self, ctx: &egui::Context) -> Vec<(Call, Value)> {
        self.workbench
            .wasm_mission
            .agent_poll(ctx, &mut self.editor, self.scene.as_ref())
    }

    pub(crate) fn agent_extension_job(&mut self, call: &Call, request: EditorJob) -> Result<Value> {
        self.workbench.wasm_mission.agent_job(call, request)
    }
}
