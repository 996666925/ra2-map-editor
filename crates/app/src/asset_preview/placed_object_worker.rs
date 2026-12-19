//! Latest-only raster work for one object's published visual-scene snapshot.
//! All native activity sessions and their cleanup remain on this worker.
use super::building_activity_executor::{self as activity, Executor};
use crate::i18n::tr;
use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use ra2_map_scene::visual::{ObjectPreviewImage, ViewOptions, VisualScene};
use std::sync::{Arc, Condvar, Mutex};

pub(super) struct Rendered {
    pub(super) image: ObjectPreviewImage,
    pub(super) bounds: egui::Rect,
    pub(super) reference: egui::Rect,
    pub(super) draw_count: usize,
    pub(super) activity: Option<activity::Frame>,
}

/// The source Arc is retained even on failure so consumers can check ptr_eq,
/// the request ID and owner against their currently applied map snapshot.
pub(super) struct Response {
    pub(super) id: u64,
    pub(super) scene: Arc<VisualScene>,
    pub(super) owner: u64,
    pub(super) result: Result<Rendered>,
}

struct Job {
    language: crate::i18n::Language,
    id: u64,
    scene: Arc<VisualScene>,
    owner: u64,
    options: ViewOptions,
    pose: Pose,
}

enum Pose {
    Published,
    HouseBlackout,
    Activity(activity::Request),
}

#[derive(Default)]
struct State {
    last_id: u64,
    current: Option<u64>,
    pending: Option<Job>,
    response: Option<Response>,
    stopped: bool,
    reset: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// One running job, one replaceable pending job and one response slot.
/// Drop cancels cooperatively without joining a raster thread on the UI thread.
pub(super) struct Service {
    shared: Arc<Shared>,
}

impl Service {
    pub(super) fn new(ctx: egui::Context) -> Result<Self> {
        Self::spawn_renderer(
            ctx,
            ProductionRenderer::new(activity::NativeExecutor::default()),
        )
    }

    #[cfg(test)]
    fn spawn(
        ctx: egui::Context,
        render: impl FnMut(&Job, &dyn Fn() -> bool) -> Result<Rendered> + Send + 'static,
    ) -> Result<Self> {
        Self::spawn_renderer(ctx, render)
    }

    #[cfg(test)]
    pub(super) fn with_executor(
        ctx: egui::Context,
        executor: impl Executor + 'static,
    ) -> Result<Self> {
        Self::spawn_renderer(ctx, ProductionRenderer::new(executor))
    }

    fn spawn_renderer(ctx: egui::Context, mut renderer: impl Renderer + 'static) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("placed-object-preview".into())
            .spawn(move || {
                // Unwinding also reaches this guard. Pending snapshots are
                // released and try_recv reports an exited worker to the UI.
                let _exit = WorkerExit {
                    shared: Arc::clone(&worker),
                    ctx: ctx.clone(),
                };
                loop {
                    let (job, reset) = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        while state.pending.is_none() && !state.stopped && !state.reset {
                            state = worker.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stopped {
                            break;
                        }
                        (state.pending.take(), std::mem::take(&mut state.reset))
                    };
                    if reset {
                        renderer.reset();
                    }
                    let Some(job) = job else {
                        continue;
                    };
                    let _language = crate::i18n::enter(job.language);
                    let cancelled = || {
                        let state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.stopped || state.current != Some(job.id)
                    };
                    let result = renderer.render(&job, &cancelled);
                    if result.is_err() {
                        renderer.reset();
                    }
                    let published = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        if state.stopped || state.current != Some(job.id) {
                            false
                        } else {
                            state.response = Some(Response {
                                id: job.id,
                                scene: job.scene,
                                owner: job.owner,
                                result,
                            });
                            true
                        }
                    };
                    if published {
                        ctx.request_repaint();
                    }
                }
            })
            .context(tr!(object_preview.unable_start_map_object_preview_worker))?;
        Ok(Self { shared })
    }

    pub(super) fn request(
        &self,
        scene: Arc<VisualScene>,
        owner: u64,
        options: ViewOptions,
    ) -> Result<u64> {
        self.request_pose(scene, owner, options, Pose::Published)
    }

