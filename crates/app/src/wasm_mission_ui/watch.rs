//! Session-local watches for successfully imported Wasm sources.
mod monitor;

use eframe::egui;
use monitor::{Monitor, Reading};
use ra2_map_document::document::MapDocument;
use ra2_map_io::wasm_mission::ModuleKind;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use vera20k_core::map::ext_module_pack as pack;

#[derive(Clone)]
pub(super) struct Source {
    pub kind: ModuleKind,
    pub path: PathBuf,
    pub bytes: Arc<[u8]>,
}

struct WatchedSource {
    acknowledged: Source,
    binding: ModuleBinding,
    monitor: Option<Monitor>,
    retry_at: Option<Instant>,
    pending: Option<Arc<[u8]>>,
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

#[derive(Default)]
pub(super) struct SourceWatch {
    document_id: Option<u64>,
    revision: Option<u64>,
    sources: Vec<WatchedSource>,
}

impl SourceWatch {
    pub fn sync_document(&mut self, doc: Option<&MapDocument>) {
        let document_id = doc.map(|doc| doc.id);
        if self.document_id != document_id {
            *self = Self {
                document_id,
                ..Default::default()
            };
        }
        let Some(doc) = doc else { return };
        if self.revision == Some(doc.edit_revision()) {
            return;
        }
        self.revision = Some(doc.edit_revision());
        // Compare only the module's INI fields: undo/replacement invalidates its source,
        // while unrelated edits need neither a map parse nor module decompression.
        self.sources.retain(|source| {
            ModuleBinding::capture(doc, source.acknowledged.kind) == source.binding
        });
    }

    pub fn imported(&mut self, doc: &MapDocument, kind: ModuleKind, source: Option<Source>) {
        self.sync_document(Some(doc));
        self.sources.retain(|entry| entry.acknowledged.kind != kind);
        if let Some(source) = source {
            self.sources.push(WatchedSource {
                acknowledged: source,
                binding: ModuleBinding::capture(doc, kind),
                monitor: None,
                retry_at: None,
                pending: None,
                invalid: None,
            });
        }
    }

    pub(super) fn stop(&mut self, kind: Option<ModuleKind>) {
        self.sources
            .retain(|source| kind.is_some_and(|kind| source.acknowledged.kind != kind));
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
        }).collect::<Vec<_>>(),"scan_failed":self.sources.iter().any(|source| source.retry_at.is_some())})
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
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        for source in &mut self.sources {
            source.poll(ctx);
        }
    }
}

impl WatchedSource {
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(retry) = self.retry_at
            && let Some(delay) = retry.checked_duration_since(Instant::now())
        {
            ctx.request_repaint_after(delay);
            return;
        }
        let Some(monitor) = &self.monitor else {
            match Monitor::start(ctx, self.acknowledged.clone()) {
                Ok(monitor) => {
                    self.monitor = Some(monitor);
                    self.retry_at = None;
                }
                Err(err) => self.retry(ctx, &err),
            }
            return;
        };
        if monitor.stopped() {
            self.retry(ctx, &"worker stopped unexpectedly");
        } else if let Some(reading) = monitor.take() {
            self.observe(reading);
        }
    }

    fn retry(&mut self, ctx: &egui::Context, error: &impl std::fmt::Display) {
        if self.retry_at.is_none() {
            log::warn!("Mission source watch failed: {error:#}");
        }
        self.monitor = None;
        self.pending = None;
        self.invalid = None;
        self.retry_at = Some(Instant::now() + Duration::from_secs(1));
        ctx.request_repaint_after(Duration::from_secs(1));
    }

    fn observe(&mut self, reading: Reading) {
        self.pending = None;
        self.invalid = None;
        match reading {
            Reading::Available(bytes) if bytes != self.acknowledged.bytes => {
                self.pending = Some(bytes)
            }
            Reading::Invalid(bytes) => self.invalid = Some(bytes),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
