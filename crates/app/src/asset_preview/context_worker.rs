//! Latest-only work for a frozen native-context preview.
//! Register this module from asset_preview when integrating its UI consumer.
use crate::i18n::tr;
use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use ra2_map_scene::visual::ObjectPreviewImage;
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex},
};

pub(super) struct Rendered {
    pub(super) image: ObjectPreviewImage,
    pub(super) bounds: egui::Rect,
    pub(super) draw_count: usize,
}

pub(super) struct Response {
    pub(super) id: u64,
    pub(super) result: Result<Rendered>,
}

/// The closure owns its snapshot, bounded readbacks and any budget permits.
/// It must check cancellation between bounded steps. Pixel/depth validation
/// belongs to the scene renderer; this worker only bounds the job queue.
pub(super) type Render = Box<dyn FnOnce(&dyn Fn() -> bool) -> Result<Rendered> + Send + 'static>;

struct Job {
    language: crate::i18n::Language,
    id: u64,
    render: Render,
}

#[derive(Default)]
struct State {
    last_id: u64,
    current: Option<u64>,
    pending: Option<Job>,
    response: Option<Response>,
    stopped: bool,
    failure: Option<&'static str>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// One running closure, one replaceable pending closure and one response slot.
/// Request/cancel/drop never join the worker. Superseded closures and responses
/// are released outside the mutex, including closures holding budget permits.
pub(super) struct Service {
    shared: Arc<Shared>,
}

impl Service {
    pub(super) fn new(ctx: egui::Context) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("aircraft-context-preview".into())
            .spawn(move || {
                // Also runs on unexpected unwind. A fatal worker is observable
                // through try_recv/request rather than leaving the UI waiting.
                let _exit = WorkerExit {
                    shared: Arc::clone(&worker),
                    ctx: ctx.clone(),
                };
                loop {
                    let Job {
                        id,
                        render,
                        language,
                    } = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        while state.pending.is_none() && !state.stopped {
                            state = worker.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stopped {
                            break;
                        }
                        state.pending.take().expect("pending checked under lock")
                    };
                    let _language = crate::i18n::enter(language);
                    let cancelled = || {
                        let state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.stopped || state.current != Some(id)
                    };
                    match catch_unwind(AssertUnwindSafe(|| render(&cancelled))) {
                        Ok(result) => {
                            let response = Response { id, result };
                            let (published, retired) = {
                                let mut state =
                                    worker.state.lock().unwrap_or_else(|e| e.into_inner());
                                if state.stopped || state.current != Some(id) {
                                    (false, Some(response))
                                } else {
                                    (true, state.response.replace(response))
                                }
                            };
                            drop(retired);
                            if published {
                                ctx.request_repaint();
                            }
                        }
                        Err(payload) => {
                            let message = tr!(preview.native_context_preview_worker_panicked);
                            let retired = {
                                let mut state =
                                    worker.state.lock().unwrap_or_else(|e| e.into_inner());
                                state.stopped = true;
                                state.failure = Some(message);
                                let retired = (state.pending.take(), state.response.take());
                                // A stale panic still stops the service, but must
                                // not surface as a response to a newer request.
                                if state.current == Some(id) {
                                    state.response = Some(Response {
                                        id,
                                        result: Err(anyhow::anyhow!(message)),
                                    });
                                }
                                retired
                            };
                            worker.wake.notify_all();
                            ctx.request_repaint();
                            drop(retired);
                            drop(payload);
                            break;
                        }
                    }
                }
            })
            .context(tr!(preview.unable_start_native_context_preview_worker))?;
        Ok(Self { shared })
    }

