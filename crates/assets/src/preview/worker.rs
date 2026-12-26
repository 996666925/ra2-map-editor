use super::backend::Backend;
use super::*;
use anyhow::{Context, bail, ensure};
use ra2_map_i18n::tr;
use std::sync::{Condvar, Mutex};

struct Job {
    language: ra2_map_i18n::Language,
    id: u64,
    refresh_epoch: u64,
    request: PreviewRequest,
}
#[derive(Default)]
struct State {
    id: u64,
    refresh_epoch: u64,
    pending: Option<Job>,
    response: Option<PreviewResponse>,
    stopped: bool,
    reset_pending: bool,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// One worker, one pending request and one response. Dropping the service cancels
/// without joining the worker on the UI thread. The worker releases its mappings
/// at the next cooperative checkpoint.
pub struct PreviewService {
    shared: Arc<Shared>,
}

enum Work<'a> {
    Request(&'a PreviewRequest, u64, &'a dyn Fn() -> bool),
    Reset,
}

impl PreviewService {
    pub fn new(ctx: egui::Context) -> Result<Self> {
        Self::with_limits(ctx, PreviewLimits::default())
    }

    pub fn with_limits(ctx: egui::Context, limits: PreviewLimits) -> Result<Self> {
        Self::with_options(ctx, limits, None)
    }

    pub fn with_picture_factory(
        ctx: egui::Context,
        limits: PreviewLimits,
        factory: Arc<dyn super::picture_session::PictureSessionFactory>,
    ) -> Result<Self> {
        Self::with_options(ctx, limits, Some(factory))
    }

    fn with_options(
        ctx: egui::Context,
        limits: PreviewLimits,
        factory: Option<Arc<dyn super::picture_session::PictureSessionFactory>>,
    ) -> Result<Self> {
        ensure!(
            limits.max_file_bytes > 0
                && limits.max_pixels > 0
                && limits.max_dimension > 0
                && limits.max_frames > 0
                && limits.max_catalog_entries > 0
                && limits.max_scan_entries > 0,
            tr!(preview.preview_resource_limits_positive)
        );
        ensure!(
            limits.max_cached_bytes >= limits.max_file_bytes.saturating_add(768),
            tr!(preview.preview_cache_fit_least_one_asset)
        );
        let mut backend: Option<Backend> = None;
        let mut epoch = 0;
        Self::spawn_runtime(ctx, move |work| {
            let Work::Request(request, refresh_epoch, cancelled) = work else {
                // Runs on the worker, including idle cancellation; never join a
                // child/pipe thread on the UI thread.
                backend = None;
                return None;
            };
            let mut available_catalog = None;
            let outcome = recover_request(|| {
                if backend
                    .as_ref()
                    .is_none_or(|b| b.source != request.source || b.mix.file != request.mix.file)
                    || epoch != refresh_epoch
                {
                    // Never retain two installations or reuse a failed context.
                    backend = None;
                    epoch = refresh_epoch;
                    match Backend::open_with_mix(
                        &request.source,
                        request.mix.file.as_deref(),
                        limits,
                        cancelled,
                    ) {
                        Ok(mut opened) => {
                            if let Some(factory) = &factory {
                                opened.set_picture_factory(factory.clone());
                            }
                            backend = Some(opened);
                        }
                        Err(error) => return failed_context(error),
                    }
                }
                let backend = backend.as_mut().expect("successful open sets backend");
                if !matches!(&request.action, PreviewAction::Decode(selection) if selection.kind == AssetKind::Picture)
                {
                    backend.release_picture_decoders();
                }
                let catalog = backend.catalog.clone();
                available_catalog = Some(catalog.clone());
                if let Err(error) = backend.select_member(request.mix.member.as_ref()) {
                    return (Ok(catalog), Err(error));
                }
                let result = match &request.action {
                    PreviewAction::Thumbnail(selection) => {
                        let image = thumbnail::decode(backend, selection, cancelled);
                        // A tile never needs a second frame from a retained picture session.
                        backend.release_picture_decoders();
                        image.map(PreviewOutput::Thumbnail)
                    }
                    PreviewAction::Video(name) => backend
                        .open_video(name, cancelled)
                        .map(|video| PreviewOutput::Video(Box::new(video))),
                    PreviewAction::Audio(selection) => backend
                        .decode_audio(selection, cancelled)
                        .map(|audio| PreviewOutput::Audio(Box::new(audio))),
                    PreviewAction::Catalog => Ok(PreviewOutput::Catalog(catalog.clone())),
                    PreviewAction::Scene3d(selection) => backend
                        .decode_scene3d(selection, cancelled)
                        .map(PreviewOutput::Scene3d),
                    PreviewAction::Model3d(selection) => backend
                        .decode_model_scene3d(selection, cancelled)
                        .map(PreviewOutput::Scene3d),
                    PreviewAction::GameModel3d(selection) => backend
                        .decode_game_model_scene3d(selection, cancelled)
                        .map(PreviewOutput::Scene3d),
                    PreviewAction::VxlRaster(selection) => backend
                        .decode_vxl_raster(selection, cancelled)
                        .map(|loaded| PreviewOutput::VxlRaster(Box::new(loaded))),
                    PreviewAction::ObjectShp(frame) => backend
                        .decode_object_shp(frame, cancelled)
                        .map(|loaded| PreviewOutput::Loaded(Box::new(loaded))),
                    PreviewAction::Decode(selection) => backend
                        .decode(selection, cancelled)
                        .map(|loaded| PreviewOutput::Loaded(Box::new(loaded))),
                };
                if result.is_err() {
                    backend.release_picture_decoders();
                }
                (Ok(catalog), result)
            });
            Some(match outcome {
                Ok(result) => result,
                Err(error) => {
                    backend = None;
                    let catalog = available_catalog.ok_or_else(|| anyhow::anyhow!("{error:#}"));
                    (catalog, Err(error))
                }
            })
        })
    }