    pub(super) fn request_house_blackout(
        &self,
        scene: Arc<VisualScene>,
        owner: u64,
        options: ViewOptions,
    ) -> Result<u64> {
        self.request_pose(scene, owner, options, Pose::HouseBlackout)
    }

    pub(super) fn request_activity(
        &self,
        scene: Arc<VisualScene>,
        owner: u64,
        options: ViewOptions,
        request: activity::Request,
    ) -> Result<u64> {
        self.request_pose(scene, owner, options, Pose::Activity(request))
    }

    fn request_pose(
        &self,
        scene: Arc<VisualScene>,
        owner: u64,
        options: ViewOptions,
        pose: Pose,
    ) -> Result<u64> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !state.stopped,
            tr!(object_preview.map_object_preview_worker_stopped)
        );
        let id = state
            .last_id
            .checked_add(1)
            .context(tr!(object_preview.map_object_preview_request_ids_exhausted))?;
        state.last_id = id;
        state.current = Some(id);
        state.pending = Some(Job {
            language: crate::i18n::selected_language(),
            id,
            scene,
            owner,
            options,
            pose,
        });
        state.response = None;
        self.shared.wake.notify_one();
        Ok(id)
    }

    pub(super) fn try_recv(&self) -> Result<Option<Response>> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let response = state
            .response
            .take()
            .filter(|response| Some(response.id) == state.current);
        if response.is_some() {
            return Ok(response);
        }
        if state.stopped {
            bail!(tr!(object_preview.map_object_preview_worker_stopped));
        }
        Ok(None)
    }

    pub(super) fn cancel(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        // Cancellation has its own empty identity, including at u64::MAX.
        state.current = None;
        state.pending = None;
        state.response = None;
        state.reset = true;
        self.shared.wake.notify_one();
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.stopped = true;
        state.current = None;
        state.pending = None;
        state.response = None;
        self.shared.wake.notify_one();
    }
}

struct WorkerExit {
    shared: Arc<Shared>,
    ctx: egui::Context,
}

impl Drop for WorkerExit {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.stopped = true;
        state.pending = None;
        self.shared.wake.notify_all();
        drop(state);
        self.ctx.request_repaint();
    }
}