    /// Replaces queued work and an unread response, invalidating a running job.
    /// IDs never wrap. Failure to allocate an ID preserves the current request.
    pub(super) fn request(&self, render: Render) -> Result<u64> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !state.stopped,
            "{}",
            state
                .failure
                .unwrap_or(tr!(preview.native_context_preview_worker_stopped))
        );
        let id = state
            .last_id
            .checked_add(1)
            .context(tr!(preview.native_context_preview_request_id_exhausted))?;
        state.last_id = id;
        state.current = Some(id);
        let retired = (
            state.pending.replace(Job {
                id,
                render,
                language: crate::i18n::selected_language(),
            }),
            state.response.take(),
        );
        drop(state);
        self.shared.wake.notify_one();
        drop(retired);
        Ok(id)
    }

    pub(super) fn try_recv(&self) -> Result<Option<Response>> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        let response = state.response.take();
        if response
            .as_ref()
            .is_some_and(|response| state.current == Some(response.id))
        {
            return Ok(response);
        }
        let failure = state.stopped.then_some(
            state
                .failure
                .unwrap_or(tr!(preview.native_context_preview_worker_stopped)),
        );
        drop(state);
        drop(response);
        if let Some(message) = failure {
            bail!(message);
        }
        Ok(None)
    }

    /// Cancellation has an empty identity, so it also works at u64::MAX.
    pub(super) fn cancel(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.current = None;
        let retired = (state.pending.take(), state.response.take());
        drop(state);
        self.shared.wake.notify_one();
        drop(retired);
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.stopped = true;
        state.current = None;
        let retired = (state.pending.take(), state.response.take());
        drop(state);
        self.shared.wake.notify_one();
        drop(retired);
        // The detached worker retains only its running closure until it returns.
    }
}

struct WorkerExit {
    shared: Arc<Shared>,
    ctx: egui::Context,
}

impl Drop for WorkerExit {
    fn drop(&mut self) {
        let _language = crate::i18n::enter(crate::i18n::selected(&self.ctx));
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.stopped = true;
        state
            .failure
            .get_or_insert(tr!(preview.native_context_preview_worker_exited));
        let pending = state.pending.take();
        drop(state);
        self.shared.wake.notify_all();
        self.ctx.request_repaint();
        drop(pending);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{Weak, mpsc},
        thread,
        time::{Duration, Instant},
    };

    const TIMEOUT: Duration = Duration::from_secs(10);

    fn service() -> Service {
        Service::new(egui::Context::default()).unwrap()
    }

    fn rendered(label: u8) -> Rendered {
        Rendered {
            image: ObjectPreviewImage {
                size: [1, 1],
                rgba: vec![label, 20, 30, 255],
            },
            bounds: egui::Rect::from_min_size(egui::pos2(10., 20.), egui::vec2(1., 1.)),
            draw_count: label as usize,
        }
    }

