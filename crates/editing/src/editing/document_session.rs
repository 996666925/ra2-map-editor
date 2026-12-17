//! Owns the active map and its file/recovery identity as one replaceable session.
use crate::{document::MapDocument, editing::persistence::Lifecycle, editor_io::Stamp};
use std::path::PathBuf;
use std::sync::Arc;

pub(super) struct DocumentSession {
    pub(super) document: Option<MapDocument>,
    pub(super) name: String,
    pub(super) loaded_source: Option<(String, Arc<[u8]>)>,
    pub(super) input: Option<ra2_map_document::source::MapInput>,
    pub(super) target: Option<PathBuf>,
    pub(super) expected: Option<Stamp>,
    pub(super) recovery: Option<PathBuf>,
    pub(super) directory: PathBuf,
    pub(super) lifecycle: Lifecycle,
}

impl Default for DocumentSession {
    fn default() -> Self {
        Self {
            document: None,
            name: String::new(),
            loaded_source: None,
            input: None,
            target: None,
            expected: None,
            recovery: None,
            directory: PathBuf::new(),
            lifecycle: Lifecycle::default(),
        }
    }
}

impl DocumentSession {
    pub(super) fn begin_load(&mut self, directory: PathBuf) {
        self.document = None;
        self.name.clear();
        self.loaded_source = None;
        self.input = None;
        self.target = None;
        self.expected = None;
        self.recovery = None;
        self.directory = directory;
        self.lifecycle.attached();
    }
}
