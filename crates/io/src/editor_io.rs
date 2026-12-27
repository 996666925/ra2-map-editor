//! Disk and process work stays off the UI thread. Authoring snapshots are immutable.
use crate::file_output::StagedFile;
use anyhow::{Context, Result, ensure};
use ra2_map_assets::map_resources::MapResources;
use ra2_map_document::document::{Baseline, Snapshot};
use ra2_map_i18n::tr;

use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Child,
    sync::{Arc, mpsc},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    len: u64,
    hash: u64,
}
impl Stamp {
    pub fn bytes(bytes: &[u8]) -> Self {
        Self {
            len: bytes.len() as u64,
            hash: ra2_map_assets::profile::hash(bytes),
        }
    }
    pub fn file(path: &Path) -> Result<Option<Self>> {
        match fs::read(path) {
            Ok(bytes) => Ok(Some(Self::bytes(&bytes))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
}
#[derive(Clone)]
pub enum Expected {
    Exact(Option<Stamp>),
    Capture,
}
/// Compare normalized destinations, including paths whose final file was removed.
/// This preserves the original load-time fingerprint when an Agent uses an absolute path.
pub fn same_destination(a: &Path, b: &Path) -> bool {
    fn normalize(path: &Path) -> Option<PathBuf> {
        path.canonicalize()
            .ok()
            .or_else(|| Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?)))
    }
    a == b || normalize(a).zip(normalize(b)).is_some_and(|(a, b)| a == b)
}
#[derive(Clone, Serialize, Deserialize)]
pub struct RecoveryMeta {
    pub version: u32,
    pub name: String,
    pub directory: PathBuf,
    pub target: Option<PathBuf>,
    pub expected: Option<Stamp>,
    #[serde(default)]
    pub resource_profile: Option<String>,
    #[serde(default)]
    pub reads_ares: Option<bool>,
}
pub struct RecoveryEntry {
    pub path: PathBuf,
    pub meta: RecoveryMeta,
}
pub enum Job {
    Save {
        directory: Option<PathBuf>,
        source: Option<PathBuf>,
        snapshot: Snapshot,
        path: PathBuf,
        expected: Expected,
    },
    Recover {
        snapshot: Snapshot,
        path: PathBuf,
        meta: RecoveryMeta,
    },
    Restore(PathBuf),
    Discard(PathBuf),
    PublishZip {
        snapshot: Snapshot,
        directory: PathBuf,
        source: Option<PathBuf>,
        path: PathBuf,
    },
    ExportPreview {
        bytes: Arc<[u8]>,
        path: PathBuf,
    },
    ExportHdPreview {
        snapshot: Snapshot,
        directory: PathBuf,
        source: Option<PathBuf>,
        exe: PathBuf,
        path: PathBuf,
    },
    Export {
        snapshot: Snapshot,
        directory: PathBuf,
        source: Option<PathBuf>,
        path: PathBuf,
        max_edge: u32,
        options: ra2_map_scene::visual::ViewOptions,
    },
    Play {
        options: crate::playtest::PlayOptions,
        snapshot: Snapshot,
        exe: PathBuf,
        directory: PathBuf,
        source: Option<PathBuf>,
        root: PathBuf,
    },
    PlaytestCheckpoint(crate::playtest_recovery::Checkpoint),
    PlaytestForget(crate::playtest_recovery::Removal),
    PlaytestScan {
        retained: std::collections::BTreeSet<(String, String)>,
    },
}
pub struct PlayProcess {
    pub child: Child,
    pub folder: PathBuf,
    pub runtime: crate::playtest_runtime::Runtime,
    pub tracking: Option<crate::playtest_recovery::Tracking>,
}
pub struct Saved {
    pub stamp: Stamp,
    pub warning: Option<String>,
}
pub enum Done {
    PublishZip {
        path: PathBuf,
        result: Result<usize>,
    },
    Export {
        path: PathBuf,
        result: Result<[u32; 2]>,
    },
    Scan(Result<Vec<RecoveryEntry>>),
    Save {
        document: u64,
        state: u64,
        path: PathBuf,
        result: Result<Saved>,
    },
    Recover {
        document: u64,
        state: u64,
        path: PathBuf,
        result: Result<()>,
    },
    Restore {
        path: PathBuf,
        result: Result<(Arc<Baseline>, RecoveryMeta)>,
    },
    Play(Result<Box<PlayProcess>>),
    PlaytestCheckpoint {
        launch_id: String,
        revision: u64,
        result: Result<()>,
    },
    PlaytestScan(Result<Vec<crate::playtest_recovery::RecoveredLaunch>>),
    PlaytestForget {
        launch_id: String,
        result: Result<()>,
    },
    Discard(Result<()>),
}
pub struct EditorIo {
    sender: mpsc::Sender<(ra2_map_i18n::Language, Job)>,
    pub results: mpsc::Receiver<Done>,
    pub root: PathBuf,
    disconnected: bool,
}
impl EditorIo {
    pub fn new(ctx: egui::Context, root: PathBuf) -> Result<Self> {
        let (sender, requests) = mpsc::channel();
        let (tx, results) = mpsc::channel();
        let work_root = root.clone();
        let initial_language = ra2_map_i18n::selected_language();
        std::thread::Builder::new()
            .name("editor-io".into())
            .spawn(move || {
                let _initial = ra2_map_i18n::enter(initial_language);
                let _ = tx.send(Done::Scan(scan(&work_root)));
                let _ = tx.send(Done::PlaytestScan(
                    crate::playtest_recovery::Store::new(work_root.join("playtest-records"))
                        .recover(&Default::default()),
                ));
                ctx.request_repaint();
                let mut publisher = crate::publication::Publisher::default();
                while let Ok((language, job)) = requests.recv() {
                    let _language = ra2_map_i18n::enter(language);
                    let done = match job {
                        Job::PlaytestScan { retained } => Done::PlaytestScan(
                            crate::playtest_recovery::Store::new(
                                work_root.join("playtest-records"),
                            )
                            .recover(&retained),
                        ),
                        Job::PlaytestCheckpoint(checkpoint) => Done::PlaytestCheckpoint {
                            launch_id: checkpoint.saved.launch_id.clone(),
                            revision: checkpoint.revision,
                            result: checkpoint.write(),
                        },
                        Job::PlaytestForget(removal) => Done::PlaytestForget {
                            launch_id: removal.saved.launch_id.clone(),
                            result: removal.write(),
                        },
                        Job::Save {
                            directory,
                            source,
                            snapshot,
                            path,
                            expected,
                        } => Done::Save {
                            document: snapshot.document_id,
                            state: snapshot.state_id,
                            result: crate::prepared_save::PreparedSave::prepare(
                                &mut publisher,
                                snapshot,
                                directory,
                                source,
                                path.clone(),
                                expected,
                                true,
                            )
                            .and_then(|prepared| prepared.apply(&mut publisher)),
                            path,
                        },
                        Job::Recover {
                            snapshot,
                            path,
                            mut meta,
                        } => {
                            let result = (|| {
                                meta.reads_ares = Some(snapshot.base.reads_ares);
                                let bytes = snapshot.bytes()?;
                                write_recovery(&path, &meta, &bytes)
                            })();
                            Done::Recover {
                                document: snapshot.document_id,
                                state: snapshot.state_id,
                                path,
                                result,
                            }
                        }
                        Job::Restore(path) => Done::Restore {
                            result: (|| {
                                let (meta, bytes) = read_recovery(&path)?;
                                let ares = meta
                                    .reads_ares
                                    .unwrap_or_else(ra2_map_document::source::game_reads_ares);
                                let _dialect =
                                    vera20k_core::rules::ares_switch::read_ares_way(ares);
                                let map = validate(&bytes)?;
                                Ok((
                                    Baseline::parse_with_ares(Arc::from(bytes), &map, ares)?,
                                    meta,
                                ))
                            })(),
                            path,
                        },
                        Job::Discard(path) => Done::Discard(match fs::remove_file(path) {
                            Ok(()) => Ok(()),
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                            Err(e) => Err(e.into()),
                        }),
                        Job::PublishZip {
                            snapshot,
                            directory,
                            source,
                            path,
                        } => Done::PublishZip {
                            result: publisher.publish_zip(
                                snapshot,
                                &directory,
                                source.as_deref(),
                                &path,
                            ),
                            path,
                        },
                        Job::ExportPreview { bytes, path } => Done::Export {
                            result: crate::publication::preview_png(&bytes, &path),
                            path,
                        },
                        Job::ExportHdPreview {
                            snapshot,
                            directory,
                            source,
                            exe,
                            path,
                        } => Done::Export {
                            result: (|| {
                                let resources = SessionResources::read(
                                    &directory,
                                    source.as_deref(),
                                    snapshot.resource_profile.as_deref(),
                                )?;
                                crate::map_picture::export_with_resources(
                                    &snapshot.bytes()?,
                                    &exe,
                                    &resources,
                                    &work_root,
                                    &path,
                                )
                            })(),
                            path,
                        },
                        Job::Export {
                            snapshot,
                            directory,
                            source,
                            path,
                            max_edge,
                            options,
                        } => Done::Export {
                            result: (|| {
                                let resources = source
                                    .as_deref()
                                    .map(MapResources::read)
                                    .transpose()?
                                    .flatten();
                                publisher.check_profile_with_resources(
                                    &directory,
                                    resources.as_ref(),
                                    snapshot.resource_profile.as_deref(),
                                )?;
                                let scene = publisher.scene_with_resources(
                                    snapshot.bytes()?,
                                    &directory,
                                    resources,
                                )?;
                                crate::publication::scene_png(
                                    &scene, &path, max_edge, options, true,
                                )
                            })(),
                            path,
                        },
                        Job::Play {
                            options,
                            snapshot,
                            exe,
                            directory,
                            source,
                            root,
                        } => Done::Play((|| {
                            let resources = SessionResources::read(
                                &directory,
                                source.as_deref(),
                                snapshot.resource_profile.as_deref(),
                            )?;
                            let bytes = snapshot.bytes()?;
                            launch_with_resources(&bytes, &exe, &resources, &root, &options)
                                .map(Box::new)
                        })()),
                    };
                    if tx.send(done).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            sender,
            results,
            root,
            disconnected: false,
        })
    }

    /// Drain completed operations before reporting a terminal worker failure once.
    pub fn poll(&mut self) -> Result<Option<Done>> {
        if self.disconnected {
            return Ok(None);
        }
        match self.results.try_recv() {
            Ok(done) => Ok(Some(done)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(error @ mpsc::TryRecvError::Disconnected) => {
                self.disconnected = true;
                Err(error).context(tr!(files.file_worker_stopped))
            }
        }
    }

    pub fn is_disconnected(&self) -> bool {
        self.disconnected
    }

    pub fn send(&self, job: Job) -> Result<()> {
        self.sender
            .send((ra2_map_i18n::selected_language(), job))
            .map_err(|_| anyhow::anyhow!(tr!(files.save_worker_stopped)))
    }
}
pub fn data_root() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("ra2-map-editor")
}
pub(crate) fn unique() -> String {
    format!(
        "{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
pub fn recovery_path(root: &Path, document: u64) -> PathBuf {
    root.join("recovery")
        .join(format!("{}-{document}.yrrec", unique()))
}
pub fn validate(bytes: &[u8]) -> Result<vera20k_core::map::map_file::MapFile> {
    ensure!(
        bytes.len() <= 32 * 1024 * 1024,
        tr!(files.output_map_exceeds_32_mib)
    );
    vera20k_core::map::map_file::load_from_bytes(bytes.to_vec())
        .context(tr!(files.failed_reopen_validate_map_before_writing))
}
/// A failed replacement leaves the original and the complete temporary file intact.
pub fn replace_map_with_resources(
    path: &Path,
    bytes: &[u8],
    expected: Option<Stamp>,
    resources: Option<&MapResources>,
    carry: bool,
) -> Result<Stamp> {
    if !carry {
        return replace_map(path, bytes, expected);
    }
    let resources = resources
        .map(|resources| resources.stored_bytes(path))
        .transpose()?;
    save_map_and_sidecar(path, bytes, expected, resources.as_deref(), true)
}
/// A CLI publication without --overwrite must never adopt a competing writer's map.
pub(crate) fn publish_map_with_resources(
    path: &Path,
    bytes: &[u8],
    resources: Option<&MapResources>,
    overwrite: bool,
) -> Result<Stamp> {
    let expected = if overwrite { Stamp::file(path)? } else { None };
    let resources = resources
        .map(|resources| resources.stored_bytes(path))
        .transpose()?;
    save_map_and_sidecar(path, bytes, expected, resources.as_deref(), overwrite)
}
/// Apply a map and its already validated, frozen resource sidecar as one transaction.
pub fn replace_map_with_resource_bytes(
    path: &Path,
    bytes: &[u8],
    expected: Option<Stamp>,
    resources: Option<&[u8]>,
    carry: bool,
) -> Result<Stamp> {
    if !carry {
        return replace_map(path, bytes, expected);
    }
    save_map_and_sidecar(path, bytes, expected, resources, true)
}
fn save_map_and_sidecar(
    path: &Path,
    bytes: &[u8],
    expected: Option<Stamp>,
    resources: Option<&[u8]>,
    overwrite_sidecar: bool,
) -> Result<Stamp> {
    if let Some(resources) = resources {
        MapResources::validate_stored(resources)?;
    }
    validate(bytes)?;
    ensure!(
        Stamp::file(path)? == expected,
        tr!(files.map_modified_externally)
    );
    let sidecar = MapResources::sidecar(path);
    let previous = match fs::read(&sidecar) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    ensure!(
        overwrite_sidecar || previous.is_none(),
        tr!(files.target_resource_sidecar_changed_after)
    );
    if previous.as_deref() == resources {
        return replace_map(path, bytes, expected);
    }
    update_sidecar(path, previous.as_deref(), resources)?;
    match replace_map(path, bytes, expected) {
        Ok(stamp) => Ok(stamp),
        Err(error) => {
            update_sidecar(path, resources, previous.as_deref()).context(tr!(
                files.failed_save_map_roll_back_asset,
                error = format!("{error:#}")
            ))?;
            Err(error)
        }
    }
}
// Both publication and rollback must respect external changes. Rollback restores
// the exact previous bytes, even if the old configuration was not valid JSON.
fn update_sidecar(map: &Path, before: Option<&[u8]>, after: Option<&[u8]>) -> Result<()> {
    let sidecar = MapResources::sidecar(map);
    let staged = after
        .map(|bytes| StagedFile::write(&sidecar, bytes))
        .transpose()?;
    ensure!(
        Stamp::file(&sidecar)? == before.map(Stamp::bytes),
        tr!(files.target_resource_sidecar_changed_after)
    );
    if let Some(file) = staged {
        file.publish(before.is_some()).with_context(|| {
            tr!(
                assets.saving_map_resource_settings_path,
                path = sidecar.display()
            )
        })
    } else {
        MapResources::remove(map)
    }
}
/// Publish a standalone editor file only if its on-disk contents still match.
pub fn write_checked_file(path: &Path, bytes: &[u8], expected: Expected) -> Result<Stamp> {
    let expected = match expected {
        Expected::Exact(stamp) => stamp,
        Expected::Capture => Stamp::file(path)?,
    };
    let staged = StagedFile::write(path, bytes)?;
    ensure!(
        Stamp::file(path)? == expected,
        tr!(
            files.file_modified_externally_reload_use_save,
            path = path.display()
        )
    );
    staged.publish(expected.is_some())?;
    Ok(Stamp::bytes(bytes))
}

pub fn replace_map(path: &Path, bytes: &[u8], expected: Option<Stamp>) -> Result<Stamp> {
    ensure!(
        Stamp::file(path)? == expected,
        tr!(
            files.file_modified_externally_reload_use_save,
            path = path.display()
        )
    );
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut file = tempfile::Builder::new()
        .prefix(".yr-map-")
        .suffix(".tmp")
        .make_in(parent, |path| fs::File::create_new(path))
        .context(tr!(files.failed_create_temporary_file_same_folder))?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    // A complete map must remain recoverable if validation, backup or replacement fails.
    let mut temp = file.into_temp_path();
    temp.disable_cleanup(true);
    let recovery = temp.to_path_buf();
    let result = (|| -> Result<Stamp> {
        validate(&fs::read(&temp)?)?;
        ensure!(
            Stamp::file(path)? == expected,
            tr!(files.file_changed_during_write_temporary_file)
        );
        if expected.is_some() {
            let old = fs::read(path)?;
            ensure!(
                Some(Stamp::bytes(&old)) == expected,
                tr!(files.file_changed_before_backup)
            );
            // Keep the latest three independent, exact original-byte backups.
            let backup = parent.join(format!(
                "{}.yr-editor-{}.bak",
                path.file_name().unwrap_or_default().to_string_lossy(),
                unique()
            ));
            let mut backup_file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&backup)?;
            backup_file.write_all(&old)?;
            backup_file.sync_all()?;
        }
        ensure!(
            Stamp::file(path)? == expected,
            tr!(files.file_changed_before_replacement)
        );
        if expected.is_some() {
            temp.persist(path)
        } else {
            temp.persist_noclobber(path)
        }
        .map_err(|e| {
            // A failed persist can mark the file temporary again on Windows.
            let _ = e.path.keep();
            e.error
        })
        .context(tr!(files.atomic_replacement_failed))?;
        prune_backups(path);
        Ok(Stamp::bytes(bytes))
    })();
    result.with_context(|| {
        tr!(
            files.saving_path_if_saving_fails_recover,
            path = path.display(),
            temp = recovery.display()
        )
    })
}
fn prune_backups(path: &Path) {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let prefix = format!(
        "{}.yr-editor-",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    let Ok(entries) = fs::read_dir(parent) else {
        return;
    };
    let mut backups: Vec<_> = entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&prefix)
                && name.ends_with(".bak")
                && name[prefix.len()..name.len() - 4].split('-').count() == 2
                && name[prefix.len()..name.len() - 4]
                    .bytes()
                    .all(|b| b.is_ascii_digit() || b == b'-')
        })
        .collect();
    backups.sort_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
    for entry in backups.iter().take(backups.len().saturating_sub(3)) {
        let _ = fs::remove_file(entry.path());
    }
}
pub fn write_recovery(path: &Path, meta: &RecoveryMeta, bytes: &[u8]) -> Result<()> {
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(
        meta.reads_ares
            .unwrap_or_else(ra2_map_document::source::game_reads_ares),
    );
    validate(bytes)?;
    let header = serde_json::to_vec(meta)?;
    ensure!(
        header.len() <= 65536,
        tr!(files.recovery_metadata_too_large)
    );
    fs::create_dir_all(path.parent().context(tr!(files.invalid_recovery_folder))?)?;
    StagedFile::write_with(path, |file| {
        file.write_all(b"YRREC01\n")?;
        file.write_all(&(header.len() as u32).to_le_bytes())?;
        file.write_all(&header)?;
        file.write_all(bytes)?;
        Ok(())
    })?
    .publish(true)
    .context(tr!(files.failed_replace_recovery_snapshot))
}
pub fn read_recovery(path: &Path) -> Result<(RecoveryMeta, Vec<u8>)> {
    let (meta, bytes, _) = read_recovery_stamped(path)?;
    Ok((meta, bytes))
}
/// Bind recovery metadata and map bytes to the exact file read by the worker.
pub fn read_recovery_stamped(path: &Path) -> Result<(RecoveryMeta, Vec<u8>, Stamp)> {
    let file = fs::File::open(path)?;
    ensure!(
        file.metadata()?.len() <= 33 * 1024 * 1024,
        tr!(files.recovery_file_too_large)
    );
    let mut bytes = Vec::new();
    file.take(33 * 1024 * 1024).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() >= 12 && &bytes[..8] == b"YRREC01\n",
        tr!(files.invalid_recovery_file_header)
    );
    let len = u32::from_le_bytes(bytes[8..12].try_into()?) as usize;
    ensure!(
        len <= 65536 && 12 + len <= bytes.len(),
        tr!(files.recovery_file_truncated)
    );
    let meta: RecoveryMeta = serde_json::from_slice(&bytes[12..12 + len])?;
    ensure!(
        meta.version == 1,
        tr!(files.unsupported_recovery_file_version)
    );
    let stamp = Stamp::bytes(&bytes);
    Ok((meta, bytes[12 + len..].to_vec(), stamp))
}
fn scan(root: &Path) -> Result<Vec<RecoveryEntry>> {
    let directory = root.join("recovery");
    fs::create_dir_all(&directory)?;
    let mut entries: Vec<_> = fs::read_dir(directory)?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|e| e == "yrrec"))
        .collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.metadata().and_then(|m| m.modified()).ok()));
    Ok(entries
        .into_iter()
        .take(32)
        .filter_map(|e| {
            read_recovery(&e.path())
                .ok()
                .map(|(meta, _)| RecoveryEntry {
                    path: e.path(),
                    meta,
                })
        })
        .collect())
}
pub fn launch(
    bytes: &[u8],
    exe: &Path,
    directory: &Path,
    root: &Path,
    options: &crate::playtest::PlayOptions,
) -> Result<PlayProcess> {
    let resources = SessionResources::read(directory, None, None)?;
    launch_with_resources(bytes, exe, &resources, root, options)
}

