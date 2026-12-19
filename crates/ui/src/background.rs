//! Background jobs whose completion wakes an editor UI.
use anyhow::{Context, Result};
use eframe::egui;
use std::sync::mpsc::{self, Receiver};

/// Keep the task's result typed until its caller handles completion or failure.
pub fn spawn<T: Send + 'static>(
    ctx: &egui::Context,
    name: &str,
    task: impl FnOnce() -> T + Send + 'static,
) -> Result<Receiver<T>> {
    let (sender, receiver) = mpsc::channel();
    let language = crate::i18n::selected_language();
    let wake = RepaintOnDrop(ctx.clone());
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let _wake = wake;
            let _language = crate::i18n::enter(language);
            // Drop the sender before waking the UI, including during unwinding.
            let completed = sender;
            // The originating panel may have closed before the job finished.
            let _ = completed.send(task());
        })
        .with_context(|| crate::tr!(common.could_not_start_background_task_name, name = name))?;
    Ok(receiver)
}

struct RepaintOnDrop(egui::Context);

impl Drop for RepaintOnDrop {
    fn drop(&mut self) {
        // A panicking task must also wake the UI to observe channel disconnection.
        self.0.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    #[test]
    fn worker_keeps_the_submitting_language_when_the_ui_switches() {
        use crate::i18n::{Language, enter};
        let ctx = egui::Context::default();
        let (start, ready) = mpsc::channel();
        let result = {
            let _language = enter(Language::English);
            spawn(&ctx, "localized-task", move || {
                ready.recv_timeout(Duration::from_secs(5)).unwrap();
                crate::tr!(common.save)
            })
            .unwrap()
        };
        start.send(()).unwrap();
        assert_eq!(result.recv_timeout(Duration::from_secs(5)).unwrap(), "Save");
        assert_eq!(crate::tr!(common.save), "保存");
    }

    #[test]
    fn panicking_task_disconnects_before_waking_the_ui() {
        let ctx = egui::Context::default();
        let receiver = Arc::new(Mutex::new(None::<Receiver<()>>));
        let (observed, observations) = mpsc::channel();
        let on_repaint = Arc::clone(&receiver);
        ctx.set_request_repaint_callback(move |_| {
            let result = on_repaint.lock().unwrap().as_ref().unwrap().try_recv();
            let _ = observed.send(result);
        });
        let (start, proceed) = mpsc::channel();
        *receiver.lock().unwrap() = Some(
            spawn(&ctx, "panic-wake-test", move || {
                proceed.recv_timeout(Duration::from_secs(5)).unwrap();
                panic!("simulate a background task panic");
            })
            .unwrap(),
        );
        start.send(()).unwrap();

        // Observe the channel inside the actual repaint callback, so a wake
        // before disconnection cannot be hidden by a later receive or polling.
        assert_eq!(
            observations.recv_timeout(Duration::from_secs(5)).unwrap(),
            Err(mpsc::TryRecvError::Disconnected)
        );
    }
}
