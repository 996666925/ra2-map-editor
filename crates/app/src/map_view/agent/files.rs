//! Bounded background file preparation and publication. UI saves use the same IO command.
use super::*;
use anyhow::ensure;
use ra2_map_io::{
    editor_io::{Expected, Saved},
    prepared_export::{ExportKind, PreparedExport},
    prepared_save::PreparedSave,
    ui_image_import::PreparedImageImport,
};
use ra2_map_mcp::contracts::*;
use std::collections::VecDeque;

fn is_loaded_disk_source(view: &MapView, path: &Path) -> bool {
    view.editor
        .source_input()
        .and_then(MapInput::disk_path)
        .is_some_and(|source| ra2_map_io::editor_io::same_destination(source, path))
}

enum Work {
    HdPreview {
        id: String,
        snapshot: ra2_map_document::document::Snapshot,
        directory: PathBuf,
        source: Option<PathBuf>,
        engine: PathBuf,
        root: PathBuf,
        path: PathBuf,
        overwrite: bool,
    },
    ImportImage {
        id: String,
        source: PathBuf,
        map: PathBuf,
        reserved: Vec<String>,
    },
    Export {
        id: String,
        bytes: Arc<[u8]>,
        kind: ExportKind,
        path: PathBuf,
        overwrite: bool,
    },
    Prepare {
        id: String,
        snapshot: ra2_map_document::document::Snapshot,
        directory: PathBuf,
        source: Option<PathBuf>,
        path: PathBuf,
        expected: Expected,
        overwrite: bool,
    },
    Apply {
        id: String,
        prepared: Box<PreparedFile>,
        call: Call,
        journal: ra2_map_mcp::journal::Journal,
    },
}