fn launch_with_resources(
    bytes: &[u8],
    exe: &Path,
    resources: &SessionResources,
    root: &Path,
    options: &crate::playtest::PlayOptions,
) -> Result<PlayProcess> {
    crate::prepared_playtest::prepare_with_resources(bytes, exe, resources, root, options)?
        .launch_gui(root)
}

#[derive(Clone)]
pub(crate) struct SessionResources {
    directory: PathBuf,
    map: Option<MapResources>,
    base_revision: ra2_map_assets::profile::Revision,
    pub(crate) revision: ra2_map_assets::profile::Revision,
}
pub(crate) struct PreparedSession {
    bot: Option<crate::playtest::PlaytestBot>,
    pub directory: PathBuf,
    pub ares: vera20k_core::util::ares_launch::AresSetting,
    pub extensions: [(&'static str, ra2_map_assets::map_resources::ExtensionMode); 3],
    pub map: vera20k_core::map::map_file::MapFile,
    pub bytes: Vec<u8>,
}

impl PreparedSession {
    pub(crate) fn spawn_ini(&self, options: &crate::playtest::PlayOptions) -> Result<String> {
        let mut spawn = options.spawn_ini_with_bot(&self.map, self.ares, self.bot.as_ref())?;
        for (name, mode) in self.extensions {
            spawn = String::from_utf8(vera20k_core::util::ini_writer::set_ini_values(
                spawn.as_bytes(),
                "Settings",
                &[(name, mode.extension_setting().ini_value())],
            ))?;
        }
        Ok(spawn)
    }
}

impl SessionResources {
    pub(crate) fn recheck(&self) -> Result<()> {
        ra2_map_assets::profile::Revision::scan_with_resources(
            &self.directory,
            self.map.as_ref(),
            &|| false,
        )?
        .check(Some(&self.revision.id()))
    }
    pub(crate) fn read(
        directory: &Path,
        source: Option<&Path>,
        expected: Option<&str>,
    ) -> Result<Self> {
        let directory =
            fs::canonicalize(directory).context(tr!(files.game_resource_folder_does_not_exist))?;
        let map = source.map(MapResources::read).transpose()?.flatten();
        let base_revision =
            ra2_map_assets::profile::Revision::scan_controlled(&directory, &|| false)?;
        let revision = ra2_map_assets::profile::Revision::scan_with_resources_from_base(
            &directory,
            map.as_ref(),
            base_revision.clone(),
            &|| false,
        )?;
        revision.check(expected)?;
        Ok(Self {
            directory,
            map,
            base_revision,
            revision,
        })
    }

    pub(crate) fn prepare(
        &self,
        bytes: &[u8],
        folder: &Path,
        options: &crate::playtest::PlayOptions,
    ) -> Result<PreparedSession> {
        let view = ra2_map_assets::resource_view::ResourceView::with_revisions(
            &self.directory,
            self.map.as_ref(),
            self.base_revision.clone(),
            self.revision.clone(),
            &|| false,
        )?;
        // ResourceView resolves Auto with a mounted Ares archive to On.
        // Another editor tab may have changed the process launch default.
        let reads_ares = view.ares == vera20k_core::util::ares_launch::AresSetting::On;
        let _dialect = vera20k_core::rules::ares_switch::read_ares_way(reads_ares);
        let mut compiled = crate::map_ui_text::compile(bytes)?;
        let mut map = validate(&compiled.bytes)?;
        crate::wasm_mission::verify_map(&map.ini)?;
        let bot = options.load_bot()?;
        let root = view.materialize(&map.header.theater, &|| false)?;
        // Preserve the original game's ART when an override relies on its
        // Picture declarations. Flattening both roots would erase that fallback.
        let separate_art = root != self.directory
            && ra2_map_assets::assets::needs_game_folder_picture_fallback(
                &view.manager_for_theater(&map.header.theater)?,
                &map.header.theater,
            );
        let mod_root = self.selected_mod_root()?;
        let default_art = crate::map_ui_text::uses_default_art(&map.ini);
        let art = crate::map_ui_art::Plan::read(&map.ini);
        let payload = if !default_art && compiled.strings.is_empty() && art.is_empty() {
            std::collections::BTreeMap::new()
        } else {
            let manager = view.manager_for_theater(&map.header.theater)?;
            compiled.resources(&manager, &mut map, art)?
        };
        let directory = prepare_playtest_files(
            folder,
            &self.directory,
            (root != self.directory && !separate_art).then_some(root.as_path()),
            payload.clone(),
            options,
        )?;
        if let Some(bot) = &bot {
            crate::playtest::PlayOptions::stage_bot(bot, folder)?;
        }
        let selected_mod = (separate_art || mod_root.is_some()).then_some("MapResources");
        if let Some(mod_name) = selected_mod {
            let target = folder.join("settings/Mods").join(mod_name);
            if let Some(mod_root) = &mod_root {
                stage_playtest_mod(mod_root, &target)?;
            }
            if separate_art {
                stage_session_assets(
                    &target,
                    &[root.as_path()],
                    std::collections::BTreeMap::new(),
                )?;
                if mod_root.is_none() {
                    fs::write(
                        target.join("mod.ini"),
                        "[Mod]\nName=MapResources\nVersion=1\n",
                    )?;
                }
                pin_playtest_mod_loading(&target)?;
            }
            if !payload.is_empty() {
                stage_session_assets(&target, &[], payload)?;
            }
        }
        let settings = folder.join("settings/VERA.INI");
        let mut text = fs::read_to_string(&settings)?;
        use std::fmt::Write as _;
        writeln!(text, "Ares={}", view.ares.ini_value())?;
        for (name, mode) in view.config_extension_modes() {
            writeln!(text, "{name}={}", mode.extension_setting().ini_value())?;
        }
        fs::write(settings, text)?;
        let ini = view.ini_config();
        let config = folder.join("config.toml");
        let text = fs::read_to_string(&config)?;
        use vera20k_core::util::ini_roots::IniProfile;
        let profile = if ini.profile == IniProfile::Custom {
            "custom"
        } else {
            "yr"
        };
        let updated = edit_playtest_config(
            &text,
            &[
                ("paths", "mod", selected_mod),
                ("ini", "profile", Some(profile)),
                ("ini", "rules", ini.rules.as_deref()),
                ("ini", "art", ini.art.as_deref()),
                ("ini", "ai", ini.ai.as_deref()),
                ("ini", "sound", ini.sound.as_deref()),
                ("ini", "eva", ini.eva.as_deref()),
                ("ini", "theme", ini.theme.as_deref()),
                ("ini", "modes", ini.modes.as_deref()),
                ("ini", "theater_suffix", ini.theater_suffix.as_deref()),
            ],
        )?;
        fs::write(config, updated)?;
        Ok(PreparedSession {
            bot,
            directory,
            ares: view.ares,
            extensions: view.config_extension_modes(),
            map,
            bytes: compiled.bytes,
        })
    }

    /// A selected VERA mod directory needs to be activated as a mod in the
    /// isolated playtest profile, not just flattened into its asset root.
    /// This keeps native mod archives and manifest defaults available too.
    fn selected_mod_root(&self) -> Result<Option<PathBuf>> {
        let Some(resources) = &self.map else {
            return Ok(None);
        };
        let paths = resources.paths(&self.directory)?;
        let mut candidates = Vec::new();
        for root in paths.high.iter().chain(&paths.extra) {
            if has_mod_manifest(root)? && !candidates.contains(root) {
                candidates.push(root.clone());
            }
        }
        ensure!(
            candidates.len() <= 1,
            tr!(files.map_additional_assets_contain_multiple)
        );
        Ok(candidates.pop())
    }
}

fn has_mod_manifest(root: &Path) -> Result<bool> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case("mod.ini")
            && entry.metadata()?.is_file()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Stage the Mod manifest and its root-level archives in the isolated profile.
/// Loose INIs and art are staged separately. Normalize names like the resource
/// view so later overlays replace these files on case-sensitive hosts too.
fn stage_playtest_mod(source: &Path, target: &Path) -> Result<()> {
    fs::create_dir_all(target)?;
    let mut entries = fs::read_dir(source)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let from = entry.path();
        if !entry.metadata()?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let is_manifest = name.to_string_lossy().eq_ignore_ascii_case("mod.ini");
        let is_archive = from
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mix"));
        if !is_manifest && !is_archive {
            continue;
        }
        let to = target.join(name.to_string_lossy().to_ascii_lowercase());
        if is_archive {
            ra2_map_assets::resource_view::stage_file(&from, &to)?;
        } else {
            fs::copy(&from, &to)
                .with_context(|| tr!(files.staging_mod_manifest_path, path = from.display()))?;
        }
    }
    Ok(())
}

/// Moving loose resource files into a Mod must not newly enable launcher/DLL
/// discovery. An empty loading section keeps the resolved INI roots and default
/// archives; authored loading declarations remain authoritative.
fn pin_playtest_mod_loading(directory: &Path) -> Result<()> {
    let definition = vera20k_core::assets::mod_definition::ModDefinition::read(directory)
        .map_err(anyhow::Error::msg)?;
    if !definition.declares_loading() {
        let path = directory.join("mod.ini");
        let mut bytes = fs::read(&path)?;
        let loading = b"\n[Archives]\n";
        // Keep ordinary metadata byte for byte. At the manifest's 64 KiB
        // reader limit, retain its parsed display fields in a compact form
        // instead of making a previously valid manifest too large to load.
        if bytes.len() + loading.len() > 64 * 1024 {
            bytes = b"[Mod]\n".to_vec();
            for (key, value) in [
                ("Name", &definition.name),
                ("Version", &definition.version),
                ("Author", &definition.author),
                ("About", &definition.about),
                ("Terms", &definition.terms),
                ("Needs", &definition.needs),
            ] {
                if let Some(value) = value {
                    writeln!(bytes, "{key}={value}")?;
                }
            }
            if definition.unit_command_panel || definition.radar_coverage {
                writeln!(bytes, "[HUD]")?;
                writeln!(bytes, "UnitCommandPanel={}", definition.unit_command_panel)?;
                writeln!(bytes, "RadarCoverage={}", definition.radar_coverage)?;
            }
        }
        bytes.extend_from_slice(loading);
        fs::write(path, bytes)?;
    }
    Ok(())
}

pub(crate) fn prepare_playtest_files(
    folder: &Path,
    directory: &Path,
    additional: Option<&Path>,
    resources: std::collections::BTreeMap<String, Vec<u8>>,
    options: &crate::playtest::PlayOptions,
) -> Result<PathBuf> {
    let game_dir = if resources.is_empty() && additional.is_none() {
        directory.to_path_buf()
    } else {
        let assets = folder.join("assets");
        // AssetManager reads loose files only under ra2_dir, not cwd. Keep the
        // original resources alongside mission overrides in this session's root.
        let roots: Vec<_> = [Some(directory), additional]
            .into_iter()
            .flatten()
            .collect();
        stage_session_assets(&assets, &roots, resources)?;
        assets
    };
    let config = edit_playtest_config(
        "",
        &[
            ("paths", "ra2_dir", Some(&game_dir.to_string_lossy())),
            (
                "paths",
                "settings_dir",
                Some(&folder.join("settings").to_string_lossy()),
            ),
        ],
    )?;
    fs::write(folder.join("config.toml"), config)?;
    options.write_settings(&folder.join("settings"))?;
    Ok(game_dir)
}

/// VERA's legacy reader accepts single-line strings only. Force basic strings
/// even when TOML's default formatter would choose a multiline literal.
fn edit_playtest_config(contents: &str, updates: &[(&str, &str, Option<&str>)]) -> Result<String> {
    use toml_edit::{DocumentMut, Item, Table, Value};
    use toml_writer::{ToTomlValue as _, TomlStringBuilder};

    // The engine matches raw names, so even valid TOML like 'ra2_dir' is
    // ignored. Keep the comments and whitespace that KeyMut::fmt clears.
    fn bare_key(table: &mut Table, name: &str) {
        if let Some(mut key) = table.key_mut(name) {
            let decor = key.leaf_decor().clone();
            key.fmt();
            *key.leaf_decor_mut() = decor;
        }
    }

    let mut doc = contents
        .parse::<DocumentMut>()
        .context(tr!(files.parsing_playtest_config_toml))?;
    for &(section, key, value) in updates {
        let Some(value) = value else { continue };
        bare_key(doc.as_table_mut(), section);
        let table = doc
            .entry(section)
            .or_insert(Item::Table(Table::new()))
            .as_table_mut()
            .with_context(|| tr!(files.section_table_config_toml, section = section))?;
        table.set_dotted(false);
        bare_key(table, key);
        let mut string = TomlStringBuilder::new(value)
            .as_basic()
            .to_toml_value()
            .parse::<Value>()?;
        if let Some(existing) = table.get_mut(key) {
            let old = existing
                .as_value_mut()
                .filter(|v| v.is_str())
                .with_context(|| {
                    tr!(
                        files.section_key_string_config_toml,
                        section = section,
                        key = key
                    )
                })?;
            *string.decor_mut() = old.decor().clone();
            *old = string;
        } else {
            table.insert(key, Item::Value(string));
        }
    }
    let text = doc.to_string();
    Ok(if contents.contains("\r\n") {
        text.replace('\n', "\r\n")
    } else {
        text
    })
}

/// Copy mutable loose files and share immutable archives in a session root.
fn stage_session_assets(
    directory: &Path,
    roots: &[&Path],
    resources: std::collections::BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    fs::create_dir_all(directory)?;
    let mut files = std::collections::BTreeMap::new();
    for root in roots {
        collect_session_assets(root, &mut files)?;
    }
    for (name, source) in files {
        if resources.contains_key(&name) {
            continue;
        }
        let target = directory.join(&name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        // A previous layer may be a hard link. Unlink before replacing it so
        // fs::copy's fallback can never overwrite an original game archive.
        if fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target)?;
        }
        if name.ends_with(".mix") || name.ends_with(".bag") {
            ra2_map_assets::resource_view::stage_file(&source, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    for (name, value) in resources {
        let target = directory.join(name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::symlink_metadata(&target).is_ok() {
            fs::remove_file(&target)?;
        }
        fs::write(target, value)?;
    }
    Ok(())
}

fn collect_session_assets(
    directory: &Path,
    files: &mut std::collections::BTreeMap<String, PathBuf>,
) -> Result<()> {
    let mut collected = std::collections::BTreeMap::new();
    ra2_map_assets::resource_view::collect_tree(
        directory,
        Path::new(""),
        &mut collected,
        true,
        &mut Vec::new(),
        &|| false,
    )?;
    files.extend(collected);
    Ok(())
}

#[cfg(test)]
mod tests;