    #[cfg(test)]
    fn spawn(
        ctx: egui::Context,
        mut run: impl FnMut(
            &PreviewRequest,
            u64,
            &dyn Fn() -> bool,
        ) -> (Result<Arc<PreviewCatalog>>, Result<PreviewOutput>)
        + Send
        + 'static,
    ) -> Result<Self> {
        Self::spawn_runtime(ctx, move |work| match work {
            Work::Request(request, epoch, cancelled) => Some(run(request, epoch, cancelled)),
            Work::Reset => None,
        })
    }

    fn spawn_runtime(
        ctx: egui::Context,
        mut run: impl FnMut(Work<'_>) -> Option<(Result<Arc<PreviewCatalog>>, Result<PreviewOutput>)>
        + Send
        + 'static,
    ) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("resource-preview".into())
            .spawn(move || {
                struct Exit(Arc<Shared>, egui::Context);
                impl Drop for Exit {
                    fn drop(&mut self) {
                        let mut state = self.0.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.stopped = true;
                        self.0.wake.notify_all();
                        drop(state);
                        self.1.request_repaint();
                    }
                }
                let _exit = Exit(worker.clone(), ctx.clone());
                loop {
                    let job = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        while state.pending.is_none() && !state.reset_pending && !state.stopped {
                            state = worker.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stopped {
                            break;
                        }
                        if state.reset_pending {
                            state.reset_pending = false;
                            None
                        } else {
                            state.pending.take()
                        }
                    };
                    let Some(job) = job else {
                        run(Work::Reset);
                        continue;
                    };
                    let _language = ra2_map_i18n::enter(job.language);
                    let cancelled = || {
                        let state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.stopped || state.id != job.id
                    };
                    let (catalog, result) =
                        run(Work::Request(&job.request, job.refresh_epoch, &cancelled))
                            .expect("request produces a result");
                    let published = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        if state.stopped || state.id != job.id {
                            false
                        } else {
                            state.response = Some(PreviewResponse {
                                id: job.id,
                                source: job.request.source,
                                catalog,
                                result,
                            });
                            true
                        }
                    };
                    if published {
                        ctx.request_repaint();
                    }
                }
                ctx.request_repaint();
            })
            .context(tr!(preview.could_not_start_asset_preview_worker))?;
        Ok(Self { shared })
    }

    pub fn request(&self, mut request: PreviewRequest) -> Result<u64> {
        request.source.theater = request.source.theater.trim().to_ascii_uppercase();
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(!state.stopped, tr!(preview.asset_preview_worker_stopped));
        state.id = state
            .id
            .checked_add(1)
            .context(tr!(preview.no_preview_request_ids_remaining))?;
        let id = state.id;
        if request.refresh {
            state.refresh_epoch = id;
        }
        // Refresh intent survives coalescing even if the next slider request
        // does not itself carry refresh=true.
        state.pending = Some(Job {
            language: ra2_map_i18n::selected_language(),
            id,
            refresh_epoch: state.refresh_epoch,
            request,
        });
        state.response = None;
        self.shared.wake.notify_one();
        Ok(id)
    }

    pub fn try_recv(&self) -> Result<Option<PreviewResponse>> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let response = state
            .response
            .take()
            .filter(|response| response.id == state.id);
        if response.is_some() {
            return Ok(response);
        }
        if state.stopped {
            bail!(tr!(preview.asset_preview_worker_stopped));
        }
        Ok(None)
    }

    /// Convenience only; use try_recv when a disconnected worker must be reported.
    pub fn take_latest(&self) -> Option<PreviewResponse> {
        self.try_recv().ok().flatten()
    }

    pub fn cancel(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        // Dropping pending is also necessary if cancellation occurs before the
        // worker has taken a request. Saturation cannot revive an old result:
        // requests refuse an exhausted counter.
        state.id = state.id.saturating_add(1);
        state.pending = None;
        state.response = None;
        state.reset_pending = true;
        self.shared.wake.notify_one();
    }

    #[cfg(test)]
    pub(super) fn for_test_recovering(
        mut run: impl FnMut(
            &PreviewRequest,
            u64,
            &dyn Fn() -> bool,
        ) -> (Result<Arc<PreviewCatalog>>, Result<PreviewOutput>)
        + Send
        + 'static,
    ) -> Self {
        Self::spawn(
            egui::Context::default(),
            move |request, epoch, cancelled| match recover_request(|| {
                run(request, epoch, cancelled)
            }) {
                Ok(result) => result,
                Err(error) => failed_context(error),
            },
        )
        .unwrap()
    }

    #[cfg(test)]
    pub(super) fn for_test(
        run: impl FnMut(
            &PreviewRequest,
            u64,
            &dyn Fn() -> bool,
        ) -> (Result<Arc<PreviewCatalog>>, Result<PreviewOutput>)
        + Send
        + 'static,
    ) -> Self {
        Self::spawn(egui::Context::default(), run).unwrap()
    }
}

impl Drop for PreviewService {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.stopped = true;
        state.pending = None;
        state.response = None;
        self.shared.wake.notify_one();
    }
}

fn failed_context(error: anyhow::Error) -> (Result<Arc<PreviewCatalog>>, Result<PreviewOutput>) {
    (Err(anyhow::anyhow!("{error:#}")), Err(error))
}

// catch_unwind protects unwind-enabled builds. The workspace release profile
// uses panic=abort: header bounds and engine fallible parsers are the primary
// defense there; a process abort cannot be recovered by any thread boundary.
fn recover_request<T>(run: impl FnOnce() -> T) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(run))
        .map_err(|_| anyhow::anyhow!(tr!(preview.asset_preview_decoder_crashed_context_reset)))
}
