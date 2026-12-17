//! Session-local watches for successfully imported Wasm sources.
use eframe::egui;
use ra2_map_document::document::MapDocument;
use ra2_map_io::wasm_mission::{self, ModuleKind};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use vera20k_core::map::ext_module_pack as pack;

const SCAN_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Clone)]
pub(super) struct Source {
    pub kind: ModuleKind,
    pub path: PathBuf,
    pub bytes: Arc<[u8]>,
}

struct WatchedSource {
    acknowledged: Source,
    binding: ModuleBinding,
    candidate: Option<Arc<[u8]>>,
    pending: Option<Arc<[u8]>>,
    invalid: Option<Arc<[u8]>>,
}

struct Probe {
    source: Source,
    candidate: Option<Arc<[u8]>>,
    verified: Option<Arc<[u8]>>,
    invalid: Option<Arc<[u8]>>,
}

#[derive(PartialEq, Eq)]
struct ModuleBinding {
    size: Option<Vec<u8>>,
    packed: BTreeMap<String, Vec<u8>>,
}

impl ModuleBinding {
    fn capture(doc: &MapDocument, kind: ModuleKind) -> Self {
        let (size, section) = match kind {
            ModuleKind::Rules => (pack::RULES_SIZE, pack::RULES_PACK),
            ModuleKind::Ui => (pack::UI_SIZE, pack::UI_PACK),
        };
        Self {
            size: doc.ini_value(pack::SECTION, size),
            packed: doc.ini_fields(section),
        }
    }
}

enum Reading {
    Available(Arc<[u8]>),
    Invalid(Arc<[u8]>),
    Unavailable,
}

type Readings = Vec<Reading>;

#[derive(Default)]
pub(super) struct SourceWatch {
    document_id: Option<u64>,
    revision: Option<u64>,
    sources: Vec<WatchedSource>,
    worker: Option<mpsc::Receiver<Readings>>,
    generation: u64,
    worker_generation: u64,
    next_scan: Option<Instant>,
    worker_failed: bool,
}

impl SourceWatch {
    pub fn sync_document(&mut self, doc: Option<&MapDocument>) {
        let document_id = doc.map(|doc| doc.id);
        if self.document_id != document_id {
            let worker = self.worker.take();
            let worker_generation = self.worker_generation;
            let generation = self.generation.wrapping_add(1);
            *self = Self {
                document_id,
                worker,
                generation,
                worker_generation,
                ..Default::default()
            };
        }
        let Some(doc) = doc else { return };
        if self.revision == Some(doc.edit_revision()) {
            return;
        }
        self.revision = Some(doc.edit_revision());
        let count = self.sources.len();
        // Compare only the module's INI fields: undo/replacement invalidates its source,
        // while unrelated edits need neither a map parse nor module decompression.
        self.sources.retain(|source| {
            ModuleBinding::capture(doc, source.acknowledged.kind) == source.binding
        });
        if self.sources.len() != count {
            self.invalidate_scan();
        }
    }

    pub fn imported(&mut self, doc: &MapDocument, kind: ModuleKind, source: Option<Source>) {
        self.sync_document(Some(doc));
        self.sources.retain(|entry| entry.acknowledged.kind != kind);
        if let Some(source) = source {
            self.sources.push(WatchedSource {
                acknowledged: source,
                binding: ModuleBinding::capture(doc, kind),
                candidate: None,
                pending: None,
                invalid: None,
            });
        }
        // Discard any in-flight readings of the previous source/path.
        self.invalidate_scan();
    }

    fn invalidate_scan(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.next_scan = None;
    }

    pub(super) fn stop(&mut self, kind: Option<ModuleKind>) {
        self.sources
            .retain(|source| kind.is_some_and(|kind| source.acknowledged.kind != kind));
        self.invalidate_scan();
    }
    pub(super) fn source_path(&self, kind: ModuleKind) -> Option<&std::path::Path> {
        self.sources
            .iter()
            .find(|source| source.acknowledged.kind == kind)
            .map(|source| source.acknowledged.path.as_path())
    }
    pub(super) fn pending_kind(&self, kind: ModuleKind) -> Option<Source> {
        self.sources
            .iter()
            .find(|source| source.acknowledged.kind == kind)
            .and_then(|source| {
                source.pending.as_ref().map(|bytes| Source {
                    bytes: Arc::clone(bytes),
                    ..source.acknowledged.clone()
                })
            })
    }
    pub(super) fn agent_state(&self) -> serde_json::Value {
        use vera20k_core::util::sha256::sha256_hex;
        serde_json::json!({"document_id":self.document_id.map(|id|id.to_string()),"sources":self.sources.iter().map(|source|{
            let path=source.acknowledged.path.to_string_lossy();
            serde_json::json!({"kind":source.acknowledged.kind.as_str(),"path":{"value":path.chars().take(96).collect::<String>(),"sha256":sha256_hex(path.as_bytes()),"total_chars":path.chars().count(),"truncated":path.chars().count()>96},"acknowledged_sha256":sha256_hex(&source.acknowledged.bytes),"pending_sha256":source.pending.as_ref().map(|bytes|sha256_hex(bytes)),"invalid_sha256":source.invalid.as_ref().map(|bytes|sha256_hex(bytes)),"pending_bytes":source.pending.as_ref().map(|bytes|bytes.len())})
        }).collect::<Vec<_>>(),"scan_failed":self.worker_failed})
    }