enum PreparedFile {
    Save(PreparedSave),
    Export(PreparedExport),
    Image(PreparedImageImport),
    HdPreview(PreparedExport, Value),
}
impl PreparedFile {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Save(p) => &p.bytes,
            Self::Export(p) => &p.bytes,
            Self::Image(p) => &p.bytes,
            Self::HdPreview(p, _) => &p.bytes,
        }
    }
    fn details(&self) -> Value {
        match self {
            Self::Save(_) => json!({"operation":"save_map","source":"current_unsaved_document"}),
            Self::Export(p) => {
                json!({"operation":p.kind.name(),"source":"loaded_original","source_stamp":p.source_stamp,"dimensions":p.size})
            }
            Self::Image(p) => p.output(),
            Self::HdPreview(_, details) => details.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hd_export_rejects_source_overwrite_and_bad_paths_then_reports_missing_engine_without_side_effects()
     {
        let (mut view, root, _fixture) = fixture_view();
        let mut files = Files::new(root.join("operations"));
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let source = root.join("current.map");
        view.editor.set_target_for_test(Some(source.clone()));
        let call = |id: &str, path: &Path, engine: &Path| Call {
            client: "files-test".into(),
            tool: "file_prepare".into(),
            arguments: json!({"context_id":"verified","request_id":id,"operation":{"op":"export_hd_preview","path":path,"engine":engine,"overwrite":"deny"}}),
        };
        let engine = root.join("missing.exe");
        assert!(
            files
                .prepare(
                    &call("source", &source, &engine),
                    &view,
                    &egui::Context::default()
                )
                .is_err()
        );
        assert!(
            files
                .prepare(
                    &call("relative", &root.join("out.png"), Path::new("relative.exe")),
                    &view,
                    &egui::Context::default()
                )
                .is_err()
        );
        assert!(
            files
                .prepare(
                    &call("extension", &root.join("out.map"), &engine),
                    &view,
                    &egui::Context::default()
                )
                .is_err()
        );
        assert!(files.plans.is_empty());
        let path = root.join("out.png");
        let plan = files
            .prepare(
                &call("missing", &path, &engine),
                &view,
                &egui::Context::default(),
            )
            .unwrap();
        let failed = wait(
            &mut files,
            &mut view,
            plan["file_plan_id"].as_str().unwrap(),
        );
        assert_eq!(failed["status"], "failed");
        assert!(
            failed["error_detail"]
                .as_str()
                .unwrap()
                .contains("executable does not exist")
        );
        assert!(!path.exists());
        assert!(!view.editor.saving);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        drop(files);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    fn fixture_view() -> (MapView, PathBuf, ra2_map_assets::test_support::Fixture) {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let mut install = fixture.install();
        install.catalog =
            ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let bytes = crate::new_map::NewMapOptions {
            title: "Prepared save".into(),
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        let scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "Untitled.yrm",
            "test".into(),
            bytes,
            Instant::now(),
        )
        .unwrap();
        let (mut view, root) = super::super::super::test_support::view();
        view.directory = fixture.0.clone();
        view.editor.prepare_document_load(fixture.0.clone());
        view.editor.attach(&scene);
        view.editor.mark_new();
        view.scene = Some(scene);
        (view, root, fixture)
    }
    fn prepare(files: &mut Files, view: &MapView, path: &Path) -> Value {
        files.prepare(&Call {client:"files-test".into(),tool:"file_prepare".into(),arguments:json!({"context_id":"checked-by-router","request_id":identity("prepare"),"operation":{"op":"save_map","path":path,"overwrite":"deny"}})},view,&egui::Context::default()).unwrap()
    }
    fn application(plan: &Value) -> Call {
        Call {
            client: "files-test".into(),
            tool: "file_apply".into(),
            arguments: json!({"file_plan_id":plan["file_plan_id"],"generation":1,"request_id":identity("save")}),
        }
    }
    #[test]
    fn image_plan_publishes_frozen_files_preserves_history_and_recovers_receipt() {
        let (mut view, root, _fixture) = fixture_view();
        let mut files = Files::new(root.join("operations"));
        let map = root.join("saved.map");
        let save = prepare(&mut files, &view, &map);
        let id = save["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        files.apply(&application(&save), &mut view).unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "complete");
        let source = root.join("image.png");
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut bytes,
            &[1, 2, 3, 255],
            1,
            1,
            image::ExtendedColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        std::fs::write(&source, bytes.into_inner()).unwrap();
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = (
            view.editor.document().unwrap().id,
            view.editor.document().unwrap().edit_revision(),
            view.editor.document().unwrap().history_token(false),
            view.editor.dirty(),
        );
        let call = Call {
            client: "files-test".into(),
            tool: "file_prepare".into(),
            arguments: json!({"context_id":"router-checked","request_id":"import-image","operation":{"op":"import_ui_png","source":source}}),
        };
        let plan = files
            .prepare(&call, &view, &egui::Context::default())
            .unwrap();
        let id = plan["file_plan_id"].as_str().unwrap();
        let ready = wait(&mut files, &mut view, id);
        assert_eq!(ready["status"], "ready", "{ready}");
        let path = PathBuf::from(ready["path"].as_str().unwrap());
        let sidecar = PathBuf::from(ready["output"]["sidecar"].as_str().unwrap());
        assert!(!path.exists());
        assert!(!sidecar.exists());
        assert_eq!(ready["output"]["size"], json!([1, 1]));
        // Save-as, even at the same document revision, invalidates the import target.
        view.editor
            .adopt_prepared_origin(Some(root.join("different.map")), None, true);
        assert!(files.apply(&application(&plan), &mut view).is_err());
        assert!(!path.exists());
        view.editor
            .adopt_prepared_origin(Some(map.clone()), None, false);
        let apply = application(&plan);
        files.apply(&apply, &mut view).unwrap();
        let complete = wait(&mut files, &mut view, id);
        assert_eq!(complete["status"], "complete", "{complete}");
        let published = std::fs::read(&path).unwrap();
        assert_eq!(
            vera20k_core::assets::pcx_file::PcxFile::from_bytes(&published)
                .unwrap()
                .to_rgba(None),
            [1, 2, 3, 255]
        );
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert_eq!(
            (
                view.editor.document().unwrap().id,
                view.editor.document().unwrap().edit_revision(),
                view.editor.document().unwrap().history_token(false),
                view.editor.dirty()
            ),
            history
        );
        assert!(ra2_map_io::editor_io::same_destination(
            view.editor.target().unwrap(),
            &map
        ));
        assert!(sidecar.exists());
        assert_eq!(complete["output"]["resource_refresh_required"], true);
        let restarted = Files::new(root.join("operations"));
        let recovered = restarted
            .receipt(
                &apply.client,
                apply.arguments["request_id"].as_str().unwrap(),
                Some(&apply),
            )
            .unwrap();
        assert_eq!(recovered["status"], "complete");
        assert_eq!(recovered["output"], complete["output"]);
        assert_eq!(files.apply(&apply, &mut view).unwrap(), complete);
        assert_eq!(std::fs::read(path).unwrap(), published);
        drop(restarted);
        drop(files);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    fn wait(files: &mut Files, view: &mut MapView, id: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(20);
        while Instant::now() < deadline {
            files.poll(view, &egui::Context::default());
            let state = files.status("files-test", id).unwrap();
            if !matches!(state["status"].as_str(), Some("preparing" | "saving")) {
                return state;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("File operation timed out");
    }
    #[test]
    fn normalized_save_path_preserves_the_loaded_target_fingerprint() {
        let (mut view, root, _fixture) = fixture_view();
        let mut files = Files::new(root.join("operations"));
        let path = root.join("current.yrm");
        let plan = prepare(&mut files, &view, &path);
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        files.apply(&application(&plan), &mut view).unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "complete");
        std::fs::write(&path, b"external version").unwrap();
        let spelling = root.join(".").join("current.yrm");
        let call = Call {
            client: "files-test".into(),
            tool: "file_prepare".into(),
            arguments: json!({"context_id":"router-checked","request_id":"normalized-path","operation":{"op":"save_map","path":spelling,"overwrite":"if_unchanged"}}),
        };
        let plan = files
            .prepare(&call, &view, &egui::Context::default())
            .unwrap();
        assert_eq!(
            wait(
                &mut files,
                &mut view,
                plan["file_plan_id"].as_str().unwrap()
            )["status"],
            "failed"
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"external version");
        drop(files);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn archive_original_export_allows_same_name_disk_file_and_preserves_target_guards() {
        use std::io::Write;
        struct Destination(PathBuf);
        impl Drop for Destination {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let (mut view, root, _fixture) = fixture_view();
        let name = format!("archive-export-{}.map", identity("destination"));
        let path = std::env::current_dir().unwrap().join(&name);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap()
            .write_all(b"independent disk map")
            .unwrap();
        let _destination = Destination(path.clone());
        let scene = view.scene.as_mut().unwrap();
        scene.source.name = name.clone();
        scene.source.input = Some(MapInput::Archive { name: name.clone() });
        let original = scene.source.bytes().to_vec();
        view.editor.attach(scene);
        let document = view.editor.document_mut_for_test().unwrap();
        document
            .set_ini("Basic", "Author", Some(b"Unsaved author".to_vec()))
            .unwrap();
        document.commit("manual");
        let before = document.snapshot().bytes().unwrap();
        let identity = (
            document.id,
            document.edit_revision(),
            document.history_token(false),
        );
        let mut files = Files::new(root.join("operations"));
        let call = Call {
            client: "files-test".into(),
            tool: "file_prepare".into(),
            arguments: json!({"context_id":"router-checked","request_id":"archive-original","operation":{"op":"export_loaded_original","path":path,"overwrite":"if_unchanged"}}),
        };
        let plan = files
            .prepare(&call, &view, &egui::Context::default())
            .unwrap();
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        files.apply(&application(&plan), &mut view).unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "complete");
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let document = view.editor.document().unwrap();
        assert_eq!(document.snapshot().bytes().unwrap(), before);
        assert_eq!(
            (
                document.id,
                document.edit_revision(),
                document.history_token(false)
            ),
            identity
        );
        assert!(view.editor.dirty());
        assert!(view.editor.target().is_none());
        assert_eq!(
            view.editor.source_input(),
            Some(&MapInput::Archive { name })
        );

        // Save As retains the archive source but protects its actual disk target.
        let target = root.join("saved-copy.map");
        let (document_id, state) = (document.id, document.state_id);
        std::fs::write(&target, &before).unwrap();
        view.editor.complete_save(
            document_id,
            state,
            target.clone(),
            Ok(Saved {
                stamp: ra2_map_io::editor_io::Stamp::bytes(&before),
                warning: None,
            }),
        );
        let mut protected = call.clone();
        protected.arguments["request_id"] = json!("protect-saved-target");
        protected.arguments["operation"]["path"] = json!(target);
        assert!(
            files
                .prepare(&protected, &view, &egui::Context::default())
                .is_err()
        );

        // A target selected after preparation is checked again during apply.
        let late_target = root.join("late-target.map");
        protected.arguments["request_id"] = json!("prepare-before-target-change");
        protected.arguments["operation"]["path"] = json!(late_target);
        let plan = files
            .prepare(&protected, &view, &egui::Context::default())
            .unwrap();
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        view.editor
            .adopt_prepared_origin(Some(late_target.clone()), None, false);
        assert!(files.apply(&application(&plan), &mut view).is_err());
        assert!(!late_target.exists());
    }
    #[test]
    fn original_export_preserves_unsaved_state_and_cannot_replace_the_source() {
        let (mut view, root, _fixture) = fixture_view();
        let mut files = Files::new(root.join("operations"));
        let original = view.scene.as_ref().unwrap().source.bytes().to_vec();
        let source = root.join("source.map");
        std::fs::write(&source, &original).unwrap();
        view.scene.as_mut().unwrap().source.name = source.display().to_string();
        view.editor.retain_loaded_source(
            source.display().to_string(),
            original.clone().into(),
            Some(MapInput::Disk {
                path: source.clone(),
            }),
        );
        let document = view.editor.document_mut_for_test().unwrap();
        document
            .set_ini("Basic", "Author", Some(b"Unsaved export author".to_vec()))
            .unwrap();
        document.commit("manual");
        let before = document.snapshot().bytes().unwrap();
        let identity = (
            document.id,
            document.edit_revision(),
            document.history_token(false),
        );
        let target = view.editor.target().cloned();
        let dirty = view.editor.dirty();
        let saved = view.editor.saved;
        let name = view.name.clone();
        // A background refresh replaces rendering source bytes with the edited snapshot.
        view.scene.as_mut().unwrap().source = ra2_map_document::source::SourceMap::parse(
            source.display().to_string(),
            "refreshed".into(),
            before.clone(),
        )
        .unwrap()
        .0;
        let path = root.join("copy.map");
        let call = Call {
            client: "files-test".into(),
            tool: "file_prepare".into(),
            arguments: json!({"context_id":"router-checked","request_id":"export-original","operation":{"op":"export_loaded_original","path":path,"overwrite":"deny"}}),
        };
        let plan = files
            .prepare(&call, &view, &egui::Context::default())
            .unwrap();
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(
            wait(&mut files, &mut view, id)["output"]["source"],
            "loaded_original"
        );
        assert!(!path.exists());
        let apply = application(&plan);
        files.apply(&apply, &mut view).unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "complete");
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let document = view.editor.document().unwrap();
        assert_eq!(document.snapshot().bytes().unwrap(), before);
        assert_eq!(
            (
                document.id,
                document.edit_revision(),
                document.history_token(false)
            ),
            identity
        );
        assert_eq!(view.editor.target().cloned(), target);
        assert_eq!(view.editor.dirty(), dirty);
        assert_eq!(view.editor.saved, saved);
        assert_eq!(view.name, name);
        assert!(!view.editor.saving);
        // Moving the save target cannot make the originally loaded disk source writable.
        let saved_target = root.join("saved-target.map");
        view.editor
            .adopt_prepared_origin(Some(saved_target.clone()), None, dirty);
        let mut protected = call.clone();
        protected.arguments["operation"]["path"] = json!(source);
        assert!(
            files
                .prepare(&protected, &view, &egui::Context::default())
                .is_err()
        );
        let restarted = Files::new(root.join("operations"));
        let receipt = restarted
            .receipt(
                &apply.client,
                apply.arguments["request_id"].as_str().unwrap(),
                Some(&apply),
            )
            .unwrap();
        assert_eq!(receipt["status"], "complete");
        assert_eq!(receipt["output"]["operation"], "export_loaded_original");
        assert!(!ra2_map_assets::map_resources::MapResources::sidecar(&path).exists());
        let redirected = root.join("later-save-target.map");
        let mut redirect_call = call.clone();
        redirect_call.arguments["request_id"] = json!("export-before-save-as");
        redirect_call.arguments["operation"]["path"] = json!(redirected);
        let redirected_plan = files
            .prepare(&redirect_call, &view, &egui::Context::default())
            .unwrap();
        assert_eq!(
            wait(
                &mut files,
                &mut view,
                redirected_plan["file_plan_id"].as_str().unwrap()
            )["status"],
            "ready"
        );
        view.editor
            .adopt_prepared_origin(Some(redirected.clone()), None, true);
        assert!(
            files
                .apply(&application(&redirected_plan), &mut view)
                .is_err()
        );
        assert!(!redirected.exists());
        assert!(!view.editor.saving);
        drop(restarted);
        drop(files);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn exact_save_is_prepared_without_writes_preserves_new_edits_and_survives_restart() {
        let (mut view, root, _fixture) = fixture_view();
        let receipts = root.join("operations");
        let mut files = Files::new(receipts.clone());
        let path = root.join("saved.yrm");
        let plan = prepare(&mut files, &view, &path);
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        assert!(!path.exists());
        let exact = files
            .plans
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .prepared
            .as_ref()
            .unwrap()
            .bytes()
            .to_vec();
        let call = application(&plan);
        assert_eq!(files.apply(&call, &mut view).unwrap()["status"], "saving");
        assert!(files.release(&Call {client:call.client.clone(),tool:"editor_job".into(),arguments:json!({"op":"cancel","reference":call.arguments["request_id"],"request_id":"cannot-cancel-saving"})}).is_err());
        assert_eq!(
            files
                .status(&call.client, call.arguments["request_id"].as_str().unwrap())
                .unwrap()["status"],
            "saving"
        );
        let doc = view.editor.document_mut_for_test().unwrap();
        doc.set_ini("Basic", "Author", Some(b"Later manual edit".to_vec()))
            .unwrap();
        doc.commit("manual");
        assert_eq!(wait(&mut files, &mut view, id)["status"], "complete");
        assert_eq!(std::fs::read(&path).unwrap(), exact);
        assert!(view.editor.dirty());
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Author"),
            "Later manual edit"
        );
        assert!(!view.editor.saving);
        assert!(view.editor.target().is_some());
        let restarted = Files::new(receipts);
        let receipt = restarted
            .receipt(
                &call.client,
                call.arguments["request_id"].as_str().unwrap(),
                Some(&call),
            )
            .unwrap();
        assert_eq!(receipt["status"], "complete");
        assert_eq!(receipt["applied"], true);
        let mut conflict = call.clone();
        conflict.arguments["generation"] = json!(2);
        assert_eq!(
            restarted
                .receipt(
                    &call.client,
                    call.arguments["request_id"].as_str().unwrap(),
                    Some(&conflict)
                )
                .unwrap()["error"]["code"],
            "request_id_conflict"
        );
        drop(restarted);
        drop(files);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn changed_target_and_stale_source_never_overwrite_and_released_plans_do_not_block() {
        let (mut view, root, _fixture) = fixture_view();
        let mut files = Files::new(root.join("operations"));
        let path = root.join("target.yrm");
        let plan = prepare(&mut files, &view, &path);
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        std::fs::write(&path, b"external contents").unwrap();
        files.apply(&application(&plan), &mut view).unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "failed");
        assert_eq!(std::fs::read(&path).unwrap(), b"external contents");
        assert!(!view.editor.saving);
        let path2 = root.join("second.yrm");
        let plan = prepare(&mut files, &view, &path2);
        let id = plan["file_plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut files, &mut view, id)["status"], "ready");
        let doc = view.editor.document_mut_for_test().unwrap();
        doc.set_ini("Basic", "Author", Some(b"new version".to_vec()))
            .unwrap();
        doc.commit("manual");
        assert!(files.apply(&application(&plan), &mut view).is_err());
        assert!(!path2.exists());
        let release = Call {
            client: "files-test".into(),
            tool: "editor_job".into(),
            arguments: json!({"op":"release","reference":id,"request_id":"release"}),
        };
        assert_eq!(files.release(&release).unwrap()["status"], "discarded");
        let plan = prepare(&mut files, &view, &path2);
        let id = plan["file_plan_id"].as_str().unwrap();
        let cancel = Call {
            client: "files-test".into(),
            tool: "editor_job".into(),
            arguments: json!({"op":"cancel","reference":id,"request_id":"cancel"}),
        };
        assert_eq!(files.release(&cancel).unwrap()["status"], "discarded");
        // Completion from the worker cannot resurrect a cancelled output.
        let deadline = Instant::now() + Duration::from_secs(20);
        while files.plans.iter().find(|p| p.id == id).unwrap().status == "discarded"
            && Instant::now() < deadline
        {
            if !files.poll(&mut view, &egui::Context::default()).is_empty() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            files.status("files-test", id).unwrap()["status"],
            "discarded"
        );
        assert!(
            files
                .plans
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .prepared
                .is_none()
        );
        drop(files);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
}
enum Done {
    Prepared {
        id: String,
        result: Result<Box<PreparedFile>>,
    },
    Applied {
        id: String,
        document: u64,
        state: u64,
        save: bool,
        path: PathBuf,
        result: Result<Saved>,
    },
}
struct Plan {
    id: String,
    request: Call,
    application: Option<Call>,
    document: u64,
    revision: u64,
    path: PathBuf,
    status: &'static str,
    error: Option<String>,
    prepared: Option<PreparedFile>,
    output_bytes: Option<usize>,
    warning: Option<String>,
    details: Value,
    origin: Option<(String, Arc<[u8]>)>,
    import_baseline: Option<(PathBuf, String)>,
    hd_baseline: Option<(Option<PathBuf>, String)>,
    receipt: Option<Value>,
}
#[derive(Default)]
pub(super) struct Files {
    worker: Option<(mpsc::SyncSender<Work>, mpsc::Receiver<Done>)>,
    plans: VecDeque<Plan>,
    journal: Option<ra2_map_mcp::journal::Journal>,
    completed: Vec<(Call, Value)>,
}
impl Files {
    pub(super) fn journal(&self) -> Option<ra2_map_mcp::journal::Journal> {
        self.journal.clone()
    }
    pub fn new(root: PathBuf) -> Self {
        Self {
            journal: Some(ra2_map_mcp::journal::Journal::new(root)),
            ..Default::default()
        }
    }
    pub fn receipt(&self, client: &str, reference: &str, call: Option<&Call>) -> Option<Value> {
        self.journal
            .as_ref()
            .and_then(|journal| match journal.lookup(client, reference, call) {
                Ok(value) => value,
                Err(error) => Some(failure(
                    "receipt_unavailable",
                    format!("{error:#}; inspect the target before retrying"),
                )),
            })
    }
    pub fn status(&self, client: &str, reference: &str) -> Option<Value> {
        self.plans
            .iter()
            // A request ID is stable across all phases of this one file plan.
            .find(|p| {
                p.request.client == client
                    && (p.id == reference
                        || p.request.arguments["request_id"] == reference
                        || p.application
                            .as_ref()
                            .is_some_and(|call| call.arguments["request_id"] == reference))
            })
            .map(Self::describe)
    }
    pub fn release(&mut self, call: &Call) -> Result<Value> {
        let reference = call.arguments["reference"].as_str().unwrap();
        let plan = self
            .plans
            .iter_mut()
            .find(|p| {
                p.request.client == call.client
                    && (p.id == reference
                        || p.request.arguments["request_id"] == reference
                        || p.application
                            .as_ref()
                            .is_some_and(|call| call.arguments["request_id"] == reference))
            })
            .context("Unknown file plan or operation")?;
        ensure!(
            plan.status != "saving",
            "File publication has already started; query its receipt until complete"
        );
        if plan.status != "complete" {
            plan.status = "discarded";
            let result = Self::describe(plan);
            self.completed.push((plan.request.clone(), result));
        }
        plan.prepared = None;
        let result = Self::describe(plan);
        Ok(result)
    }
    fn start(&mut self, ctx: &egui::Context) -> Result<()> {
        if self.worker.is_some() {
            return Ok(());
        }
        let (send, receive) = mpsc::sync_channel::<Work>(2);
        let (done, results) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("agent-files".into())
            .spawn(move || {
                let mut publisher = ra2_map_io::publication::Publisher::default();
                while let Ok(work) = receive.recv() {
                    let result = match work {
                        Work::HdPreview {id,snapshot,directory,source,engine,root,path,overwrite} => Done::Prepared {
                            id, result:ra2_map_io::prepared_hd_preview::prepare(snapshot,directory,source,engine,root,path,overwrite).map(|(file,details)|PreparedFile::HdPreview(file,details)).map(Box::new),
                        },
                        Work::ImportImage { id, source, map, reserved } => Done::Prepared {
                            id, result: PreparedImageImport::prepare(&source,&map,&reserved).map(PreparedFile::Image).map(Box::new),
                        },
                        Work::Export {id, bytes, kind, path, overwrite} => Done::Prepared {
                            id, result: PreparedExport::prepare(&bytes, kind, path, overwrite).map(PreparedFile::Export).map(Box::new),
                        },
                        Work::Prepare {
                            id,
                            snapshot,
                            directory,
                            source,
                            path,
                            expected,
                            overwrite,
                        } => Done::Prepared {
                            id,
                            result: PreparedSave::prepare(
                                &mut publisher,
                                snapshot,
                                Some(directory),
                                source,
                                path,
                                expected,
                                overwrite,
                            ).map(PreparedFile::Save).map(Box::new),
                        },
                        Work::Apply { id, prepared, call, journal } => {
                            let (document,state,path,save) = match prepared.as_ref() {
                                PreparedFile::Save(p) => (p.document,p.state,p.path.clone(),true),
                                PreparedFile::Export(p) => (0,0,p.path.clone(),false),
                                PreparedFile::Image(p) => (0,0,p.path.clone(),false),
                                PreparedFile::HdPreview(p,_) => (0,0,p.path.clone(),false),
                            };
                            let details=prepared.details();
                            let mut result=journal.record(&call,json!({"status":"committing","file_plan_id":id,"path":path,"output_stamp":ra2_map_io::editor_io::Stamp::bytes(prepared.bytes()),"output":details}))
                                .and_then(|_|match *prepared {
                                        PreparedFile::Save(p)=>p.apply(&mut publisher),
                                    PreparedFile::Export(p)=>p.apply(),
                                    PreparedFile::HdPreview(p,_)=>p.apply(),
                                    PreparedFile::Image(p)=> {
                                        let stamp=ra2_map_io::editor_io::Stamp::bytes(&p.bytes);
                                        p.apply().map(|image|Saved { stamp, warning:image.partial_alpha.then(||"Partial PNG alpha was converted to binary PCX transparency".into()) })
                                    }
                                });
                            let receipt=match &result {
                                Ok(saved)=>json!({"file_plan_id":id,"generation":1,"status":"complete","applied":true,"path":path,"document_id":save.then(||document.to_string()),"warning":saved.warning,"output":details}),
                                Err(error)=>json!({"file_plan_id":id,"generation":1,"status":"failed","applied":false,"path":path,"error_detail":format!("{error:#}"),"output":details}),
                            };
                            if let Err(error)=journal.record(&call,receipt) && let Ok(saved)=&mut result {
                                let warning=format!("File saved; durable receipt update failed: {error:#}");
                                saved.warning=Some(saved.warning.take().map_or(warning.clone(),|prior|format!("{prior}; {warning}")));
                            }
                            Done::Applied {
                                id,
                                document,
                                state,
                                save,
                                path,
                                result,
                            }
                        }
                    };
                    if done.send(result).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            })?;
        self.worker = Some((send, results));
        Ok(())
    }
    fn describe(plan: &Plan) -> Value {
        if let Some(receipt) = &plan.receipt {
            return receipt.clone();
        }
        let value = json!({"file_plan_id":plan.id,"generation":1,"status":plan.status,"applied":plan.status=="complete","path":plan.path,"document_id":(plan.document!=0).then(||plan.document.to_string()),"document_revision":(plan.document!=0).then(||plan.revision.to_string()),"output_bytes":plan.output_bytes,"error_detail":plan.error.as_ref().map(|error|error.chars().take(512).collect::<String>()),"warning":plan.warning,"output":plan.details});
        value
    }
    pub fn prepare(&mut self, call: &Call, view: &MapView, ctx: &egui::Context) -> Result<Value> {
        let request: FilePrepare = serde_json::from_value(call.arguments.clone())?;
        let document = view.editor.document();
        ensure!(
            self.plans
                .iter()
                .filter(|p| matches!(p.status, "preparing" | "ready" | "saving"))
                .count()
                < 2,
            "Two file plans are retained; apply one before preparing more"
        );
        let mut hd_engine = None;
        let (path, overwrite, export, image) = match request.operation {
            FileOperation::ExportHdPreview {
                path,
                overwrite,
                engine,
            } => {
                ensure!(
                    !view.editing_blocked()
                        && !view.editor.gesture_active()
                        && !view.editor.object_properties_dirty(),
                    "Finish active edits before HD export"
                );
                let engine = PathBuf::from(engine);
                ensure!(
                    engine.is_absolute(),
                    "HD engine must be an absolute executable path"
                );
                hd_engine = Some(engine);
                (path, overwrite, None, None)
            }
            FileOperation::ImportUiPng { source } => {
                let source = PathBuf::from(source);
                ensure!(source.is_absolute(), "PNG source must be an absolute path");
                let map = view
                    .editor
                    .target()
                    .context("Save the current map before importing PNG")?
                    .clone();
                ensure!(
                    map.is_absolute() && map.is_file(),
                    "Save the current map before importing PNG"
                );
                (
                    map.display().to_string(),
                    Overwrite::Deny,
                    None,
                    Some(source),
                )
            }
            FileOperation::SaveMap { path, overwrite } => (path, overwrite, None, None),
            FileOperation::ExportLoadedOriginal { path, overwrite } => {
                (path, overwrite, Some(ExportKind::LoadedOriginal), None)
            }
            FileOperation::ExportPreviewPack { path, overwrite } => {
                (path, overwrite, Some(ExportKind::PreviewPack), None)
            }
        };
        ensure!(
            export.is_some() || document.is_some(),
            "Save requires an editable map"
        );
        let origin = if export.is_some() {
            let (name, bytes) = view
                .editor
                .loaded_source()
                .context("Open a map with a retained source first")?;
            Some((name.to_string(), bytes))
        } else {
            None
        };
        let path = PathBuf::from(path);
        ensure!(
            path.is_absolute(),
            "Save destination must be an absolute path"
        );
        let parent = path
            .parent()
            .context("Save path has no parent")?
            .canonicalize()?;
        ensure!(parent.is_dir(), "Save destination directory does not exist");
        let path = parent.join(path.file_name().context("Save path has no file name")?);
        if export.is_some() || hd_engine.is_some() {
            ensure!(
                !view
                    .editor
                    .target()
                    .is_some_and(|p| ra2_map_io::editor_io::same_destination(p, &path)),
                "Export cannot overwrite the current map target"
            );
            ensure!(
                !is_loaded_disk_source(view, &path),
                "Export cannot overwrite the loaded source"
            );
        }
        self.start(ctx)?;
        let id = identity("file-plan");
        let plan = Plan {
            id: id.clone(),
            request: call.clone(),
            application: None,
            document: document.map_or(0, |d| d.id),
            revision: document.map_or(0, |d| d.edit_revision()),
            path: path.clone(),
            status: "preparing",
            error: None,
            prepared: None,
            output_bytes: None,
            warning: None,
            details: json!({"operation":if hd_engine.is_some(){"export_hd_preview"}else if image.is_some(){"import_ui_png"}else{export.map_or("save_map", ExportKind::name)},"source":if export.is_some(){"loaded_original"}else{"current_unsaved_document"}}),
            origin,
            import_baseline: image.as_ref().map(|_| {
                (
                    view.editor.target().unwrap().clone(),
                    view.scene.as_ref().unwrap().revision.id(),
                )
            }),
            hd_baseline: hd_engine.as_ref().map(|_| {
                (
                    view.editor.target().cloned(),
                    view.scene.as_ref().unwrap().revision.id(),
                )
            }),
            receipt: None,
        };
        let work = if let Some(engine) = hd_engine {
            ensure!(
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("png")),
                "HD export requires a PNG destination"
            );
            Work::HdPreview {
                id,
                snapshot: document.unwrap().snapshot(),
                directory: view.directory.clone(),
                source: view.editor.target().cloned(),
                engine,
                root: std::env::temp_dir().join("ra2-map-editor-agent-hd"),
                path,
                overwrite: matches!(overwrite, Overwrite::IfUnchanged),
            }
        } else if let Some(source) = image {
            let scene = view.scene.as_ref().context("Open a map first")?;
            Work::ImportImage {
                id,
                source,
                map: path,
                reserved: scene
                    .mission_resources
                    .choices
                    .get("UiArt")
                    .into_iter()
                    .flatten()
                    .map(|(name, _)| name.clone())
                    .collect(),
            }
        } else if let Some(kind) = export {
            Work::Export {
                id,
                bytes: view
                    .editor
                    .loaded_source()
                    .context("No retained loaded source")?
                    .1,
                kind,
                path,
                overwrite: matches!(overwrite, Overwrite::IfUnchanged),
            }
        } else {
            Work::Prepare {
                id,
                snapshot: document.unwrap().snapshot(),
                directory: view.directory.clone(),
                source: view.editor.target().cloned(),
                expected: view.editor.save_expectation(&path),
                path,
                overwrite: matches!(overwrite, Overwrite::IfUnchanged),
            }
        };
        self.worker
            .as_ref()
            .unwrap()
            .0
            .try_send(work)
            .map_err(|_| anyhow::anyhow!("File worker busy; retry shortly"))?;
        let result = Self::describe(&plan);
        if self.plans.len() >= 24
            && let Some(index) = self
                .plans
                .iter()
                .position(|p| !matches!(p.status, "preparing" | "ready" | "saving"))
        {
            self.plans.remove(index);
        }
        self.plans.push_back(plan);
        Ok(result)
    }
    pub fn apply(&mut self, call: &Call, view: &mut MapView) -> Result<Value> {
        let request: FileApply = serde_json::from_value(call.arguments.clone())?;
        ensure!(request.generation == 1, "File plan generation mismatch");
        let plan = self
            .plans
            .iter_mut()
            .find(|p| p.id == request.file_plan_id && p.request.client == call.client)
            .context("File plan expired or belongs to another client")?;
        if plan.status == "complete" {
            return Ok(Self::describe(plan));
        }
        ensure!(
            plan.status == "ready",
            "File plan is not ready; query editor_job first"
        );
        ensure!(
            view.editor.document().map(|d| (d.id, d.edit_revision()))
                == (plan.document != 0).then_some((plan.document, plan.revision)),
            "Document changed after file preparation; prepare a fresh file plan"
        );
        if let Some((name, bytes)) = &plan.origin {
            ensure!(
                view.editor
                    .loaded_source()
                    .is_some_and(|(current, data)| current == name && Arc::ptr_eq(&data, bytes)),
                "Loaded source changed after export preparation"
            );
        }
        if let Some((map, resources)) = &plan.import_baseline {
            ensure!(
                view.editor
                    .target()
                    .is_some_and(|current| ra2_map_io::editor_io::same_destination(current, map))
                    && view
                        .scene
                        .as_ref()
                        .is_some_and(|scene| scene.revision.id() == *resources),
                "Map target or resources changed after image preparation"
            );
        }
        if let Some((target, resources)) = &plan.hd_baseline {
            ensure!(
                view.editor.target() == target.as_ref()
                    && view
                        .scene
                        .as_ref()
                        .is_some_and(|s| s.revision.id() == *resources),
                "Map target or resources changed after HD preparation"
            );
        }
        if plan.details["operation"] != "save_map" && plan.import_baseline.is_none() {
            ensure!(
                !view
                    .editor
                    .target()
                    .is_some_and(|p| ra2_map_io::editor_io::same_destination(p, &plan.path))
                    && !is_loaded_disk_source(view, &plan.path),
                "Export destination became the current map target or loaded source; prepare another destination"
            );
        }
        ensure!(
            (!view.editor.saving
                && !view.loading
                && !view.editor.gesture_active()
                && !view.editing_blocked()
                && view.editor.check_property_draft()),
            "Finish the active edit, loading, saving or dialog first"
        );
        let journal = self
            .journal
            .clone()
            .context("Durable receipt store is unavailable")?;
        let prepared = plan
            .prepared
            .take()
            .context("Prepared file is unavailable")?;
        if let Err(error) = self.worker.as_ref().unwrap().0.try_send(Work::Apply {
            id: plan.id.clone(),
            prepared: Box::new(prepared),
            call: call.clone(),
            journal,
        }) {
            let (mpsc::TrySendError::Full(Work::Apply { prepared, .. })
            | mpsc::TrySendError::Disconnected(Work::Apply { prepared, .. })) = error
            else {
                unreachable!()
            };
            plan.prepared = Some(*prepared);
            anyhow::bail!("File worker busy; retry shortly");
        }
        plan.application = Some(call.clone());
        plan.status = "saving";
        view.editor.saving = true;
        if plan.details["operation"] == "save_map" {
            view.editor.saved = false;
        }
        Ok(Self::describe(plan))
    }
    pub fn poll(&mut self, view: &mut MapView, ctx: &egui::Context) -> Vec<(Call, Value)> {
        let mut completed = std::mem::take(&mut self.completed);
        while let Some(done) = self
            .worker
            .as_ref()
            .and_then(|(_, receive)| receive.try_recv().ok())
        {
            match done {
                Done::Prepared { id, result } => {
                    if let Some(plan) = self.plans.iter_mut().find(|p| p.id == id) {
                        if matches!(plan.status, "discarded" | "released") {
                            completed.push((plan.request.clone(), Self::describe(plan)));
                            continue;
                        }
                        match result {
                            Ok(prepared) => {
                                if let PreparedFile::Image(image) = prepared.as_ref() {
                                    plan.path = image.path.clone();
                                }
                                plan.status = "ready";
                                plan.output_bytes = Some(prepared.bytes().len());
                                plan.details = prepared.details();
                                if plan.status == "ready" {
                                    plan.prepared = Some(*prepared);
                                }
                            }
                            Err(error) => {
                                plan.status = "failed";
                                plan.error = Some(format!("{error:#}"));
                            }
                        }
                        completed.push((plan.request.clone(), Self::describe(plan)));
                    }
                }
                Done::Applied {
                    id,
                    document,
                    state,
                    save,
                    path,
                    result,
                } => {
                    if let Some(plan) = self.plans.iter_mut().find(|p| p.id == id) {
                        match &result {
                            Ok(saved) => {
                                plan.status = "complete";
                                plan.warning = saved.warning.clone();
                            }
                            Err(error) => {
                                plan.status = "failed";
                                plan.error = Some(format!("{error:#}"));
                            }
                        }
                        if save {
                            view.editor.complete_save(document, state, path, result);
                            if let Some(path) = view.editor.target() {
                                view.name = path.display().to_string();
                            }
                        } else {
                            view.editor.saving = false;
                        }
                        completed.push((
                            plan.application.as_ref().unwrap().clone(),
                            Self::describe(plan),
                        ));
                    }
                }
            }
        }
        if self
            .plans
            .iter()
            .any(|p| matches!(p.status, "preparing" | "saving"))
        {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
        completed
    }
}
