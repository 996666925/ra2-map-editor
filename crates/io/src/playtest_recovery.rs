//! Durable launch identities and exclusive controller leases.
use crate::playtest_runtime::Runtime;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use vera20k_core::util::sha256::sha256_hex;

const RECORD_LIMIT: u64 = 8 * 1024 * 1024;
const SCAN_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedLaunch {
    pub version: u32,
    pub client: String,
    pub launch_id: String,
    pub job_id: String,
    pub report_sha256: String,
    /// The original launch request stays separate from later process observations.
    pub request: Value,
    pub inputs: Value,
    pub phase: String,
    pub runtime: Option<Runtime>,
    pub last_error: Option<String>,
}
impl SavedLaunch {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == 1,
            "Unsupported playtest recovery record version"
        );
        ensure!(
            [&self.client, &self.launch_id, &self.job_id]
                .iter()
                .all(|value| !value.is_empty() && value.len() <= 256),
            "Invalid saved playtest identity"
        );
        ensure!(
            self.report_sha256.len() == 64
                && self
                    .report_sha256
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit()),
            "Invalid saved preparation digest"
        );
        ensure!(
            matches!(
                self.phase.as_str(),
                "starting" | "running" | "exited" | "failed" | "uncertain" | "unavailable"
            ),
            "Invalid saved playtest phase"
        );
        let agent_request = self.request["client"] == self.client
            && self.request["tool"] == "editor_playtest_launch"
            && self.request["arguments"]["job_id"] == self.job_id
            && self.request["arguments"]["report_sha256"] == self.report_sha256
            && self.request["arguments"]["request_id"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && id.len() <= 256);
        let gui_request = self.client == "editor-gui"
            && self.request["source"] == "editor-gui"
            && self.request["launch_id"] == self.launch_id
            && self.request["job_id"] == self.job_id
            && self.request["report_sha256"] == self.report_sha256;
        ensure!(
            agent_request || gui_request,
            "Saved playtest request does not match its launch identity"
        );
        if let Some(runtime) = &self.runtime {
            ensure!(
                runtime.launch_id == self.launch_id
                    && runtime.pid > 0
                    && runtime.folder.is_absolute()
                    && runtime.engine_path.is_absolute(),
                "Saved process identity differs from its launch"
            );
            ensure!(
                self.inputs["engine_sha256"] == runtime.engine_sha256
                    && self.inputs["snapshot_sha256"] == runtime.snapshot_sha256,
                "Saved process input hashes differ from its preparation"
            );
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Store {
    root: PathBuf,
}
pub struct Lease {
    key: String,
    root: PathBuf,
    _file: File,
}

/// A process keeps its controller lease until the last asynchronous save completes.
pub struct Tracking {
    store: Store,
    lease: Arc<Lease>,
    saved: SavedLaunch,
    revision: u64,
    acknowledged: u64,
    pending: Option<u64>,
    error: Option<String>,
}

pub struct Checkpoint {
    store: Store,
    lease: Arc<Lease>,
    pub saved: SavedLaunch,
    pub revision: u64,
}
pub struct Removal {
    store: Store,
    lease: Arc<Lease>,
    pub saved: SavedLaunch,
}
impl Removal {
    pub fn write(&self) -> Result<()> {
        self.store.remove_terminal(&self.lease, &self.saved)
    }
}
pub struct RecoveredLaunch {
    pub saved: SavedLaunch,
    pub tracking: Option<Tracking>,
    pub status: String,
    pub error: Option<String>,
    #[cfg(windows)]
    pub process: Option<crate::playtest_runtime::RecoveredProcess>,
}
impl Checkpoint {
    pub fn write(&self) -> Result<()> {
        self.store.save(&self.lease, &self.saved)
    }
}
impl Tracking {
    /// Called on the launch worker, before spawning the game process.
    pub fn begin(store: Store, saved: SavedLaunch) -> Result<Self> {
        ensure!(
            store.scan()?.len() < 200,
            "Playtest record limit reached; clear finished records and check recovery before starting another game"
        );
        let lease = store
            .try_lease(&saved.client, &saved.launch_id)?
            .context("Another editor controls this playtest")?;
        ensure!(
            store.load(&saved.client, &saved.launch_id)?.is_none(),
            "This launch already has a recovery record"
        );
        store.save(&lease, &saved)?;
        Ok(Self::from_saved(store, lease, saved))
    }
    pub fn from_saved(store: Store, lease: Lease, saved: SavedLaunch) -> Self {
        Self {
            store,
            lease: Arc::new(lease),
            saved,
            revision: 0,
            acknowledged: 0,
            pending: None,
            error: None,
        }
    }
    pub fn saved(&self) -> &SavedLaunch {
        &self.saved
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
    pub fn is_saved(&self) -> bool {
        self.revision == self.acknowledged && self.pending.is_none() && self.error.is_none()
    }
    pub fn removal(&self) -> Result<Removal> {
        ensure!(
            self.is_saved(),
            "Wait for the final playtest record to be saved"
        );
        ensure!(
            matches!(self.saved.phase.as_str(), "exited" | "failed"),
            "Only a finished playtest record can be cleared"
        );
        ensure!(
            self.saved
                .runtime
                .as_ref()
                .is_none_or(|runtime| matches!(runtime.phase.as_str(), "exited" | "failed")),
            "The saved process has not reached a terminal state"
        );
        Ok(Removal {
            store: self.store.clone(),
            lease: self.lease.clone(),
            saved: self.saved.clone(),
        })
    }
    pub fn observe(&mut self, runtime: &Runtime) {
        if self.saved.runtime.as_ref() != Some(runtime) || self.saved.phase != runtime.phase {
            self.saved.phase = runtime.phase.clone();
            self.saved.last_error = runtime.last_error.clone();
            self.saved.runtime = Some(runtime.clone());
            self.revision += 1;
        }
    }
    pub fn retry(&mut self) {
        self.error = None;
    }
    pub fn dismiss_uncertain(&mut self) -> Result<()> {
        ensure!(
            self.saved.runtime.is_none()
                && matches!(self.saved.phase.as_str(), "starting" | "uncertain"),
            "Only an unresolved launch without a process identity can be dismissed"
        );
        ensure!(self.pending.is_none(), "Wait for the pending record save");
        self.saved.phase = "failed".into();
        self.saved.last_error = Some(
            "Unresolved launch record dismissed after inspection; no process was controlled".into(),
        );
        self.error = None;
        self.revision += 1;
        Ok(())
    }
    pub fn failed(&mut self, error: &anyhow::Error) {
        self.saved.phase = "failed".into();
        self.saved.last_error = Some(format!("{error:#}"));
        self.revision += 1;
        if let Some(checkpoint) = self.checkpoint() {
            let result = checkpoint.write();
            self.acknowledge(checkpoint.revision, result);
        }
    }
    pub fn checkpoint(&mut self) -> Option<Checkpoint> {
        if self.pending.is_some() || self.error.is_some() || self.revision == self.acknowledged {
            return None;
        }
        self.pending = Some(self.revision);
        Some(Checkpoint {
            store: self.store.clone(),
            lease: self.lease.clone(),
            saved: self.saved.clone(),
            revision: self.revision,
        })
    }
    pub fn acknowledge(&mut self, revision: u64, result: Result<()>) {
        if self.pending != Some(revision) {
            return;
        }
        self.pending = None;
        match result {
            Ok(()) => {
                self.acknowledged = revision;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }
    /// The initial running record is written on the same worker as spawn.
    /// Failure must retain the actual child and its lease for later retry.
    pub fn save_running(&mut self, runtime: &Runtime) {
        self.observe(runtime);
        if let Some(checkpoint) = self.checkpoint() {
            let result = checkpoint.write();
            self.acknowledge(checkpoint.revision, result);
        }
    }
}
fn key(client: &str, launch_id: &str) -> String {
    sha256_hex(format!("{client}\0{launch_id}").as_bytes())
}
fn regular(path: &Path) -> Result<()> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink(),
        "Recovery path is not a regular file"
    );
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Recovery path is a link"
        );
    }
    Ok(())
}
impl Store {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }
    /// Runs on the existing file worker. Busy leases belong to another editor.
    pub fn recover(
        &self,
        retained: &std::collections::BTreeSet<(String, String)>,
    ) -> Result<Vec<RecoveredLaunch>> {
        let mut result = Vec::new();
        for saved in self.scan()? {
            if retained.contains(&(saved.client.clone(), saved.launch_id.clone())) {
                continue;
            }
            let Some(lease) = self.try_lease(&saved.client, &saved.launch_id)? else {
                result.push(RecoveredLaunch {
                    saved,
                    tracking: None,
                    status: "other_editor".into(),
                    error: None,
                    #[cfg(windows)]
                    process: None,
                });
                continue;
            };
            // A previous controller may have finished while this scan waited for the lease.
            let Some(mut saved) = self.load(&saved.client, &saved.launch_id)? else {
                continue;
            };
            let mut status = saved.phase.clone();
            let mut error = None;
            #[cfg(windows)]
            let mut process = None;
            if !matches!(saved.phase.as_str(), "exited" | "failed") {
                if let Some(runtime) = saved.runtime.as_mut() {
                    #[cfg(windows)]
                    match crate::playtest_runtime::RecoveredProcess::open(runtime) {
                        Ok(crate::playtest_runtime::Recovery::Running(handle)) => {
                            runtime.phase = "running".into();
                            status = "running".into();
                            process = Some(handle);
                        }
                        Ok(crate::playtest_runtime::Recovery::Exited { exit_code }) => {
                            runtime.phase = "exited".into();
                            runtime.exit_code = exit_code;
                            status = "exited".into();
                        }
                        Ok(crate::playtest_runtime::Recovery::Missing) => {
                            runtime.phase = "exited".into();
                            runtime.exit_code = None;
                            runtime.last_error = Some(
                                "The saved process is no longer present; exit code is unknown"
                                    .into(),
                            );
                            status = "exited".into();
                        }
                        Err(problem) => {
                            status = "unavailable".into();
                            error = Some(format!("{problem:#}"));
                        }
                    }
                    #[cfg(not(windows))]
                    {
                        let _ = runtime;
                        status = "unavailable".into();
                        error = Some("Process recovery is not supported on this platform".into());
                    }
                } else {
                    status = "uncertain".into();
                    error = Some("The editor stopped before a process identity was saved; inspect this launch before starting another".into());
                }
            }
            let original = self
                .load(&saved.client, &saved.launch_id)?
                .context("Saved launch disappeared while leased")?;
            let mut tracking = Tracking::from_saved(self.clone(), lease, original);
            if let Some(runtime) = &saved.runtime {
                if status != "unavailable" {
                    tracking.observe(runtime);
                }
            }
            result.push(RecoveredLaunch {
                saved,
                tracking: Some(tracking),
                status,
                error,
                #[cfg(windows)]
                process,
            });
        }
        Ok(result)
    }
    fn path(&self, client: &str, launch_id: &str) -> PathBuf {
        self.root.join(format!("{}.json", key(client, launch_id)))
    }
    pub fn try_lease(&self, client: &str, launch_id: &str) -> Result<Option<Lease>> {
        fs::create_dir_all(&self.root)?;
        let key = key(client, launch_id);
        let path = self.root.join(format!("{key}.lease"));
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x00200000);
        }
        let file = options.open(&path)?;
        regular(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(Lease {
                key,
                root: self.root.canonicalize()?,
                _file: file,
            })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error.into()),
        }
    }
    fn read_path(&self, path: &Path) -> Result<(SavedLaunch, u64)> {
        regular(path)?;
        let mut bytes = Vec::new();
        File::open(path)?
            .take(RECORD_LIMIT + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= RECORD_LIMIT,
            "Playtest recovery record exceeds 8 MiB"
        );
        let saved: SavedLaunch =
            serde_json::from_slice(&bytes).context("Read playtest recovery record")?;
        saved.validate()?;
        ensure!(
            path == self.path(&saved.client, &saved.launch_id),
            "Recovery file name differs from its saved identity"
        );
        Ok((saved, bytes.len() as u64))
    }
    pub fn load(&self, client: &str, launch_id: &str) -> Result<Option<SavedLaunch>> {
        let path = self.path(client, launch_id);
        match fs::symlink_metadata(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
            Ok(_) => self.read_path(&path).map(|(saved, _)| Some(saved)),
        }
    }
    pub fn save(&self, lease: &Lease, saved: &SavedLaunch) -> Result<()> {
        saved.validate()?;
        ensure!(
            lease.key == key(&saved.client, &saved.launch_id)
                && lease.root == self.root.canonicalize()?,
            "Controller lease belongs to another launch/store"
        );
        if let Some(previous) = self.load(&saved.client, &saved.launch_id)? {
            ensure!(
                previous.request == saved.request && previous.inputs == saved.inputs,
                "Saved launch inputs or original request changed"
            );
        }
        fs::create_dir_all(&self.root)?;
        let bytes = serde_json::to_vec(saved)?;
        ensure!(
            bytes.len() as u64 <= RECORD_LIMIT,
            "Playtest recovery record exceeds 8 MiB"
        );
        let mut temporary = tempfile::NamedTempFile::new_in(&self.root)?;
        temporary.write_all(&bytes)?;
        temporary.as_file().sync_all()?;
        temporary
            .persist(self.path(&saved.client, &saved.launch_id))
            .map_err(|error| error.error)?;
        Ok(())
    }
    /// Any unreadable record stops the scan; callers must preserve that diagnostic.
    pub fn scan(&self) -> Result<Vec<SavedLaunch>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let started = Instant::now();
        let mut result = Vec::new();
        let mut bytes = 0u64;
        for entry in entries {
            ensure!(
                started.elapsed() < Duration::from_secs(8),
                "Playtest recovery scan exceeded 8 seconds"
            );
            let path = entry?.path();
            if path.extension().is_none_or(|value| value != "json") {
                continue;
            }
            ensure!(
                result.len() < 256,
                "More than 256 playtest recovery records require inspection"
            );
            let (saved, size) = self
                .read_path(&path)
                .with_context(|| format!("Inspect playtest record {}", path.display()))?;
            bytes += size;
            ensure!(
                bytes <= SCAN_LIMIT,
                "Playtest recovery records exceed 32 MiB"
            );
            result.push(saved);
        }
        result.sort_by(|left, right| left.launch_id.cmp(&right.launch_id));
        Ok(result)
    }
    pub fn remove_terminal(&self, lease: &Lease, saved: &SavedLaunch) -> Result<()> {
        ensure!(
            lease.key == key(&saved.client, &saved.launch_id)
                && lease.root == self.root.canonicalize()?,
            "Controller lease belongs to another launch/store"
        );
        let actual = self
            .load(&saved.client, &saved.launch_id)?
            .context("Saved launch no longer exists")?;
        ensure!(
            matches!(actual.phase.as_str(), "exited" | "failed"),
            "A running or unresolved launch cannot be removed"
        );
        ensure!(
            serde_json::to_value(&actual)? == serde_json::to_value(saved)?,
            "The saved playtest record changed before cleanup"
        );
        fs::remove_file(self.path(&saved.client, &saved.launch_id))?;
        // Keep the lease inode so another controller can never lock a replacement
        // while an existing controller still holds the old file object.
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn saved(client: &str, id: &str) -> SavedLaunch {
        let digest = "a".repeat(64);
        SavedLaunch {
            version: 1,
            client: client.into(),
            launch_id: id.into(),
            job_id: "job".into(),
            report_sha256: digest.clone(),
            request: json!({"client":client,"tool":"editor_playtest_launch","arguments":{"job_id":"job","report_sha256":digest,"request_id":"launch-request"}}),
            inputs: json!({"snapshot_sha256":"map","engine_sha256":"engine"}),
            phase: "starting".into(),
            runtime: None,
            last_error: None,
        }
    }
    #[test]
    fn leases_exclude_other_controllers_and_reopen_after_owner_drop() {
        let root = tempfile::tempdir().unwrap();
        let first = Store::new(root.path().into());
        let second = first.clone();
        let original = saved("a", "one");
        let lease = first.try_lease("a", "one").unwrap().unwrap();
        assert!(second.try_lease("a", "one").unwrap().is_none());
        first.save(&lease, &original).unwrap();
        assert_eq!(second.load("a", "one").unwrap().unwrap().phase, "starting");
        assert!(first.remove_terminal(&lease, &original).is_err());
        drop(lease);
        let lease = second.try_lease("a", "one").unwrap().unwrap();
        let mut terminal = original.clone();
        terminal.phase = "exited".into();
        second.save(&lease, &terminal).unwrap();
        assert_eq!(first.scan().unwrap().len(), 1);
        second.remove_terminal(&lease, &terminal).unwrap();
        assert!(first.load("a", "one").unwrap().is_none());
        assert!(first.try_lease("a", "one").unwrap().is_none());
    }
    #[test]
    fn cleanup_waits_for_terminal_save_keeps_outputs_and_holds_lease_on_worker() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().join("records"));
        let output = root.path().join("stderr.log");
        fs::write(&output, b"retained output").unwrap();
        let mut tracking = Tracking::begin(store.clone(), saved("a", "one")).unwrap();
        assert!(tracking.removal().is_err());
        tracking.dismiss_uncertain().unwrap();
        assert!(tracking.removal().is_err());
        let checkpoint = tracking.checkpoint().unwrap();
        checkpoint.write().unwrap();
        tracking.acknowledge(checkpoint.revision, Ok(()));
        drop(checkpoint);
        let removal = tracking.removal().unwrap();
        drop(tracking);
        assert!(store.try_lease("a", "one").unwrap().is_none());
        removal.write().unwrap();
        assert!(store.load("a", "one").unwrap().is_none());
        assert_eq!(fs::read(output).unwrap(), b"retained output");
        assert!(store.try_lease("a", "one").unwrap().is_none());
        drop(removal);
        assert!(store.try_lease("a", "one").unwrap().is_some());
    }
    #[test]
    fn cleanup_rejects_a_changed_record_and_keeps_it_for_inspection() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().into());
        let mut tracking = Tracking::begin(store.clone(), saved("a", "one")).unwrap();
        tracking.dismiss_uncertain().unwrap();
        let checkpoint = tracking.checkpoint().unwrap();
        checkpoint.write().unwrap();
        tracking.acknowledge(checkpoint.revision, Ok(()));
        let removal = tracking.removal().unwrap();
        let mut changed = tracking.saved().clone();
        changed.last_error = Some("external change".into());
        fs::write(
            store.path("a", "one"),
            serde_json::to_vec(&changed).unwrap(),
        )
        .unwrap();
        assert!(removal.write().is_err());
        assert_eq!(
            store
                .load("a", "one")
                .unwrap()
                .unwrap()
                .last_error
                .as_deref(),
            Some("external change")
        );
    }
    #[test]
    fn original_request_inputs_and_client_cannot_be_replaced_and_corruption_is_explicit() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().into());
        let lease = store.try_lease("a", "one").unwrap().unwrap();
        let original = saved("a", "one");
        store.save(&lease, &original).unwrap();
        let mut changed = original.clone();
        changed.request["arguments"]["request_id"] = json!("different");
        assert!(store.save(&lease, &changed).is_err());
        changed = original.clone();
        changed.inputs["snapshot_sha256"] = json!("different");
        assert!(store.save(&lease, &changed).is_err());
        assert!(store.save(&lease, &saved("b", "one")).is_err());
        assert!(store.load("b", "one").unwrap().is_none());
        fs::write(store.path("a", "one"), b"{broken").unwrap();
        assert!(store.scan().is_err());
        assert!(store.save(&lease, &original).is_err());
    }
    fn runtime(id: &str, root: &Path) -> Runtime {
        Runtime {
            launch_id: id.into(),
            pid: std::process::id(),
            created_filetime: Some(1),
            folder: root.to_owned(),
            engine_path: std::env::current_exe().unwrap(),
            engine_sha256: "engine".into(),
            snapshot_sha256: "map".into(),
            input_paths: Default::default(),
            phase: "running".into(),
            exit_code: None,
            stop_requested: false,
            last_error: None,
        }
    }
    #[test]
    fn checkpoints_preserve_newer_exit_and_ignore_late_acknowledgements() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().into());
        let mut tracking = Tracking::begin(store.clone(), saved("a", "one")).unwrap();
        let mut runtime = runtime("one", root.path());
        tracking.observe(&runtime);
        let first = tracking.checkpoint().unwrap();
        runtime.phase = "exited".into();
        runtime.exit_code = Some(259);
        runtime.stop_requested = true;
        tracking.observe(&runtime);
        assert!(tracking.checkpoint().is_none());
        first.write().unwrap();
        tracking.acknowledge(first.revision, Ok(()));
        assert!(!tracking.is_saved());
        let last = tracking.checkpoint().unwrap();
        last.write().unwrap();
        tracking.acknowledge(last.revision, Ok(()));
        tracking.acknowledge(first.revision, Err(anyhow::anyhow!("late error")));
        assert!(tracking.is_saved());
        let actual = store.load("a", "one").unwrap().unwrap();
        assert_eq!(actual.phase, "exited");
        assert_eq!(actual.runtime.unwrap(), runtime);
    }
    #[test]
    fn pending_checkpoint_keeps_lease_and_failed_save_requires_retry() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().into());
        let mut tracking = Tracking::begin(store.clone(), saved("a", "one")).unwrap();
        tracking.observe(&runtime("one", root.path()));
        let checkpoint = tracking.checkpoint().unwrap();
        tracking.acknowledge(
            checkpoint.revision,
            Err(anyhow::anyhow!("disk unavailable")),
        );
        assert!(tracking.error().is_some());
        assert!(tracking.checkpoint().is_none());
        tracking.retry();
        let retry = tracking.checkpoint().unwrap();
        drop(checkpoint);
        drop(tracking);
        assert!(store.try_lease("a", "one").unwrap().is_none());
        retry.write().unwrap();
        drop(retry);
        assert!(store.try_lease("a", "one").unwrap().is_some());
        assert_eq!(store.load("a", "one").unwrap().unwrap().phase, "running");
    }
    #[test]
    fn gui_launch_source_round_trips_and_scan_distinguishes_busy_from_uncertain() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().into());
        let mut gui = saved("editor-gui", "gui-one");
        gui.request = serde_json::json!({"source":"editor-gui","launch_id":gui.launch_id,
            "job_id":gui.job_id,"report_sha256":gui.report_sha256});
        let owner = Tracking::begin(store.clone(), gui).unwrap();
        let busy = store.recover(&Default::default()).unwrap();
        assert_eq!(busy.len(), 1);
        assert_eq!(busy[0].status, "other_editor");
        assert!(busy[0].tracking.is_none());
        drop(owner);
        let recovered = store.recover(&Default::default()).unwrap();
        assert_eq!(recovered[0].status, "uncertain");
        assert!(recovered[0].error.is_some());
        assert!(recovered[0].tracking.is_some());
        assert_eq!(
            store.load("editor-gui", "gui-one").unwrap().unwrap().phase,
            "starting"
        );
    }
    #[test]
    fn unresolved_record_dismissal_is_durable_and_cannot_dismiss_a_known_process() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().into());
        let mut tracking = Tracking::begin(store.clone(), saved("a", "one")).unwrap();
        tracking.dismiss_uncertain().unwrap();
        assert!(!tracking.is_saved());
        let checkpoint = tracking.checkpoint().unwrap();
        checkpoint.write().unwrap();
        tracking.acknowledge(checkpoint.revision, Ok(()));
        assert_eq!(store.load("a", "one").unwrap().unwrap().phase, "failed");
        drop(checkpoint);
        drop(tracking);
        assert!(Tracking::begin(store.clone(), saved("a", "one")).is_err());
        let mut tracking = Tracking::begin(store, saved("a", "two")).unwrap();
        tracking.observe(&runtime("two", root.path()));
        assert!(tracking.dismiss_uncertain().is_err());
    }
    #[cfg(windows)]
    #[test]
    fn scan_reopens_only_the_recorded_live_process_and_persists_its_exit() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        struct OwnedChild(std::process::Child);
        impl Drop for OwnedChild {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        let root = tempfile::tempdir().unwrap();
        let store = Store::new(root.path().join("records"));
        let child = OwnedChild(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "playtest_runtime::tests::owned_child_fixture",
                    "--ignored",
                    "--nocapture",
                ])
                .env("RA2_PLAYTEST_PROCESS_FIXTURE", "yes")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x08000000)
                .spawn()
                .unwrap(),
        );
        let mut runtime = Runtime::captured(
            &child.0,
            "one".into(),
            root.path().into(),
            std::env::current_exe().unwrap().canonicalize().unwrap(),
            "engine".into(),
            "map".into(),
        )
        .unwrap();
        let mut owner = Tracking::begin(store.clone(), saved("a", "one")).unwrap();
        owner.save_running(&runtime);
        assert!(owner.is_saved());
        drop(owner);
        let mut rows = store.recover(&Default::default()).unwrap();
        assert_eq!(rows.len(), 1);
        let mut row = rows.remove(0);
        assert_eq!(row.status, "running");
        assert_eq!(row.saved.runtime.as_ref(), Some(&runtime));
        assert_eq!(
            store.recover(&Default::default()).unwrap()[0].status,
            "other_editor"
        );
        let mut handle = row.process.take().unwrap();
        runtime.stop(&mut handle).unwrap();
        let started = Instant::now();
        while runtime.phase != "exited" {
            runtime.observe(&mut handle);
            assert!(started.elapsed() < Duration::from_secs(5));
            std::thread::yield_now();
        }
        let mut tracking = row.tracking.take().unwrap();
        tracking.observe(&runtime);
        let checkpoint = tracking.checkpoint().unwrap();
        checkpoint.write().unwrap();
        tracking.acknowledge(checkpoint.revision, Ok(()));
        drop(checkpoint);
        drop(tracking);
        let terminal = store.recover(&Default::default()).unwrap();
        assert_eq!(terminal[0].status, "exited");
        assert!(terminal[0].process.is_none());
        assert!(terminal[0].saved.runtime.as_ref().unwrap().stop_requested);
    }
}
