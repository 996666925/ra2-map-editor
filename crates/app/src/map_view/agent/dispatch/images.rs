//! Prepare snapshots on the UI thread and hand off the reply to a bounded worker.
use super::*;
use ra2_map_mcp::contracts::EditorImage;
use ra2_map_scene::terrain_catalog::AtlasSnapshot;

impl AgentUi {
    pub(super) fn queue_atlas(
        &mut self,
        pending: Pending,
        view: &mut MapView,
        ctx: &egui::Context,
    ) {
        let snapshot = self
            .atlas_snapshot(&pending.call, view, ctx)
            .map_err(ra2_map_scene::terrain_catalog::failure);
        enqueue(
            self.atlas_worker.as_ref(),
            pending,
            snapshot,
            "Terrain atlas worker unavailable",
            "Retry terrain_atlas shortly",
        );
    }

    fn atlas_snapshot(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<AtlasSnapshot> {
        if let Some(snapshot) = self.documents.terrain_atlas(call, view, ctx) {
            return snapshot;
        }
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.refresh
                && !view.editor.structural_refresh_pending()
                && view.pending.is_none(),
            "Wait for the current scene to finish loading"
        );
        let request = Deserialize::deserialize(&call.arguments)?;
        let scene = view.scene.as_ref().context("Open an editable map first")?;
        self.state
            .terrain_atlas(&call.client, &request, &view.editor, scene)
    }

    pub(super) fn queue_image(&self, pending: Pending, view: &MapView) {
        let render = self
            .image_snapshot(&pending.call, view)
            .map_err(|error| failure("image_rejected", format!("{error:#}")));
        enqueue(
            self.worker.as_ref(),
            pending,
            render,
            "Image worker is unavailable",
            "Retry editor_image shortly",
        );
    }

    fn image_snapshot(&self, call: &Call, view: &MapView) -> Result<Render> {
        let context = call.arguments["context_id"].as_str().unwrap_or_default();
        let (picture, source, result) =
            if let Some(snapshot) = self.documents.shadow_picture(call, view) {
                snapshot?
            } else if self.state.owns_context(&call.client, context) {
                let request = EditorImage::deserialize(&call.arguments)?;
                let scene = view.scene.as_ref().context("Open an editable map first")?;
                let picture = self
                    .state
                    .image(&call.client, &request, &view.editor, scene)?;
                let source = view
                    .asset_preview_source()
                    .context("Map image resources unavailable")?;
                let result = json!({
                    "preview_status": "pending",
                    "applied": false,
                    "candidate_ref": request.candidate.as_ref().map(|c| &c.plan_id),
                });
                (picture, source, result)
            } else {
                self.documents.picture(call, view)?
            };
        Ok(Render {
            picture,
            source,
            result,
        })
    }
}

pub(super) fn enqueue<T>(
    worker: Option<&ImageWorker<T>>,
    pending: Pending,
    input: Result<T, Value>,
    unavailable: &str,
    busy: &str,
) {
    let (pending, error) = match (input, worker) {
        (Err(error), _) => (pending, error),
        (Ok(_), None) => (pending, failure("image_unavailable", unavailable)),
        (Ok(input), Some((sender, _))) => match sender.try_send((pending, input)) {
            Ok(()) => return,
            Err(
                mpsc::TrySendError::Full((pending, _))
                | mpsc::TrySendError::Disconnected((pending, _)),
            ) => (pending, failure("image_queue_busy", busy)),
        },
    };
    let _ = pending.reply.send(error);
}
