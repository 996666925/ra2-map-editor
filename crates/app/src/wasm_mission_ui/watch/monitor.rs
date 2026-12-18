//! One background listener per bound module. Only the latest result reaches the UI.
use super::Source;
use eframe::egui;
use notify::{
    Event, EventKind, RecursiveMode, Watcher,
    event::{AccessKind, AccessMode, ModifyKind},
};
use ra2_map_io::wasm_mission::{self, ModuleKind};
use std::{
    path::Path,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

const QUIET: Duration = Duration::from_millis(150);
const POLL: Duration = Duration::from_millis(500);
const RESCAN: Duration = Duration::from_secs(5);

#[derive(Clone)]
pub(super) enum Reading {
    Available(Arc<[u8]>),
    Invalid(Arc<[u8]>),
    Unavailable,
}

impl Reading {
    fn bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Available(bytes) | Self::Invalid(bytes) => Some(bytes),
            Self::Unavailable => None,
        }
    }

    fn change(&self, kind: ModuleKind, bytes: Option<Vec<u8>>) -> Option<Self> {
        if self.bytes() == bytes.as_deref() {
            return None;
        }
        let Some(bytes) = bytes else {
            return Some(Self::Unavailable);
        };
        Some(if wasm_mission::verify_kind(kind, &bytes).is_ok() {
            Self::Available(bytes.into())
        } else {
            Self::Invalid(bytes.into())
        })
    }
}

struct Inbox {
    wake: mpsc::SyncSender<()>,
    failed: AtomicBool,
    latest: Mutex<Option<Reading>>,
}

pub(super) struct Monitor {
    inbox: Arc<Inbox>,
    done: mpsc::Receiver<()>,
}

impl Monitor {
    pub(super) fn start(ctx: &egui::Context, source: Source) -> anyhow::Result<Self> {
        let (wake, events) = mpsc::sync_channel(1);
        let inbox = Arc::new(Inbox {
            wake,
            failed: AtomicBool::new(false),
            latest: Mutex::default(),
        });
        // Dropping the binding disconnects the receiver, even while notify is idle.
        let weak = Arc::downgrade(&inbox);
        let repaint = ctx.clone();
        let done = ra2_map_ui::background::spawn(ctx, "mission-source-watch", move || {
            listen(source, weak, events, repaint);
        })?;
        Ok(Self { inbox, done })
    }

    pub(super) fn stopped(&self) -> bool {
        !matches!(self.done.try_recv(), Err(mpsc::TryRecvError::Empty))
    }

    pub(super) fn take(&self) -> Option<Reading> {
        self.inbox.latest.lock().unwrap().take()
    }
}