    fn wait_until(mut ready: impl FnMut() -> bool) {
        let deadline = Instant::now() + TIMEOUT;
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "timed out waiting for context worker"
            );
            thread::yield_now();
        }
    }

    fn receive(service: &Service) -> Response {
        let mut response = None;
        wait_until(|| {
            response = service.try_recv().expect("worker remains available");
            response.is_some()
        });
        response.unwrap()
    }

    fn response_ready(service: &Service) -> bool {
        service.shared.state.lock().unwrap().response.is_some()
    }

    /// A non-cooperative bounded step: main controls its completion, enabling
    /// deterministic request/cancel/drop races without GPU work or sleeps.
    fn blocked(
        service: &Service,
        budget: Arc<()>,
    ) -> (u64, mpsc::Sender<()>, mpsc::Receiver<bool>) {
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (cancel_tx, cancel_rx) = mpsc::channel();
        let id = service
            .request(Box::new(move |cancelled| {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
                cancel_tx.send(cancelled()).unwrap();
                drop(budget);
                Ok(rendered(1))
            }))
            .unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        (id, release_tx, cancel_rx)
    }

    #[test]
    fn closure_runs_once_and_delivers_image_bounds_and_draw_count() {
        let service = service();
        let owned = Box::new(7_u8);
        let id = service
            .request(Box::new(move |cancelled| {
                assert!(!cancelled());
                // Moving the owned value out also exercises the FnOnce API.
                let value = owned;
                Ok(rendered(*value))
            }))
            .unwrap();
        let response = receive(&service);
        assert_eq!(response.id, id);
        let result = response.result.unwrap();
        assert_eq!(result.image.size, [1, 1]);
        assert_eq!(result.image.rgba, [7, 20, 30, 255]);
        assert_eq!(result.bounds.min, egui::pos2(10., 20.));
        assert_eq!(result.bounds.size(), egui::vec2(1., 1.));
        assert_eq!(result.draw_count, 7);
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn each_request_uses_the_callers_language_on_the_same_worker() {
        let service = service();
        for language in [
            crate::i18n::Language::English,
            crate::i18n::Language::Chinese,
        ] {
            let _language = crate::i18n::enter(language);
            service
                .request(Box::new(|_| bail!(tr!(common.invalid_map_context_pixels))))
                .unwrap();
            let error = receive(&service).result.err().unwrap();
            assert_eq!(error.to_string(), tr!(common.invalid_map_context_pixels));
        }
    }

    #[test]
    fn render_error_preserves_id_and_worker_accepts_next_request() {
        let service = service();
        let id = service
            .request(Box::new(|_| bail!("injected context validation failure")))
            .unwrap();
        let response = receive(&service);
        assert_eq!(response.id, id);
        assert_eq!(
            response.result.err().unwrap().to_string(),
            "injected context validation failure"
        );
        let next = service.request(Box::new(|_| Ok(rendered(9)))).unwrap();
        assert!(next > id);
        assert_eq!(receive(&service).id, next);
    }

    #[test]
    fn latest_pending_replaces_old_budget_and_stale_success_is_discarded() {
        let service = service();
        let active = Arc::new(());
        let active_weak = Arc::downgrade(&active);
        let (_, release, cancelled) = blocked(&service, active);
        let pending = Arc::new(());
        let pending_weak = Arc::downgrade(&pending);
        service
            .request(Box::new(move |_| {
                drop(pending);
                panic!("superseded pending closure must not execute");
            }))
            .unwrap();
        let latest = service.request(Box::new(|_| Ok(rendered(3)))).unwrap();
        assert!(pending_weak.upgrade().is_none());
        assert!(active_weak.upgrade().is_some());
        {
            let state = service.shared.state.lock().unwrap();
            assert_eq!(state.pending.as_ref().unwrap().id, latest);
            assert!(state.response.is_none());
        }
        release.send(()).unwrap();
        assert!(cancelled.recv_timeout(TIMEOUT).unwrap());
        let response = receive(&service);
        assert_eq!(response.id, latest);
        assert_eq!(response.result.unwrap().image.rgba[0], 3);
        assert!(active_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn replacement_after_final_cancel_check_cannot_publish_old_result() {
        let service = service();
        let (checked_tx, checked_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        service
            .request(Box::new(move |cancelled| {
                assert!(!cancelled());
                checked_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
                // No further cancellation check: publication must close this race.
                Ok(rendered(1))
            }))
            .unwrap();
        checked_rx.recv_timeout(TIMEOUT).unwrap();
        let latest = service.request(Box::new(|_| Ok(rendered(2)))).unwrap();
        release_tx.send(()).unwrap();
        let response = receive(&service);
        assert_eq!(response.id, latest);
        assert_eq!(response.result.unwrap().draw_count, 2);
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn stale_error_does_not_replace_latest_response() {
        let service = service();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        service
            .request(Box::new(move |_| {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
                bail!("stale render failure")
            }))
            .unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        let latest = service.request(Box::new(|_| Ok(rendered(4)))).unwrap();
        release_tx.send(()).unwrap();
        let response = receive(&service);
        assert_eq!(response.id, latest);
        assert!(response.result.is_ok());
    }

    #[test]
    fn cancel_releases_pending_budget_and_running_work_is_cooperative() {
        let service = service();
        let active = Arc::new(());
        let active_weak = Arc::downgrade(&active);
        let (_, release, cancelled) = blocked(&service, active);
        let pending = Arc::new(());
        let pending_weak = Arc::downgrade(&pending);
        service
            .request(Box::new(move |_| {
                drop(pending);
                panic!("cancelled pending closure must not execute");
            }))
            .unwrap();
        service.cancel();
        service.cancel();
        assert!(pending_weak.upgrade().is_none());
        assert!(active_weak.upgrade().is_some());
        assert!(service.try_recv().unwrap().is_none());
        release.send(()).unwrap();
        assert!(cancelled.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| active_weak.upgrade().is_none());
        let latest = service.request(Box::new(|_| Ok(rendered(8)))).unwrap();
        assert_eq!(receive(&service).id, latest);
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn unread_response_is_replaced_or_cancelled_and_never_queued() {
        let service = service();
        service.request(Box::new(|_| Ok(rendered(1)))).unwrap();
        wait_until(|| response_ready(&service));
        let (_, release, cancelled) = blocked(&service, Arc::new(()));
        assert!(!response_ready(&service));
        release.send(()).unwrap();
        assert!(!cancelled.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| response_ready(&service));
        service.cancel();
        assert!(!response_ready(&service));
        assert!(service.try_recv().unwrap().is_none());
        let latest = service.request(Box::new(|_| Ok(rendered(3)))).unwrap();
        assert_eq!(receive(&service).id, latest);
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn pending_replacement_stress_retains_only_active_and_latest_input_budgets() {
        let service = service();
        let active = Arc::new(());
        let active_weak = Arc::downgrade(&active);
        let (_, release, cancelled) = blocked(&service, active);
        let mut previous = Weak::new();
        let mut latest = 0;
        for label in 2..=64 {
            let budget = Arc::new(());
            let weak = Arc::downgrade(&budget);
            latest = service
                .request(Box::new(move |_| {
                    drop(budget);
                    Ok(rendered(label))
                }))
                .unwrap();
            assert!(previous.upgrade().is_none());
            assert!(weak.upgrade().is_some());
            assert!(active_weak.upgrade().is_some());
            assert!(!response_ready(&service));
            previous = weak;
        }
        release.send(()).unwrap();
        assert!(cancelled.recv_timeout(TIMEOUT).unwrap());
        let response = receive(&service);
        assert_eq!(response.id, latest);
        assert_eq!(response.result.unwrap().image.rgba[0], 64);
        assert!(previous.upgrade().is_none());
        assert!(active_weak.upgrade().is_none());
    }

    #[test]
    fn drop_returns_before_running_step_and_releases_pending_budget() {
        let service = service();
        let shared_weak = Arc::downgrade(&service.shared);
        let active = Arc::new(());
        let active_weak = Arc::downgrade(&active);
        let (_, release, cancelled) = blocked(&service, active);
        let pending = Arc::new(());
        let pending_weak = Arc::downgrade(&pending);
        service
            .request(Box::new(move |_| {
                drop(pending);
                panic!("dropped pending closure must not execute");
            }))
            .unwrap();
        let (dropped_tx, dropped_rx) = mpsc::channel();
        let dropper = thread::spawn(move || {
            drop(service);
            dropped_tx.send(()).unwrap();
        });
        // Release comes after acknowledgement; a joining Drop fails this test.
        dropped_rx.recv_timeout(TIMEOUT).unwrap();
        dropper.join().unwrap();
        assert!(pending_weak.upgrade().is_none());
        assert!(active_weak.upgrade().is_some());
        release.send(()).unwrap();
        assert!(cancelled.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| shared_weak.upgrade().is_none());
        assert!(active_weak.upgrade().is_none());
    }

    #[test]
    fn idle_drop_wakes_and_releases_the_detached_worker() {
        let service = service();
        let weak = Arc::downgrade(&service.shared);
        drop(service);
        wait_until(|| weak.upgrade().is_none());
    }

    #[test]
    fn panic_returns_current_id_then_reports_permanent_worker_failure() {
        let service = service();
        let id = service
            .request(Box::new(|_| panic!("injected context worker panic")))
            .unwrap();
        let response = receive(&service);
        assert_eq!(response.id, id);
        assert!(
            response
                .result
                .err()
                .unwrap()
                .to_string()
                .contains(tr!(preview.native_context_preview_worker_panicked))
        );
        assert!(
            service
                .try_recv()
                .err()
                .unwrap()
                .to_string()
                .contains(tr!(preview.native_context_preview_worker_panicked))
        );
        assert!(service.request(Box::new(|_| Ok(rendered(2)))).is_err());
    }

    #[test]
    fn stale_panic_is_detectable_and_releases_newer_pending_budget() {
        let service = service();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        service
            .request(Box::new(move |_| {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
                panic!("injected stale worker panic");
            }))
            .unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        let pending = Arc::new(());
        let pending_weak = Arc::downgrade(&pending);
        service
            .request(Box::new(move |_| {
                drop(pending);
                panic!("pending closure must be released after fatal panic");
            }))
            .unwrap();
        release_tx.send(()).unwrap();
        wait_until(|| pending_weak.upgrade().is_none());
        assert!(!response_ready(&service));
        assert!(
            service
                .try_recv()
                .err()
                .unwrap()
                .to_string()
                .contains(tr!(preview.native_context_preview_worker_panicked))
        );
        assert!(service.request(Box::new(|_| Ok(rendered(3)))).is_err());
    }

    #[test]
    fn cancelled_panic_does_not_resurrect_response() {
        let service = service();
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        service
            .request(Box::new(move |_| {
                started_tx.send(()).unwrap();
                release_rx.recv_timeout(TIMEOUT).unwrap();
                panic!("injected cancelled worker panic");
            }))
            .unwrap();
        started_rx.recv_timeout(TIMEOUT).unwrap();
        service.cancel();
        release_tx.send(()).unwrap();
        wait_until(|| service.shared.state.lock().unwrap().stopped);
        assert!(!response_ready(&service));
        assert!(service.try_recv().is_err());
    }

    #[test]
    fn exhausted_ids_preserve_unread_response_and_release_rejected_input_budget() {
        let service = service();
        service.shared.state.lock().unwrap().last_id = u64::MAX - 1;
        let id = service.request(Box::new(|_| Ok(rendered(1)))).unwrap();
        assert_eq!(id, u64::MAX);
        wait_until(|| response_ready(&service));
        let budget = Arc::new(());
        let weak = Arc::downgrade(&budget);
        assert!(
            service
                .request(Box::new(move |_| {
                    drop(budget);
                    Ok(rendered(2))
                }))
                .is_err()
        );
        assert!(weak.upgrade().is_none());
        let response = receive(&service);
        assert_eq!(response.id, id);
        assert_eq!(response.result.unwrap().image.rgba[0], 1);
        service.cancel();
        assert!(service.try_recv().unwrap().is_none());
    }

    #[test]
    fn cancel_at_maximum_id_still_invalidates_running_completion() {
        let service = service();
        service.shared.state.lock().unwrap().last_id = u64::MAX - 1;
        let active = Arc::new(());
        let active_weak = Arc::downgrade(&active);
        let (id, release, cancelled) = blocked(&service, active);
        assert_eq!(id, u64::MAX);
        service.cancel();
        release.send(()).unwrap();
        assert!(cancelled.recv_timeout(TIMEOUT).unwrap());
        wait_until(|| active_weak.upgrade().is_none());
        assert!(service.try_recv().unwrap().is_none());
        assert!(service.request(Box::new(|_| Ok(rendered(2)))).is_err());
    }

    struct LockOnDrop {
        shared: Weak<Shared>,
        released: mpsc::Sender<bool>,
    }

    impl Drop for LockOnDrop {
        fn drop(&mut self) {
            let unlocked = self
                .shared
                .upgrade()
                .is_some_and(|shared| shared.state.try_lock().is_ok());
            self.released.send(unlocked).unwrap();
        }
    }

    #[test]
    fn pending_budget_destructors_run_outside_mutex_on_replace_cancel_and_drop() {
        let service = service();
        let (_, release, cancelled) = blocked(&service, Arc::new(()));
        let (released_tx, released_rx) = mpsc::channel();
        let enqueue = |service: &Service| {
            let budget = LockOnDrop {
                shared: Arc::downgrade(&service.shared),
                released: released_tx.clone(),
            };
            service
                .request(Box::new(move |_| {
                    drop(budget);
                    Ok(rendered(2))
                }))
                .unwrap();
        };
        enqueue(&service);
        enqueue(&service);
        assert!(released_rx.recv_timeout(TIMEOUT).unwrap());
        service.cancel();
        assert!(released_rx.recv_timeout(TIMEOUT).unwrap());
        enqueue(&service);
        drop(service);
        assert!(released_rx.recv_timeout(TIMEOUT).unwrap());
        release.send(()).unwrap();
        assert!(cancelled.recv_timeout(TIMEOUT).unwrap());
    }

    #[test]
    fn unexpected_exit_guard_is_observable_and_releases_pending_input() {
        // Inject an exit without a running renderer to exercise the guard itself.
        let shared = Arc::new(Shared::default());
        let service = Service {
            shared: Arc::clone(&shared),
        };
        let budget = Arc::new(());
        let weak = Arc::downgrade(&budget);
        service
            .request(Box::new(move |_| {
                drop(budget);
                Ok(rendered(1))
            }))
            .unwrap();
        drop(WorkerExit {
            shared,
            ctx: egui::Context::default(),
        });
        assert!(weak.upgrade().is_none());
        assert!(
            service
                .try_recv()
                .err()
                .unwrap()
                .to_string()
                .contains(tr!(preview.native_context_preview_worker_exited))
        );
        assert!(service.request(Box::new(|_| Ok(rendered(2)))).is_err());
    }
}