    pub fn pending(&self) -> Option<Source> {
        self.sources.iter().find_map(|source| {
            source.pending.as_ref().map(|bytes| Source {
                bytes: Arc::clone(bytes),
                ..source.acknowledged.clone()
            })
        })
    }

    pub fn dismiss(&mut self, kind: ModuleKind) {
        if let Some(source) = self
            .sources
            .iter_mut()
            .find(|source| source.acknowledged.kind == kind)
            && let Some(bytes) = source.pending.take()
        {
            source.acknowledged.bytes = bytes;
            source.candidate = None;
            self.invalidate_scan();
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(worker) = &self.worker {
            match worker.try_recv() {
                Ok(readings) => {
                    self.worker = None;
                    self.worker_failed = false;
                    if self.worker_generation == self.generation {
                        self.observe(readings);
                    }
                }
                Err(error @ mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.worker_error(&error);
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.sources.is_empty() {
            if self.worker.is_some() {
                ctx.request_repaint_after(SCAN_INTERVAL);
            }
            return;
        }
        let now = Instant::now();
        if self.worker.is_none() && self.next_scan.is_none_or(|next| now >= next) {
            let probes = self.probes();
            self.next_scan = Some(now + SCAN_INTERVAL);
            self.worker_generation = self.generation;
            self.worker =
                match ra2_map_ui::background::spawn(ctx, "mission-source-watch", move || {
                    read_sources(probes)
                }) {
                    Ok(receiver) => Some(receiver),
                    Err(error) => {
                        self.worker_error(&error);
                        None
                    }
                };
        }
        ctx.request_repaint_after(SCAN_INTERVAL);
    }

    fn worker_error(&mut self, error: &impl std::fmt::Display) {
        if !self.worker_failed {
            log::warn!("Mission source watch failed: {error:#}");
        }
        // Retry on the scan interval, reporting only once until a scan succeeds.
        self.worker_failed = true;
    }

    fn probes(&self) -> Vec<Probe> {
        self.sources
            .iter()
            .map(|source| Probe {
                source: source.acknowledged.clone(),
                candidate: source.candidate.clone(),
                verified: source.pending.clone(),
                invalid: source.invalid.clone(),
            })
            .collect()
    }

    fn observe(&mut self, readings: Readings) {
        for (source, bytes) in self.sources.iter_mut().zip(readings) {
            match bytes {
                Reading::Available(bytes) if bytes != source.acknowledged.bytes => {
                    source.invalid = None;
                    if source.candidate.as_ref() == Some(&bytes) {
                        source.pending = Some(bytes);
                    } else {
                        source.candidate = Some(bytes);
                        source.pending = None;
                    }
                }
                reading => {
                    match reading {
                        Reading::Available(_) => source.invalid = None,
                        Reading::Invalid(bytes) => source.invalid = Some(bytes),
                        Reading::Unavailable => {}
                    }
                    source.candidate = None;
                    source.pending = None;
                }
            }
        }
    }
}

fn read_sources(probes: Vec<Probe>) -> Readings {
    probes
        .into_iter()
        .map(
            |Probe {
                 source,
                 candidate,
                 verified,
                 invalid,
             }| {
                let Ok(bytes) = wasm_mission::read_module(&source.path) else {
                    return Reading::Unavailable;
                };
                let bytes: Arc<[u8]> = bytes.into();
                if invalid.as_ref() == Some(&bytes) {
                    return Reading::Invalid(bytes);
                }
                // Wait for two equal samples, and validate each stable version only once.
                if bytes != source.bytes
                    && candidate.as_ref() == Some(&bytes)
                    && verified.as_ref() != Some(&bytes)
                    && wasm_mission::verify_kind(source.kind, &bytes).is_err()
                {
                    return Reading::Invalid(bytes);
                }
                Reading::Available(bytes)
            },
        )
        .collect()
}

#[cfg(test)]
mod tests;
