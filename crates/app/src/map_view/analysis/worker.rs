//! Keep loaded assets and the resolved authored map on one thread. Commands
//! replace pending work. A new hover point never sends a command.
use super::*;
use anyhow::{Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_io::batch_validation::{FrozenBytes, FrozenMap};
use std::{
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread,
};

pub(super) enum Job {
    Project(Option<Box<FrozenMap>>, Options),
    Search(Arc<Grid>, Endpoint),
}

pub(super) enum Output {
    Grid(Arc<Grid>),
    Search(Arc<Search>),
}

#[derive(Default)]
struct Cache {
    install: Option<Install>,
    world: Option<World>,
}

impl Cache {
    fn execute(&mut self, job: Job, cancelled: &dyn Fn() -> bool) -> Result<Output> {
        let (input, options) = match job {
            Job::Search(grid, start) => {
                return Ok(Output::Search(Arc::new(Search::compute(
                    &grid, start, cancelled,
                )?)));
            }
            Job::Project(input, options) => (input, options),
        };
        if let Some(input) = input {
            self.world = None;
            let bytes = match input.bytes {
                FrozenBytes::Document(doc) => doc.bytes()?,
                FrozenBytes::Candidate(bytes) => bytes,
            };
            ra2_map_scene::work::checkpoint(cancelled)?;
            if self
                .install
                .as_ref()
                .is_none_or(|i| i.revision.id() != input.expected_revision)
            {
                self.install = Some(Install::open_with_resources(
                    &input.directory,
                    input.resources.clone(),
                    cancelled,
                )?);
            }
            let install = self.install.as_mut().unwrap();
            ensure!(
                install.revision.id() == input.expected_revision
                    && install.manager.ships_ares() == input.reads_ares,
                tr!(analysis.bad_resources)
            );
            let world = ra2_map_scene::navigation::prepare(
                install,
                &input.name,
                input.origin,
                bytes,
                cancelled,
            )?;
            ra2_map_assets::profile::Revision::scan_with_resources(
                &input.directory,
                input.resources.as_ref(),
                cancelled,
            )?
            .check(Some(&input.expected_revision))?;
            self.world = Some(world);
        }
        let world = self
            .world
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!(tr!(analysis.bad_resources)))?;
        Ok(Output::Grid(Arc::new(world.project(&options, cancelled)?)))
    }
}

#[derive(Default)]
struct Mailbox {
    generation: AtomicU64,
    stopped: AtomicBool,
    pending: Mutex<Option<(u64, crate::i18n::Language, Job)>>,
    ready: Mutex<Option<(u64, Result<Output>)>>,
}

pub(super) struct Worker {
    shared: Arc<Mailbox>,
    handle: thread::JoinHandle<()>,
}

impl Worker {
    pub(super) fn new(ctx: egui::Context) -> Result<Self> {
        let shared = Arc::new(Mailbox::default());
        let slot = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("map-navigation".into())
            .stack_size(vera20k_core::util::GAME_STACK_BYTES)
            .spawn(move || {
                let mut cache = Cache::default();
                while !slot.stopped.load(Ordering::Acquire) {
                    let pending = slot.pending.lock().unwrap().take();
                    let Some((id, language, job)) = pending else {
                        thread::park();
                        continue;
                    };
                    let _language = crate::i18n::enter(language);
                    let cancelled = || slot.generation.load(Ordering::Acquire) != id;
                    let result = cache.execute(job, &cancelled);
                    if !cancelled() {
                        *slot.ready.lock().unwrap() = Some((id, result));
                        ctx.request_repaint();
                    }
                }
            })?;
        Ok(Self { shared, handle })
    }

    pub(super) fn request(&self, job: Job) {
        let id = self.shared.generation.fetch_add(1, Ordering::AcqRel) + 1;
        *self.shared.pending.lock().unwrap() = Some((id, crate::i18n::selected_language(), job));
        self.handle.thread().unpark();
    }

    pub(super) fn cancel(&self) {
        self.shared.generation.fetch_add(1, Ordering::AcqRel);
        self.shared.pending.lock().unwrap().take();
        self.shared.ready.lock().unwrap().take();
    }

    pub(super) fn poll(&self) -> Result<Option<Output>> {
        ensure!(!self.handle.is_finished(), tr!(analysis.worker_stopped));
        self.shared
            .ready
            .lock()
            .unwrap()
            .take()
            .filter(|(id, _)| *id == self.shared.generation.load(Ordering::Acquire))
            .map(|(_, result)| result)
            .transpose()
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Release);
        self.cancel();
        self.handle.thread().unpark();
    }
}
