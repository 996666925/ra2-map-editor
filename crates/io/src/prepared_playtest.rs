//! The GUI and external clients prepare the same isolated game session.
use crate::{
    editor_io::{PlayProcess, SessionResources},
    playtest::PlayOptions,
};
use anyhow::{Context, Result, ensure};
use ra2_map_document::document::Snapshot;
use ra2_map_i18n::tr;
use serde_json::{Value, json};
use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use vera20k_core::util::sha256::sha256_hex;

const ENGINE_LIMIT: u64 = 256 * 1024 * 1024;
const CONTROL_LIMIT: u64 = 64 * 1024 * 1024;
const CONTROL_FILES: &[&str] = &[
    "spawnmap.ini",
    "spawn.ini",
    "config.toml",
    "editor-session.json",
    "settings/VERA.INI",
    "settings/Bots/editor-bot.wasm",
];

/// Dropping an unlaunched preparation removes only its private temporary directory.
pub struct PreparedPlaytest {
    folder: tempfile::TempDir,
    engine: PathBuf,
    engine_sha256: String,
    game_directory: PathBuf,
    files: Vec<Value>,
    report: Value,
    resources: Option<SessionResources>,
    staged_revision: ra2_map_assets::profile::Revision,
}

fn fingerprint(path: &Path, limit: u64) -> Result<(u64, String)> {
    let file =
        fs::File::open(path).with_context(|| tr!(playtest.read_path, path = path.display()))?;
    ensure!(
        file.metadata()?.is_file(),
        tr!(playtest.expected_file_path, path = path.display())
    );
    ensure!(
        file.metadata()?.len() <= limit,
        tr!(
            playtest.file_exceeds_preparation_limit_path,
            path = path.display()
        )
    );
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= limit,
        tr!(playtest.file_grew_beyond_preparation_limit)
    );
    Ok((bytes.len() as u64, sha256_hex(&bytes)))
}
fn controls(folder: &Path) -> Result<Vec<Value>> {
    CONTROL_FILES
        .iter()
        .filter_map(|name| {
            let path = folder.join(name);
            if *name == "settings/Bots/editor-bot.wasm" && !path.exists() {
                return None;
            }
            Some(
                fingerprint(&path, CONTROL_LIMIT)
                    .map(|(bytes, sha256)| json!({"path":name,"bytes":bytes,"sha256":sha256})),
            )
        })
        .collect()
}

pub fn prepare(
    snapshot: Snapshot,
    engine: PathBuf,
    directory: PathBuf,
    source: Option<PathBuf>,
    root: PathBuf,
    options: PlayOptions,
) -> Result<PreparedPlaytest> {
    ensure!(
        engine.is_absolute(),
        tr!(playtest.game_executable_absolute_path)
    );
    let _dialect = vera20k_core::rules::ares_switch::read_ares_way(snapshot.base.reads_ares);
    let resources = SessionResources::read(
        &directory,
        source.as_deref(),
        snapshot.resource_profile.as_deref(),
    )?;
    let bytes = snapshot.bytes()?;
    let mut prepared = prepare_with_resources(&bytes, &engine, &resources, &root, &options)?;
    prepared.report["document_id"] = json!(snapshot.document_id.to_string());
    prepared.report["source"] = json!("current_unsaved_document");
    Ok(prepared)
}

pub(crate) fn prepare_with_resources(
    bytes: &[u8],
    engine: &Path,
    resources: &SessionResources,
    root: &Path,
    options: &PlayOptions,
) -> Result<PreparedPlaytest> {
    let engine = engine
        .canonicalize()
        .context(tr!(playtest.vera20k_executable_does_not_exist))?;
    let (_, engine_sha256) = fingerprint(&engine, ENGINE_LIMIT)?;
    fs::create_dir_all(root.join("playtest"))?;
    let folder = tempfile::Builder::new()
        .prefix("prepared-")
        .tempdir_in(root.join("playtest"))?;
    let session = resources.prepare(bytes, folder.path(), options)?;
    let spawn = session.spawn_ini(options)?;
    fs::write(folder.path().join("spawnmap.ini"), &session.bytes)?;
    fs::write(folder.path().join("spawn.ini"), spawn)?;
    crate::provenance::write(
        &folder.path().join("editor-session.json"),
        &session.bytes,
        &resources.revision,
        Some(&engine),
    )?;
    let files = controls(folder.path())?;
    resources
        .recheck()
        .context(tr!(playtest.game_resources_changed_during_preparation))?;
    let staged_revision = ra2_map_assets::profile::Revision::scan(folder.path())?;
    ensure!(
        fingerprint(&engine, ENGINE_LIMIT)?.1 == engine_sha256,
        tr!(playtest.game_executable_changed_during_preparation)
    );
    let report = json!({"source":"map_bytes","folder":folder.path(),"engine_path":engine,"engine_sha256":engine_sha256,
        "snapshot_sha256":sha256_hex(&session.bytes),"byte_length":session.bytes.len(),"resource_revision":resources.revision.id(),
        "options":options,"files":files,"manifest_scope":"launch_control_files","game_directory":session.directory,
        "resource_policy":"Existing resource materialization; shared and staged resources are rechecked before launch","staged_resource_revision":staged_revision.id(),"process_started":false});
    Ok(PreparedPlaytest {
        folder,
        engine,
        engine_sha256,
        game_directory: session.directory,
        files,
        report,
        resources: Some(resources.clone()),
        staged_revision,
    })
}

