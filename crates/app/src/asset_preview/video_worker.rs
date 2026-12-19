//! One bounded decode step per request on a session-owning background thread.
//!
//! Register from asset_preview when integrating the consumer. A caller consumes
//! a response, releases or bounds its PCM/picture, then requests the same target
//! until reached_target. Timed seeks must Emit and trim overlapping PCM;
//! Discard is only suitable when no soundtrack will be resumed. This
//! mailbox never accumulates a seek's soundtrack or a list of output pictures.
use crate::i18n::tr;
use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use ra2_map_assets::preview::video::{VideoAudioMode, VideoSession, VideoStep};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex},
};

#[derive(Debug)]
pub(super) struct Response {
    pub(super) id: u64,
    pub(super) result: Result<VideoStep>,
}

struct Job {
    language: crate::i18n::Language,
    id: u64,
    target_frame: usize,
    audio_mode: VideoAudioMode,
}

#[derive(Default)]
struct State {
    last_id: u64,
    current: Option<u64>,
    active: Option<u64>,
    pending: Option<Job>,
    response: Option<Response>,
    rewind_pending: bool,
    stopped: bool,
    failure: Option<&'static str>,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    consumer_wakeup: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

pub(super) struct Service {
    shared: Arc<Shared>,
}

impl Shared {
    fn notify_consumer(&self) {
        // Invoke outside both worker locks: the transport callback may acquire
        // its state lock while a concurrent request acquires this worker's lock.
        let callback = self
            .consumer_wakeup
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(callback) = callback {
            callback();
        }
    }
}

impl Service {
    pub(super) fn set_wakeup(&self, wakeup: Arc<dyn Fn() + Send + Sync>) {
        *self
            .shared
            .consumer_wakeup
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(wakeup);
    }

    /// Transfers the already-open bounded session to one worker. Opening and
    /// parsing belong to the asset backend, before this ownership transfer.
    pub(super) fn new(session: VideoSession, ctx: egui::Context) -> Result<Self> {
        Self::spawn(session, ctx, |session, job, cancelled| {
            session.step(job.target_frame, job.audio_mode, cancelled)
        })
    }

    fn spawn(
        mut session: VideoSession,
        ctx: egui::Context,
        mut step: impl FnMut(&mut VideoSession, &Job, &dyn Fn() -> bool) -> Result<VideoStep>
        + Send
        + 'static,
    ) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("resource-video-session".into())
            .spawn(move || {
                let _exit = WorkerExit {
                    shared: worker.clone(),
                    ctx: ctx.clone(),
                };
                loop {
                    let (job, rewind) = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        while state.pending.is_none() && !state.stopped {
                            state = worker.wake.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stopped {
                            break;
                        }
                        let job = state.pending.take().expect("pending checked under lock");
                        state.active = Some(job.id);
                        (job, std::mem::take(&mut state.rewind_pending))
                    };
                    let _language = crate::i18n::enter(job.language);
                    let cancelled = || {
                        let state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.stopped || state.current != Some(job.id)
                    };
                    // Unwinding through an opaque codec may invalidate its state.
                    // Ordinary errors rewind and retry. Panic closes this owner.
                    let outcome = catch_unwind(AssertUnwindSafe(|| {
                        if rewind {
                            session.rewind();
                        }
                        step(&mut session, &job, &cancelled)
                    }));
                    let published = {
                        let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
                        state.active = None;
                        match outcome {
                            Ok(result) => {
                                if state.stopped || state.current != Some(job.id) {
                                    // Even a successful atomic decode may have raced
                                    // cancel/replacement after its final cancel check.
                                    state.rewind_pending = true;
                                    false
                                } else {
                                    state.rewind_pending |= result.is_err();
                                    state.response = Some(Response { id: job.id, result });
                                    true
                                }
                            }
                            Err(_) => {
                                let message = tr!(media.video_preview_worker_panicked_recreate);
                                state.stopped = true;
                                state.failure = Some(message);
                                state.pending = None;
                                if state.current == Some(job.id) {
                                    state.response = Some(Response {
                                        id: job.id,
                                        result: Err(anyhow::anyhow!(message)),
                                    });
                                }
                                true
                            }
                        }
                    };
                    if published {
                        worker.notify_consumer();
                        ctx.request_repaint();
                    }
                }
            })
            .context(tr!(media.unable_start_video_preview_worker))?;
        Ok(Self { shared })
    }

    /// Executes exactly one bounded session.step. Continue with another request
    /// only after consuming the previous response, even when reached_target=false.
    ///
    /// Replacing active work or an unread response loses decoder output, so the
    /// next step rewinds and publishes a changed generation. Explicit rewind is
    /// sticky across pending replacement. Reset/generation requires the caller
    /// to clear previously queued audio and pictures before accepting this batch.
    pub(super) fn request(
        &self,
        target_frame: usize,
        audio_mode: VideoAudioMode,
        rewind: bool,
    ) -> Result<u64> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !state.stopped,
            "{}",
            state
                .failure
                .unwrap_or(tr!(media.video_preview_worker_stopped))
        );
        let id = state
            .last_id
            .checked_add(1)
            .context(tr!(media.video_request_id_exhausted))?;
        state.rewind_pending |= rewind || state.active.is_some() || state.response.is_some();
        state.last_id = id;
        state.current = Some(id);
        state.pending = Some(Job {
            language: crate::i18n::selected_language(),
            id,
            target_frame,
            audio_mode,
        });
        state.response = None;
        self.shared.wake.notify_one();
        Ok(id)
    }

    pub(super) fn try_recv(&self) -> Result<Option<Response>> {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(response) = state.response.take()
            && state.current == Some(response.id)
        {
            return Ok(Some(response));
        }
        if state.stopped {
            bail!(
                state
                    .failure
                    .unwrap_or(tr!(media.video_preview_worker_stopped))
            );
        }
        Ok(None)
    }

    /// Invalidates pending, running and completed work without waiting for a
    /// codec packet. The next request rewinds even when cancellation was idle.
    pub(super) fn cancel(&self) {
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        state.current = None;
        state.pending = None;
        state.response = None;
        state.rewind_pending = true;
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
        // The detached worker releases its codec after the atomic packet returns.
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
        state.active = None;
        state.pending = None;
        state
            .failure
            .get_or_insert(tr!(media.video_preview_worker_exited));
        self.shared.wake.notify_all();
        drop(state);
        self.shared.notify_consumer();
        self.ctx.request_repaint();
    }
}

#[cfg(test)]
#[path = "video_worker_tests.rs"]
mod tests;