trait Renderer: Send {
    fn render(&mut self, job: &Job, cancelled: &dyn Fn() -> bool) -> Result<Rendered>;
    fn reset(&mut self) {}
}
impl<F> Renderer for F
where
    F: FnMut(&Job, &dyn Fn() -> bool) -> Result<Rendered> + Send,
{
    fn render(&mut self, job: &Job, cancelled: &dyn Fn() -> bool) -> Result<Rendered> {
        self(job, cancelled)
    }
}
struct ProductionRenderer<E: Executor> {
    activity: E,
    reference: Option<(std::sync::Weak<VisualScene>, u64, egui::Rect)>,
}
impl<E: Executor> ProductionRenderer<E> {
    fn new(activity: E) -> Self {
        Self {
            activity,
            reference: None,
        }
    }
    fn reference(&mut self, job: &Job, cancelled: &dyn Fn() -> bool) -> Result<egui::Rect> {
        if let Some((scene, owner, bounds)) = &self.reference
            && *owner == job.owner
            && scene.upgrade().is_some_and(|s| Arc::ptr_eq(&s, &job.scene))
        {
            return Ok(*bounds);
        }
        // A seek starting at a fully empty frame still uses the published
        // object's envelope, not a one-pixel fit that blows up the next frame.
        let bounds = job
            .scene
            .object_preview_controlled(job.owner, cancelled)?
            .bounds();
        self.reference = Some((Arc::downgrade(&job.scene), job.owner, bounds));
        Ok(bounds)
    }
}
impl<E: Executor> Renderer for ProductionRenderer<E> {
    fn render(&mut self, job: &Job, cancelled: &dyn Fn() -> bool) -> Result<Rendered> {
        ensure!(
            !cancelled(),
            tr!(object_preview.object_preview_cancelled_before_sampling)
        );
        let mut activity_frame = None;
        let mut reference = None;
        let preview = match &job.pose {
            Pose::Activity(request) => {
                ensure!(
                    job.scene.has_building_activity_pose(job.owner),
                    tr!(object_preview.building_activity_pose_unavailable_record)
                );
                reference = Some(self.reference(job, cancelled)?);
                let sample = self.activity.sample(request, cancelled)?;
                ensure!(
                    !cancelled(),
                    tr!(object_preview.building_activity_composition_cancelled)
                );
                ensure!(
                    sample.tick == request.tick,
                    tr!(object_preview.building_activity_returned_stale_tick)
                );
                activity_frame = Some(activity::Frame::from_sample(&sample));
                job.scene.object_preview_building_activity_controlled(
                    job.owner,
                    &sample.pose,
                    cancelled,
                )?
            }
            Pose::Published => {
                self.activity.reset();
                job.scene.object_preview_controlled(job.owner, cancelled)?
            }
            Pose::HouseBlackout => {
                self.activity.reset();
                job.scene
                    .object_preview_house_blackout_controlled(job.owner, cancelled)?
            }
        };
        let bounds = preview.bounds();
        let draw_count = preview.draws().len();
        let image = preview.render_controlled(job.options, cancelled)?;
        Ok(Rendered {
            image,
            bounds,
            reference: reference.unwrap_or(bounds),
            draw_count,
            activity: activity_frame,
        })
    }
    fn reset(&mut self) {
        self.activity.reset();
        self.reference = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn rendered(job: &Job) -> Rendered {
        Rendered {
            image: ObjectPreviewImage {
                size: [1, 1],
                rgba: vec![job.owner as u8, 20, 30, 255],
            },
            bounds: egui::Rect::from_min_size(egui::pos2(10., 20.), egui::vec2(1., 1.)),
            reference: egui::Rect::from_min_size(egui::pos2(10., 20.), egui::vec2(1., 1.)),
            draw_count: 2,
            activity: None,
        }
    }

    fn receive(service: &Service) -> Response {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(response) = service.try_recv().expect("worker remains available") {
                return response;
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for preview response"
            );
            thread::yield_now();
        }
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for worker state"
            );
            thread::yield_now();
        }
    }

    #[test]
    fn scene_failure_preserves_request_and_snapshot_identity() {
        let service = Service::new(egui::Context::default()).unwrap();
        let scene = Arc::new(VisualScene::default());
        let id = service
            .request(Arc::clone(&scene), 17, ViewOptions::default())
            .unwrap();
        let response = receive(&service);
        assert_eq!(response.id, id);
        assert_eq!(response.owner, 17);
        assert!(Arc::ptr_eq(&response.scene, &scene));
        assert!(response.result.is_err());
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn newest_scene_replaces_pending_and_rejects_stale_completion() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |job, cancelled| {
            started_tx
                .send((job.owner, job.options.lighting, job.options.remap))
                .unwrap();
            if job.owner == 1 {
                release_rx.recv_timeout(TIMEOUT).unwrap();
                assert!(cancelled());
            }
            Ok(rendered(job))
        })
        .unwrap();
        let first = Arc::new(VisualScene::default());
        service.request(first, 1, ViewOptions::default()).unwrap();
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), (1, true, true));

        let replaced = Arc::new(VisualScene::default());
        let replaced_weak = Arc::downgrade(&replaced);
        service
            .request(replaced, 2, ViewOptions::default())
            .unwrap();
        let newest = Arc::new(VisualScene::default());
        let options = ViewOptions {
            lighting: false,
            remap: false,
            ..ViewOptions::default()
        };
        let id = service.request(Arc::clone(&newest), 3, options).unwrap();
        assert!(replaced_weak.upgrade().is_none());
        {
            let state = service.shared.state.lock().unwrap();
            assert_eq!(state.pending.as_ref().unwrap().owner, 3);
            assert!(state.response.is_none());
        }
        release_tx.send(()).unwrap();
        let response = receive(&service);
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), (3, false, false));
        assert!(matches!(
            started_rx.try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert_eq!(response.id, id);
        assert_eq!(response.owner, 3);
        assert!(Arc::ptr_eq(&response.scene, &newest));
        let result = response.result.unwrap();
        assert_eq!(result.image.size, [1, 1]);
        assert_eq!(result.image.rgba, [3, 20, 30, 255]);
        assert_eq!(result.bounds.min, egui::pos2(10., 20.));
        assert_eq!(result.draw_count, 2);
    }

    #[test]
    fn cancel_releases_pending_snapshots_and_discards_running_completion() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |job, cancelled| {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            cancelled_tx.send(cancelled()).unwrap();
            Ok(rendered(job))
        })
        .unwrap();
        let active = Arc::new(VisualScene::default());
        let active_weak = Arc::downgrade(&active);
        service.request(active, 1, ViewOptions::default()).unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        let queued = Arc::new(VisualScene::default());
        let queued_weak = Arc::downgrade(&queued);
        service.request(queued, 2, ViewOptions::default()).unwrap();
        service.cancel();
        assert!(queued_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
        release_tx.send(()).unwrap();
        assert!(cancelled_rx.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| active_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn cancel_at_exhausted_id_still_invalidates_running_job() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |job, cancelled| {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            cancelled_tx.send(cancelled()).unwrap();
            Ok(rendered(job))
        })
        .unwrap();
        service.shared.state.lock().unwrap().last_id = u64::MAX - 1;
        let active = Arc::new(VisualScene::default());
        let active_weak = Arc::downgrade(&active);
        let id = service.request(active, 1, ViewOptions::default()).unwrap();
        assert_eq!(id, u64::MAX);
        started_rx.recv_timeout(TIMEOUT).unwrap();
        service.cancel();
        release_tx.send(()).unwrap();
        assert!(cancelled_rx.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| active_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
        assert!(
            service
                .request(Arc::new(VisualScene::default()), 2, ViewOptions::default())
                .is_err()
        );
    }
    #[test]
    fn new_request_and_cancel_release_unconsumed_responses() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |job, _| {
            if job.owner == 2 {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
            }
            Ok(rendered(job))
        })
        .unwrap();
        let old = Arc::new(VisualScene::default());
        let old_weak = Arc::downgrade(&old);
        service.request(old, 1, ViewOptions::default()).unwrap();
        wait_until(|| service.shared.state.lock().unwrap().response.is_some());
        let newest = Arc::new(VisualScene::default());
        let id = service
            .request(Arc::clone(&newest), 2, ViewOptions::default())
            .unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        assert!(old_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
        release_tx.send(()).unwrap();
        wait_until(|| service.shared.state.lock().unwrap().response.is_some());
        {
            let state = service.shared.state.lock().unwrap();
            let response = state.response.as_ref().unwrap();
            assert_eq!(response.id, id);
            assert!(Arc::ptr_eq(&response.scene, &newest));
        }
        let newest_weak = Arc::downgrade(&newest);
        drop(newest);
        service.cancel();
        assert!(newest_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn drop_cancels_running_work_and_releases_all_snapshots() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (cancelled_tx, cancelled_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |job, cancelled| {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            cancelled_tx.send(cancelled()).unwrap();
            Ok(rendered(job))
        })
        .unwrap();
        let active = Arc::new(VisualScene::default());
        let active_weak = Arc::downgrade(&active);
        service.request(active, 1, ViewOptions::default()).unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        let pending = Arc::new(VisualScene::default());
        let pending_weak = Arc::downgrade(&pending);
        service.request(pending, 2, ViewOptions::default()).unwrap();
        drop(service);
        assert!(pending_weak.upgrade().is_none());
        release_tx.send(()).unwrap();
        assert!(cancelled_rx.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| active_weak.upgrade().is_none());
    }

    #[test]
    fn worker_exit_reports_error_and_releases_pending_snapshot() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |_, _| {
            started_tx.send(()).unwrap();
            release_rx.recv_timeout(TIMEOUT).unwrap();
            panic!("injected worker exit");
        })
        .unwrap();
        service
            .request(Arc::new(VisualScene::default()), 1, ViewOptions::default())
            .unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        let pending = Arc::new(VisualScene::default());
        let pending_weak = Arc::downgrade(&pending);
        service.request(pending, 2, ViewOptions::default()).unwrap();
        release_tx.send(()).unwrap();
        wait_until(|| service.shared.state.lock().unwrap().stopped);
        assert!(pending_weak.upgrade().is_none());
        let error = match service.try_recv() {
            Err(error) => error,
            Ok(_) => panic!("exited worker must report an error"),
        };
        assert!(error.to_string().contains("已退出"));
        assert!(
            service
                .request(Arc::new(VisualScene::default()), 3, ViewOptions::default())
                .is_err()
        );
    }
    struct ResetRenderer {
        reset: mpsc::Sender<()>,
        release: mpsc::Receiver<()>,
        armed: Arc<std::sync::atomic::AtomicBool>,
    }
    impl Renderer for ResetRenderer {
        fn render(&mut self, job: &Job, _: &dyn Fn() -> bool) -> Result<Rendered> {
            Ok(rendered(job))
        }
        fn reset(&mut self) {
            if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                self.reset.send(()).unwrap();
                self.release.recv_timeout(TIMEOUT).unwrap();
            }
        }
    }
    #[test]
    fn idle_cancel_resets_off_lock_and_ui_request_drop_do_not_wait_for_teardown() {
        let (reset_tx, reset_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let armed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let service = Service::spawn_renderer(
            egui::Context::default(),
            ResetRenderer {
                reset: reset_tx,
                release: release_rx,
                armed: armed.clone(),
            },
        )
        .unwrap();
        service
            .request(Arc::new(VisualScene::default()), 1, ViewOptions::default())
            .unwrap();
        receive(&service);
        armed.store(true, std::sync::atomic::Ordering::SeqCst);
        service.cancel();
        reset_rx.recv_timeout(TIMEOUT).unwrap();
        let pending = Arc::new(VisualScene::default());
        let weak = Arc::downgrade(&pending);
        let (done_tx, done_rx) = mpsc::channel();
        let ui = thread::spawn(move || {
            service.request(pending, 2, ViewOptions::default()).unwrap();
            assert!(service.try_recv().unwrap().is_none());
            drop(service);
            done_tx.send(()).unwrap();
        });
        let nonblocking = done_rx.recv_timeout(TIMEOUT);
        release_tx.send(()).unwrap();
        ui.join().unwrap();
        nonblocking.expect("UI waited for idle process teardown");
        wait_until(|| weak.upgrade().is_none());
    }
    #[test]
    fn activity_seeks_replace_pending_and_revoke_unused_map_snapshots() {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let service = Service::spawn(egui::Context::default(), move |job, _| {
            let Pose::Activity(request) = &job.pose else {
                panic!("activity required")
            };
            started_tx.send(request.tick).unwrap();
            if request.tick == 1 {
                release_rx.recv_timeout(TIMEOUT).unwrap();
            }
            Ok(rendered(job))
        })
        .unwrap();
        let input = || {
            Arc::new(activity::InputSnapshot {
                source: ra2_map_assets::preview::PreviewSource {
                    directory: "fixture".into(),
                    resources: None,
                    theater: "TEMPERATE".into(),
                    bundled_ice: false,
                    revision: "v1".into(),
                },
                map: Arc::from(&b"[Map]\n"[..]),
                reads_ares: false,
                mode: None,
                extra_art: None,
            })
        };
        let request = |tick, input| activity::Request {
            input,
            id: "GI".into(),
            authored_health: 256,
            house_blackout: false,
            tick,
        };
        let scene = Arc::new(VisualScene::default());
        service
            .request_activity(
                scene.clone(),
                1,
                ViewOptions::default(),
                request(1, input()),
            )
            .unwrap();
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), 1);
        let obsolete = input();
        let weak = Arc::downgrade(&obsolete);
        service
            .request_activity(
                scene.clone(),
                1,
                ViewOptions::default(),
                request(2, obsolete),
            )
            .unwrap();
        let latest = service
            .request_activity(scene, 1, ViewOptions::default(), request(3, input()))
            .unwrap();
        assert!(weak.upgrade().is_none());
        release_tx.send(()).unwrap();
        assert_eq!(started_rx.recv_timeout(TIMEOUT).unwrap(), 3);
        assert_eq!(receive(&service).id, latest);
        assert!(started_rx.try_recv().is_err());
    }
}
