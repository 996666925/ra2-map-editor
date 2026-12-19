//! UI-independent scheduling for the single, authoritative video transport.
//!
//! The decoder remains in video_worker. This owner only drives VideoState's
//! existing bounded state machine; painting and texture uploads stay on the UI
//! thread. Never hold a state guard while waiting for the pump to make progress.
use super::VideoState;
use crate::i18n::tr;
use anyhow::{Context, Result};
use eframe::egui;
use ra2_map_assets::preview::VideoResource;
use std::{
    any::Any,
    ops::{Deref, DerefMut},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

const PUMP_INTERVAL: Duration = Duration::from_millis(10);

struct Shared {
    state: Mutex<VideoState>,
    wake: Condvar,
    // Store before taking state during shutdown, so the pump cannot start
    // another step while the owner is waiting to revoke its outputs.
    stopped: AtomicBool,
    // Readers of this mailbox never acquire state while holding this lock.
    error: Mutex<Option<String>>,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, VideoState> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn record_error(&self, error: String) {
        *self.error.lock().unwrap_or_else(|error| error.into_inner()) = Some(error);
    }
}

// This file is a child of video, so pub(super) here would prevent Browser in
// asset_preview from naming the type through video's re-export.
pub(in super::super) struct VideoView {
    shared: Arc<Shared>,
}

/// Mutable access wakes the pump only after releasing the transport lock.
/// No command queue or second copy of clock/playback state is involved.
pub(in super::super) struct StateMut<'a> {
    guard: Option<MutexGuard<'a, VideoState>>,
    shared: &'a Shared,
}

impl Deref for StateMut<'_> {
    type Target = VideoState;

    fn deref(&self) -> &Self::Target {
        self.guard.as_deref().expect("live video state guard")
    }
}

impl DerefMut for StateMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.guard.as_deref_mut().expect("live video state guard")
    }
}

impl Drop for StateMut<'_> {
    fn drop(&mut self) {
        // A successful seek/restart resets failed under this same state lock.
        // Clear the previous failure before unlocking, so the UI cannot later
        // apply an obsolete error to the recovered transport. Both writers use
        // the lock order state -> error; take_error never locks state.
        if !self.shared.stopped.load(Ordering::Acquire)
            && self.guard.as_ref().is_some_and(|state| !state.failed)
        {
            self.shared
                .error
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .take();
        }
        drop(self.guard.take());
        self.shared.wake.notify_one();
    }
}

impl VideoView {
    pub(in super::super) fn new(resource: VideoResource, ctx: &egui::Context) -> Result<Self> {
        Self::spawn(VideoState::new(resource, ctx)?, ctx)
    }

    #[cfg(test)]
    pub(in super::super) fn from_state(state: VideoState, ctx: &egui::Context) -> Result<Self> {
        Self::spawn(state, ctx)
    }

    fn spawn(state: VideoState, ctx: &egui::Context) -> Result<Self> {
        let shared = Arc::new(Shared {
            state: Mutex::new(state),
            wake: Condvar::new(),
            stopped: AtomicBool::new(false),
            error: Mutex::new(None),
        });
        // The decoder stores only a Weak reference back to its owner. Its
        // callback runs after releasing the decoder lock, so synchronizing on
        // state here cannot invert the state -> decoder lock order in advance.
        let weak = Arc::downgrade(&shared);
        shared.state().worker.set_wakeup(Arc::new(move || {
            if let Some(shared) = weak.upgrade() {
                // Pair notification with the pump's predicate mutex. A decode
                // completing during advance must notify after wait releases
                // state, rather than losing its wake just before that wait.
                let _state = shared.state();
                shared.wake.notify_one();
            }
        }));
        let worker = Arc::clone(&shared);
        let ctx = ctx.clone();
        let language = crate::i18n::selected_language();
        std::thread::Builder::new()
            .name("resource-video-transport".into())
            .spawn(move || {
                let _language = crate::i18n::enter(language);
                // The device suppression flag is thread-local. Enter it here,
                // not on the UI/test thread that constructed the handle.
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    #[cfg(test)]
                    super::video_output::test_without_device(|| pump(&worker, &ctx));
                    #[cfg(not(test))]
                    pump(&worker, &ctx);
                }));
                if let Err(payload) = outcome {
                    worker.stopped.store(true, Ordering::Release);
                    {
                        let mut state = worker.state();
                        // Do not leave a decoder job or an audible output alive
                        // if advance unwound while holding the transport lock.
                        state.fail();
                        worker.record_error(tr!(
                            media.video_playback_worker_panicked_reopen,
                            error = panic_message(payload.as_ref())
                        ));
                    }
                    worker.wake.notify_all();
                    ctx.request_repaint();
                }
                // No strong reference is held by a closure stored in Shared.
                // Owner shutdown wakes pump, then this last worker Arc drops.
            })
            .context(tr!(media.unable_start_video_transport_worker))?;
        Ok(Self { shared })
    }

    #[cfg(any(test, feature = "smoke-test"))]
    pub(in super::super) fn state(&self) -> MutexGuard<'_, VideoState> {
        self.shared.state()
    }

    pub(in super::super) fn state_mut(&self) -> StateMut<'_> {
        StateMut {
            guard: Some(self.shared.state()),
            shared: &self.shared,
        }
    }

    pub(in super::super) fn pause(&self) {
        // Apply immediately rather than waiting for the next pump deadline.
        // Preserve VideoState::pause semantics: do not discard buffered audio.
        self.state_mut().pause();
    }

    pub(in super::super) fn take_error(&self) -> Option<String> {
        self.shared
            .error
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take()
    }
}