fn listen(source: Source, inbox: Weak<Inbox>, events: mpsc::Receiver<()>, ctx: egui::Context) {
    let watch = || {
        subscribe(&source.path, inbox.clone())
            .inspect_err(|err| log::warn!("Cannot watch mission file, using polling: {err}"))
            .ok()
    };
    let mut watcher = watch();
    let mut previous = Reading::Available(source.bytes);
    let mut sample = None;
    // The first read also covers writes between the import and registration.
    let mut delay = QUIET;
    loop {
        match events.recv_timeout(delay) {
            Ok(()) => {
                delay = QUIET;
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }

        if inbox
            .upgrade()
            .is_some_and(|i| i.failed.swap(false, Ordering::Relaxed))
        {
            watcher = None;
        }
        let bytes = wasm_mission::read_module(&source.path).ok();
        if bytes.is_some() && bytes.as_deref() != previous.bytes() {
            // A rebuild can replace the directory behind the current handle.
            let rebind = matches!(previous, Reading::Unavailable) || delay == RESCAN;
            if rebind && sample.is_none() {
                watcher = watch();
            }
            // Without a reliable last-write event, confirm the contents after
            // a quiet interval before validating or publishing the module.
            if (rebind || watcher.is_none() || sample.is_some()) && sample != bytes {
                sample = bytes;
                delay = QUIET;
                continue;
            }
        }
        sample = None;
        let change = previous.change(source.kind, bytes);
        // Another write during I/O or validation supersedes this result.
        if events.try_recv().is_ok() {
            delay = QUIET;
            continue;
        }
        let Some(inbox) = inbox.upgrade() else { break };
        if let Some(reading) = change {
            previous = reading.clone();
            *inbox.latest.lock().unwrap() = Some(reading);
            ctx.request_repaint();
        }
        delay = if watcher.is_some() && !matches!(previous, Reading::Unavailable) {
            RESCAN
        } else {
            POLL
        };
    }
}

fn subscribe(path: &Path, inbox: Weak<Inbox>) -> notify::Result<notify::RecommendedWatcher> {
    let target = std::path::absolute(path)?;
    let parent = target
        .parent()
        .ok_or_else(notify::Error::path_not_found)?
        .to_owned();
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<Event>| {
        let Some(inbox) = inbox.upgrade() else { return };
        match result {
            Ok(event)
                if matches!(
                    event.kind,
                    EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                ) && event
                    .paths
                    .iter()
                    .any(|p| Some(p.as_path()) == target.parent()) =>
            {
                inbox.failed.store(true, Ordering::Relaxed);
            }
            Ok(event) if !affects_source(&event, &target) => return,
            Err(err) => {
                if inbox.failed.swap(true, Ordering::Relaxed) {
                    return;
                }
                log::warn!("Mission file notifications failed, using polling: {err}");
            }
            _ => {}
        }
        let _ = inbox.wake.try_send(());
    })?;
    // Replacing the file atomically must not invalidate the subscription.
    watcher.watch(&parent, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

fn affects_source(event: &Event, target: &Path) -> bool {
    if event.need_rescan() {
        return true;
    }
    if let EventKind::Access(access) = event.kind
        && access != AccessKind::Close(AccessMode::Write)
    {
        return false;
    }
    event.paths.is_empty()
        || event.paths.iter().any(|path| {
            path == target
                || (cfg!(windows) && path.as_os_str().eq_ignore_ascii_case(target.as_os_str()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_valid_and_invalid_bytes_skip_revalidation() {
        let bytes: Arc<[u8]> = Arc::from(b"not wasm".as_slice());
        for previous in [
            Reading::Available(bytes.clone()),
            Reading::Invalid(bytes.clone()),
        ] {
            assert!(
                previous
                    .change(ModuleKind::Rules, Some(bytes.to_vec()))
                    .is_none()
            );
        }
    }

    #[test]
    fn native_events_detect_atomic_replacement_without_polling() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.wasm");
        std::fs::write(&path, b"initial").unwrap();
        let (wake, events) = mpsc::sync_channel(1);
        let inbox = Arc::new(Inbox {
            wake,
            failed: AtomicBool::new(false),
            latest: Mutex::default(),
        });
        let _watcher = subscribe(&path, Arc::downgrade(&inbox)).unwrap();
        let temp = dir.path().join("rules.tmp");
        std::fs::write(&temp, b"new").unwrap();
        assert_eq!(
            events.recv_timeout(QUIET),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        std::fs::rename(temp, path).unwrap();
        events.recv_timeout(Duration::from_secs(4)).unwrap();
        assert!(!inbox.failed.load(Ordering::Relaxed));
    }

    #[test]
    fn dropping_a_binding_stops_the_worker_without_a_file_event() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rules.wasm");
        let bytes = Arc::from(b"initial".as_slice());
        std::fs::write(&path, &bytes).unwrap();
        let source = Source {
            path,
            kind: ModuleKind::Rules,
            bytes,
        };
        let Monitor { inbox, done } = Monitor::start(&egui::Context::default(), source).unwrap();
        drop(inbox);
        done.recv_timeout(Duration::from_secs(3)).unwrap();
    }
}
