//! Real map UI artboard presentation. No document edits or draft commits.
use super::*;
use anyhow::ensure;
use ra2_map_mcp::contracts::MapUiViewOperation;
use serde_json::{Value, json};
impl MapView {
    pub(crate) fn agent_map_ui_view_state(&self, ctx: &egui::Context) -> Result<Value> {
        ensure!(
            !self.loading
                && !self.sprite_library_pending
                && !self.editor.refresh
                && !self.editor.structural_refresh_pending(),
            "Wait for map/resource loading before UI preview"
        );
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        let draft = self.workbench.map_settings.agent_view_draft(doc);
        let selected_geometry = crate::map_ui_layout::view::selected_geometry(
            ctx,
            &draft,
            self.scene
                .as_ref()
                .map(|scene| scene.mission_resources.as_ref()),
        )?;
        Ok(
            json!({"document_id":doc.id.to_string(),"revision":doc.edit_revision().to_string(),"resource_revision":self.scene.as_ref().map(|s|s.revision.id()),"workspace_open":self.layout_workspace_active(),"draft_blocked":self.workbench.map_settings.agent_view_blocked(),"configuration":crate::map_ui_layout::view::Configuration::read(ctx),"selected":crate::map_ui_layout::view::selected(ctx,&draft),"selected_geometry":selected_geometry,"component_count":draft.parts.len(),"text_metrics":"estimated; dynamic values are placeholders; same GUI preview without game BitFont/CSF","screenshot_available":true}),
        )
    }
    pub(crate) fn agent_map_ui_view_edit(
        &mut self,
        op: &MapUiViewOperation,
        ctx: &egui::Context,
    ) -> Result<()> {
        self.agent_map_ui_view_guard(ctx)?;
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        let draft = self.workbench.map_settings.agent_view_draft(doc);
        match op {
            MapUiViewOperation::Configure { configuration } => {
                let value = serde_json::from_value::<crate::map_ui_layout::view::Configuration>(
                    serde_json::to_value(configuration)?,
                )?;
                value.validate()?;
                crate::map_ui_layout::begin_session(ctx, doc.id);
                value.publish(ctx)?;
            }
            MapUiViewOperation::Fit => {
                crate::map_ui_layout::begin_session(ctx, doc.id);
                let mut v = crate::map_ui_layout::view::Configuration::read(ctx);
                v.fit();
                v.publish(ctx)?;
            }
            MapUiViewOperation::Select { name } => {
                if let Some(name) = name {
                    draft.component_index(name)?;
                }
                crate::map_ui_layout::begin_session(ctx, doc.id);
                crate::map_ui_layout::view::select(ctx, &draft, name.as_deref())?;
            }
            MapUiViewOperation::Show => {
                crate::map_ui_layout::begin_session(ctx, doc.id);
                self.workbench.map_settings.enter_layout_workspace(doc);
            }
            MapUiViewOperation::Hide => {
                if self.layout_workspace_active() {
                    self.workbench.map_settings.leave_layout_workspace();
                }
            }
        }
        ctx.request_repaint();
        Ok(())
    }
    pub(crate) fn agent_map_ui_view_guard(&self, ctx: &egui::Context) -> Result<()> {
        ensure!(
            !self.editor.gesture_active()
                && !self.editor.saving
                && !ctx.text_edit_focused()
                && !crate::map_ui_layout::modal_open(ctx)
                && !self.workbench.map_settings.agent_view_blocked(),
            "Finish active interaction, focused input, map settings draft or image import before UI preview control"
        );
        // The layout workspace itself is allowed; all unrelated dialogs retain their guard.
        ensure!(
            !self.resource_committing
                && !self.workbench.management.open
                && self.pending.is_none()
                && !self.workbench.new_map
                && !self.workbench.random_map
                && !self.workbench.settings
                && !self.workbench.playtest
                && !self.workbench.help
                && !self.workbench.wasm_mission.open
                && !self.workbench.mission.open
                && !self.workbench.mission.campaign.open
                && (!self.workbench.map_settings.open || self.layout_workspace_active()),
            "Finish the current dialog before UI preview control"
        );
        ensure!(
            !self.editor.object_properties_dirty(),
            "Finish map property edits before UI preview control"
        );
        Ok(())
    }
    pub(crate) fn agent_map_ui_painted(
        &self,
        ctx: &egui::Context,
    ) -> Result<crate::map_ui_layout::view::PaintedCanvas> {
        self.agent_map_ui_view_guard(ctx)?;
        ensure!(
            self.layout_workspace_active(),
            "Show map UI workspace before requesting an image"
        );
        ensure!(
            !crate::form_edit::popup_open(ctx) && !ctx.input(|i| i.pointer.any_down()),
            "Finish popup or pointer interaction before screenshot"
        );
        let doc = self
            .editor
            .document()
            .context("Open an editable map first")?;
        let sample = crate::map_ui_layout::view::PaintedCanvas::read(ctx)
            .context("Canvas has not been painted; retry this read after a frame")?;
        ensure!(
            sample.viewport == ctx.viewport_id()
                && sample.pixels_per_point == ctx.pixels_per_point()
                && sample.configuration == crate::map_ui_layout::view::Configuration::read(ctx)
                && sample.draft == self.workbench.map_settings.agent_view_draft(doc)
                && sample.selected == crate::map_ui_layout::view::selected(ctx, &sample.draft),
            "Canvas paint changed; read current state and retry"
        );
        ensure!(
            sample.art_pending == 0,
            "UI Art is still loading; retry after it finishes"
        );
        ensure!(
            sample.visible.is_finite() && sample.visible.is_positive(),
            "No visible canvas pixels"
        );
        Ok(sample)
    }
}