impl Drop for VideoView {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        {
            let mut state = self.shared.state();
            // fail revokes audio and cancels decoder work synchronously, but
            // neither it nor the worker's own Drop joins an atomic codec call.
            state.fail();
        }
        // The predicate and this notification are synchronized with the same
        // state mutex used by wait, including the indefinitely idle case.
        self.shared.wake.notify_all();
    }
}

fn active(state: &VideoState) -> bool {
    !state.failed
        && (state.playing
            || state.pending.is_some()
            || !state.chunks.is_empty()
            || state.warmup.is_some())
}

fn wait_duration(state: &VideoState) -> Duration {
    if state.playing
        && let Some(picture) = &state.picture
    {
        // Read the one existing transport clock, never a second actor clock.
        // A tiny floor prevents spinning when a picture is already due; decoder
        // completion still wakes us immediately, independent of this timeout.
        let remaining = state.frame_seconds(picture.index) - state.seconds();
        if remaining.is_finite() {
            return Duration::from_secs_f64(remaining.clamp(0.001, PUMP_INTERVAL.as_secs_f64()));
        }
    }
    PUMP_INTERVAL
}

fn pump(shared: &Shared, ctx: &egui::Context) {
    let mut state = shared.state();
    loop {
        if shared.stopped.load(Ordering::Acquire) {
            return;
        }
        if !active(&state) {
            // Check the predicate under the mutex; mutable guards unlock then
            // notify. Commands cannot slip between this check and wait.
            state = shared
                .wake
                .wait(state)
                .unwrap_or_else(|error| error.into_inner());
            continue;
        }

        // This is the only automatic caller of advance. UI polling must only
        // consume snapshots/errors, and painting may only upload the latest
        // picture. In particular, no texture upload happens on this thread.
        let failed = if let Err(error) = state.advance(ctx) {
            state.fail();
            shared.record_error(format!("{error:#}"));
            true
        } else {
            false
        };
        if failed || !active(&state) {
            // The decoder wake may be painted before advance accepts its result.
            // Notify again after publishing the final paused picture/seek state,
            // before the settled transport enters its indefinite idle wait.
            // Do not call the repaint callback with our transport lock held.
            drop(state);
            ctx.request_repaint();
            state = shared.state();
        }
        if shared.stopped.load(Ordering::Acquire) {
            return;
        }
        if active(&state) {
            // Decoder completion wakes us immediately; picture deadlines and
            // device progress are also checked independently
            // of any UI update. Pending paused seeks still run; a settled
            // paused transport goes straight to the indefinite wait above.
            let timeout = wait_duration(&state);
            state = shared
                .wake
                .wait_timeout(state, timeout)
                .unwrap_or_else(|error| error.into_inner())
                .0;
        }
    }
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<String>() {
        message
    } else if let Some(message) = payload.downcast_ref::<&'static str>() {
        message
    } else {
        tr!(media.non_string_panic_payload)
    }
}

#[cfg(test)]
#[path = "video_runtime_tests.rs"]
mod tests;