impl PreparedPlaytest {
    pub fn report(&self) -> &Value {
        &self.report
    }
    /// Inspect the exact executable and generated inputs again before starting.
    pub fn verify(&self) -> Result<()> {
        ensure!(
            fingerprint(&self.engine, ENGINE_LIMIT)?.1 == self.engine_sha256,
            tr!(playtest.prepared_executable_changed_prepare_again)
        );
        ensure!(
            controls(self.folder.path())? == self.files,
            tr!(playtest.prepared_launch_files_changed_prepare_again)
        );
        if let Some(resources) = &self.resources {
            resources
                .recheck()
                .context(tr!(playtest.shared_game_resources_changed_prepare_again))?;
        }
        ensure!(
            ra2_map_assets::profile::Revision::scan(self.folder.path())? == self.staged_revision,
            tr!(playtest.prepared_resources_changed_prepare_again)
        );
        Ok(())
    }
    pub fn launch_gui(self, root: &Path) -> Result<PlayProcess> {
        let id = format!(
            "playtest-run-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        );
        let job_id = format!("gui-{id}");
        let digest = sha256_hex(&serde_json::to_vec(self.report())?);
        let saved = crate::playtest_recovery::SavedLaunch {
            version: 1,
            client: "editor-gui".into(),
            launch_id: id.clone(),
            job_id: job_id.clone(),
            report_sha256: digest.clone(),
            request: json!({"source":"editor-gui","launch_id":id,"job_id":job_id,"report_sha256":digest}),
            inputs: self.report().clone(),
            phase: "starting".into(),
            runtime: None,
            last_error: None,
        };
        self.launch_tracked(
            crate::playtest_recovery::Store::new(root.join("playtest-records")),
            saved,
        )
    }
    pub fn launch_tracked(
        self,
        store: crate::playtest_recovery::Store,
        saved: crate::playtest_recovery::SavedLaunch,
    ) -> Result<PlayProcess> {
        ensure!(
            saved.phase == "starting" && saved.runtime.is_none() && saved.inputs == *self.report(),
            tr!(playtest.launch_record_differs_preparation)
        );
        let launch_id = saved.launch_id.clone();
        let mut tracking = crate::playtest_recovery::Tracking::begin(store, saved)?;
        match self.launch_as(launch_id) {
            Ok(mut process) => {
                tracking.save_running(&process.runtime);
                process.tracking = Some(tracking);
                Ok(process)
            }
            Err(error) => {
                tracking.failed(&error);
                Err(error)
            }
        }
    }
    fn launch_as(self, launch_id: String) -> Result<PlayProcess> {
        self.verify()?;
        let input_paths =
            crate::playtest_output::inventory(self.folder.path(), &Default::default())?
                .entries
                .into_iter()
                .map(|entry| entry.path)
                .collect();
        let out = fs::File::create(self.folder.path().join("stdout.log"))?;
        let err = fs::File::create(self.folder.path().join("stderr.log"))?;
        let mut command = Command::new(&self.engine);
        if std::env::var_os("VERA20K_HD_ART_PACK").is_none()
            && let Some(pack) =
                crate::map_picture::session_hd_pack(self.folder.path(), &self.game_directory)
        {
            command.env("VERA20K_HD_ART_PACK", pack);
        }
        command
            .arg("-SPAWN")
            .current_dir(self.folder.path())
            .env("RA2_DIR", &self.game_directory)
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command
            .spawn()
            .context(tr!(playtest.failed_launch_vera20k_playtest))?;
        let mut runtime = match crate::playtest_runtime::Runtime::captured(
            &child,
            launch_id,
            self.folder.path().to_owned(),
            self.engine.clone(),
            self.engine_sha256.clone(),
            self.report["snapshot_sha256"].as_str().unwrap().into(),
        ) {
            Ok(runtime) => runtime,
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
        };
        runtime.input_paths = input_paths;
        Ok(PlayProcess {
            child,
            folder: self.folder.keep(),
            runtime,
            tracking: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn staged() -> PreparedPlaytest {
        let folder = tempfile::tempdir().unwrap();
        fs::create_dir(folder.path().join("settings")).unwrap();
        for file in CONTROL_FILES.iter().filter(|name| !name.contains("Bots")) {
            fs::write(folder.path().join(file), file.as_bytes()).unwrap();
        }
        let engine = folder.path().join("test.exe");
        fs::write(&engine, b"fixture only; never execute").unwrap();
        let staged_revision = ra2_map_assets::profile::Revision::scan(folder.path()).unwrap();
        PreparedPlaytest {
            engine_sha256: fingerprint(&engine, ENGINE_LIMIT).unwrap().1,
            files: controls(folder.path()).unwrap(),
            engine,
            game_directory: folder.path().to_owned(),
            folder,
            report: json!({}),
            staged_revision,
            resources: None,
        }
    }
    #[test]
    fn exact_inputs_detect_external_changes_and_drop_cleans_only_owned_directory() {
        let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
        let prepared = staged();
        let folder = prepared.folder.path().to_owned();
        prepared.verify().unwrap();
        fs::write(folder.join("spawn.ini"), b"changed").unwrap();
        assert!(
            prepared
                .verify()
                .unwrap_err()
                .to_string()
                .contains("files changed")
        );
        drop(prepared);
        assert!(!folder.exists());
        let prepared = staged();
        fs::write(&prepared.engine, b"other executable").unwrap();
        assert!(
            prepared
                .verify()
                .unwrap_err()
                .to_string()
                .contains("executable changed")
        );
    }
    #[test]
    fn fingerprints_bound_actual_reads_and_reject_directories() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("input");
        fs::write(&file, b"123456").unwrap();
        assert!(fingerprint(&file, 5).is_err());
        assert!(fingerprint(folder.path(), 100).is_err());
        assert_eq!(fingerprint(&file, 6).unwrap(), (6, sha256_hex(b"123456")));
    }
    #[test]
    fn shared_and_staged_resource_changes_require_preparation_again() {
        let _language = ra2_map_i18n::enter(ra2_map_i18n::Language::English);
        let original = tempfile::tempdir().unwrap();
        fs::write(
            original.path().join("rulesmd.ini"),
            b"[General]\nValue=one\n",
        )
        .unwrap();
        let mut prepared = staged();
        prepared.resources = Some(SessionResources::read(original.path(), None, None).unwrap());
        prepared.verify().unwrap();
        fs::write(
            original.path().join("rulesmd.ini"),
            b"[General]\nValue=changed\n",
        )
        .unwrap();
        assert!(
            format!("{:#}", prepared.verify().unwrap_err())
                .contains("Shared game resources changed")
        );
        prepared.resources = None;
        fs::write(
            prepared.folder.path().join("new-resource.ini"),
            b"[New]\nValue=one\n",
        )
        .unwrap();
        assert!(
            prepared
                .verify()
                .unwrap_err()
                .to_string()
                .contains("Prepared resources changed")
        );
    }
    #[test]
    #[ignore = "Requires RA2_DIR and VERA20K_EXE; stages real game resources without launching"]
    fn retail_preparation_freezes_actual_snapshot_options_and_files_without_launching() {
        let directory = PathBuf::from(std::env::var("RA2_DIR").unwrap());
        let engine = PathBuf::from(std::env::var("VERA20K_EXE").unwrap());
        let bytes = ra2_map_document::new_map::NewMapOptions {
            width: 40,
            height: 25,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let map = crate::editor_io::validate(&bytes).unwrap();
        let base =
            ra2_map_document::document::Baseline::parse(std::sync::Arc::from(bytes), &map).unwrap();
        let mut document = ra2_map_document::document::MapDocument::new(base);
        document
            .set(
                ra2_map_document::document::Target::IniNew("Basic".into(), "AgentPrepared".into()),
                Some(ra2_map_document::document::Value::Ini(b"yes".to_vec())),
            )
            .unwrap();
        let snapshot = document.snapshot();
        let expected = snapshot.bytes().unwrap();
        let root = tempfile::tempdir().unwrap();
        let prepared = prepare(
            snapshot,
            engine,
            directory,
            None,
            root.path().to_owned(),
            PlayOptions::default(),
        )
        .unwrap();
        prepared.verify().unwrap();
        let report = prepared.report();
        assert_eq!(report["snapshot_sha256"], sha256_hex(&expected));
        assert_eq!(
            fs::read(prepared.folder.path().join("spawnmap.ini")).unwrap(),
            expected
        );
        assert_eq!(report["process_started"], false);
        assert!(!prepared.folder.path().join("stdout.log").exists());
        for file in report["files"].as_array().unwrap() {
            let path = prepared.folder.path().join(file["path"].as_str().unwrap());
            assert_eq!(file["sha256"], sha256_hex(&fs::read(path).unwrap()));
        }
        let folder = prepared.folder.path().to_owned();
        drop(prepared);
        assert!(!folder.exists());
    }
}
