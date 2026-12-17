//! One bounded worker owns library scans, client baselines and durable file effects.
use super::*;
use anyhow::Context as _;
use ra2_map_document::{document::MapDocument, mission::portable::Package};
use ra2_map_io::mission_library::{Scan, Store};
use ra2_map_mcp::contracts::{
    MissionLibraryEdit, MissionLibraryOperation as Op, MissionLibraryState,
};
use std::collections::VecDeque;

struct Context {
    id: String,
    client: String,
    digest: String,
}
enum Request {
    Read(MissionLibraryState),
    Edit(MissionLibraryEdit, Option<Box<MapDocument>>),
    Resolve,
}
struct Work {
    pending: Pending,
    request: Request,
}
struct Done {
    pending: Pending,
    result: Value,
    resolving: bool,
}
#[derive(Default)]
pub(super) struct Library {
    worker: Option<(mpsc::SyncSender<Work>, mpsc::Receiver<Done>)>,
    busy: bool,
    ready: Option<(Pending, Call)>,
}
pub(super) fn needs_resolution(call: &Call) -> bool {
    (call.tool == "editor_query" && call.arguments["query"]["kind"] == "mission_template_preview")
        || (call.tool == "mission_edit"
            && call.arguments["operations"]
                .as_array()
                .is_some_and(|ops| ops.iter().any(|op| op["op"] == "package_import_template")))
}
fn resolve(store: &Store, call: &Call) -> Result<Call> {
    fn package(store: &Store, reference: &Value) -> Result<String> {
        let bytes = store.read_checked(
            reference["id"].as_str().context("Missing template id")?,
            reference["expected_package_sha256"]
                .as_str()
                .context("Missing template digest")?,
        )?;
        Package::from_bytes(&bytes)?;
        Ok(base64::engine::general_purpose::STANDARD.encode(bytes))
    }
    let mut resolved = call.clone();
    if call.tool == "editor_query" {
        let reference = &call.arguments["query"];
        resolved.arguments["query"] = json!({"kind":"mission_package_preview","package_base64":package(store,reference)?,"remaps":reference["remaps"]});
    } else {
        // Freeze each unique reference once even when a batch uses it multiple times.
        let mut captured = std::collections::BTreeMap::new();
        let mut resolved_bytes = serde_json::to_vec(&call.arguments)?.len();
        for op in resolved.arguments["operations"]
            .as_array_mut()
            .context("Missing operations")?
        {
            if op["op"] != "package_import_template" {
                continue;
            }
            let key = (
                op["id"].as_str().context("Missing template id")?.to_owned(),
                op["expected_package_sha256"]
                    .as_str()
                    .context("Missing template digest")?
                    .to_owned(),
            );
            if !captured.contains_key(&key) {
                captured.insert(key.clone(), package(store, op)?);
            }
            resolved_bytes = resolved_bytes.saturating_add(captured[&key].len());
            ensure!(
                resolved_bytes as u64 <= ra2_map_mcp::MAX_MESSAGE,
                "Resolved template batch exceeds message budget; use fewer operations"
            );
            *op = json!({"op":"package_import","package_base64":captured[&key],"remaps":op["remaps"]});
        }
    }
    ensure!(
        serde_json::to_vec(&resolved)?.len() as u64 <= ra2_map_mcp::MAX_MESSAGE,
        "Resolved template batch exceeds message budget; use fewer operations"
    );
    Ok(resolved)
}
fn page(scan: &Scan, query: &MissionLibraryState, context: &str) -> Result<Value> {
    ensure!(
        (1..=10).contains(&query.limit),
        "Library limit must be 1..10"
    );
    ensure!(
        query.query.chars().count() <= 256 && query.query.len() <= 1024,
        "Library query too long"
    );
    let search = query.query.to_lowercase();
    let entries: Vec<_> = scan
        .entries
        .iter()
        .filter(|e| e.name.to_lowercase().contains(&search))
        .collect();
    let offset = query.offset as usize;
    ensure!(
        offset <= entries.len(),
        "Library offset exceeds filtered count"
    );
    let mut items = Vec::new();
    let mut budget = 0;
    for entry in entries.iter().skip(offset).take(query.limit as usize) {
        let item = serde_json::to_value(entry)?;
        let cost = serde_json::to_vec(&item)?.len();
        if budget + cost > 1800 && !items.is_empty() {
            break;
        }
        budget += cost;
        items.push(item);
    }
    let next = offset + items.len();
    Ok(
        json!({"library_context_id":context,"snapshot_sha256":scan.snapshot_sha256,"items":items,
        "offset":offset,"next_offset":(next<entries.len()).then_some(next),"total":entries.len(),
        "library_total":scan.entries.len(),"invalid":scan.invalid,"complete":true,
        "effect":"read_only","edit_tool":"editor_mission_library_edit"}),
    )
}
fn capture(contexts: &mut VecDeque<Context>, client: &str, digest: &str) -> String {
    if let Some(index) = contexts
        .iter()
        .position(|c| c.client == client && c.digest == digest)
    {
        let retained = contexts.remove(index).unwrap();
        let id = retained.id.clone();
        contexts.push_back(retained);
        return id;
    }
    if contexts.len() >= 48 {
        contexts.pop_front();
    }
    let id = identity("library-context");
    contexts.push_back(Context {
        id: id.clone(),
        client: client.into(),
        digest: digest.into(),
    });
    id
}
fn execute(
    store: &Store,
    journal: &ra2_map_mcp::journal::Journal,
    contexts: &mut VecDeque<Context>,
    work: &Work,
) -> Result<Value> {
    if let Some(request) = work.pending.call.arguments["request_id"].as_str()
        && let Some(result) =
            journal.lookup(&work.pending.call.client, request, Some(&work.pending.call))?
    {
        return Ok(result);
    }
    if matches!(work.request, Request::Resolve) {
        return Ok(serde_json::to_value(resolve(store, &work.pending.call)?)?);
    }
    let scan = store.scan()?;
    match &work.request {
        Request::Resolve => unreachable!(),
        Request::Read(query) => {
            let id = capture(contexts, &work.pending.call.client, &scan.snapshot_sha256);
            page(&scan, query, &id)
        }
        Request::Edit(request, document) => {
            let baseline=contexts.iter().find(|c| c.client==work.pending.call.client && c.id==request.context_id)
                .context("Library context expired or belongs to another client; read editor_mission_library_state")?;
            ensure!(
                baseline.digest == scan.snapshot_sha256,
                "Template library changed; read editor_mission_library_state"
            );
            let call = &work.pending.call;
            let result = match &request.operation {
                Op::SaveCurrent { trigger, name, .. } => {
                    let document = document
                        .as_ref()
                        .context("No captured document for library save")?;
                    let package = Package::export(document, trigger)?.to_bytes()?;
                    let prepared = store.prepare_save(name, &package)?;
                    // The reserved ID is visible in a recovery receipt even if publication is interrupted.
                    journal.record(call,json!({"status":"committing","operation":"save_current","entry":prepared.entry}))?;
                    prepared.apply().map(|entry|json!({"status":"complete","applied":true,"effect":"file_only","entry":entry,"undo_policy":"no_map_history"}))
                }
                Op::Remove {
                    id,
                    expected_file_sha256,
                } => {
                    let current = store.describe(id)?;
                    ensure!(
                        current.file_sha256 == *expected_file_sha256,
                        "Template file changed; read library again"
                    );
                    journal.record(
                        call,
                        json!({"status":"committing","operation":"remove","entry":current}),
                    )?;
                    store.remove_checked(id,expected_file_sha256).map(|()|json!({"status":"complete","applied":true,"effect":"file_only","removed_id":id,"undo_policy":"no_map_history"}))
                }
            };
            let mut result = result.unwrap_or_else(|e| failure("library_failed", format!("{e:#}")));
            if let Err(error) = journal.record(call, result.clone()) {
                // Preserve the observed file result; do not encourage replay after an uncertain receipt.
                result["receipt_warning"] = json!(format!(
                    "File operation finished; receipt persistence failed: {error:#}. Inspect the recorded target before a new operation."
                ));
            }
            Ok(result)
        }
    }
}
impl Library {
    fn start(
        &mut self,
        store: Store,
        journal: ra2_map_mcp::journal::Journal,
        ctx: &egui::Context,
    ) -> Result<()> {
        if self.worker.is_some() {
            return Ok(());
        }
        let (send, receive) = mpsc::sync_channel::<Work>(1);
        let (done, results) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("agent-mission-library".into())
            .spawn(move || {
                let mut contexts = VecDeque::new();
                while let Ok(work) = receive.recv() {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        execute(&store, &journal, &mut contexts, &work)
                    }))
                    .unwrap_or_else(|_| {
                        Err(anyhow::anyhow!(
                            "Library worker panicked; inspect receipts before retrying"
                        ))
                    })
                    .unwrap_or_else(|e| failure("library_rejected", format!("{e:#}")));
                    if done
                        .send(Done {
                            resolving: matches!(work.request, Request::Resolve),
                            pending: work.pending,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                    wake.request_repaint();
                }
            })?;
        self.worker = Some((send, results));
        Ok(())
    }
    pub fn submit(
        &mut self,
        pending: Pending,
        document: Option<Box<MapDocument>>,
        root: &Path,
        journal: ra2_map_mcp::journal::Journal,
        ctx: &egui::Context,
    ) {
        let prepared = (|| -> Result<Request> {
            ensure!(
                !self.busy,
                "Library worker busy; retry after the current request completes"
            );
            self.start(
                Store {
                    root: root.join("trigger-templates"),
                },
                journal,
                ctx,
            )?;
            if pending.call.tool == "editor_mission_library_state" {
                Ok(Request::Read(serde_json::from_value(
                    pending.call.arguments.clone(),
                )?))
            } else if needs_resolution(&pending.call) {
                Ok(Request::Resolve)
            } else {
                Ok(Request::Edit(
                    serde_json::from_value(pending.call.arguments.clone())?,
                    document,
                ))
            }
        })();
        match prepared {
            Ok(request) => match self
                .worker
                .as_ref()
                .unwrap()
                .0
                .try_send(Work { pending, request })
            {
                Ok(()) => self.busy = true,
                Err(error) => {
                    let (mpsc::TrySendError::Full(work) | mpsc::TrySendError::Disconnected(work)) =
                        error;
                    let _ = work.pending.reply.send(failure(
                        "library_busy",
                        "Library worker unavailable; retry shortly",
                    ));
                }
            },
            Err(error) => {
                let _ = pending
                    .reply
                    .send(failure("library_rejected", format!("{error:#}")));
            }
        }
    }
    pub fn poll(&mut self) -> Vec<(Call, Value)> {
        let mut completed = Vec::new();
        while let Some(done) = self.worker.as_ref().and_then(|(_, r)| r.try_recv().ok()) {
            self.busy = false;
            if done.resolving && done.result.get("error").is_none() {
                match serde_json::from_value(done.result) {
                    Ok(call) => self.ready = Some((done.pending, call)),
                    Err(error) => {
                        let _ = done
                            .pending
                            .reply
                            .send(failure("library_resolution_failed", error.to_string()));
                    }
                }
                continue;
            }
            let _ = done.pending.reply.send(done.result.clone());
            if done.pending.call.arguments.get("request_id").is_some() {
                completed.push((done.pending.call, done.result));
            }
        }
        completed
    }
    pub fn take_ready(&mut self) -> Option<(Pending, Call)> {
        self.ready.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn work(
        client: &str,
        tool: &str,
        arguments: Value,
        document: Option<Box<MapDocument>>,
    ) -> Work {
        let request = match tool {
            "editor_mission_library_state" => {
                Request::Read(serde_json::from_value(arguments.clone()).unwrap())
            }
            "editor_mission_library_edit" => {
                Request::Edit(serde_json::from_value(arguments.clone()).unwrap(), document)
            }
            _ => Request::Resolve,
        };
        Work {
            pending: Pending {
                call: Call {
                    client: client.into(),
                    tool: tool.into(),
                    arguments,
                },
                reply: mpsc::sync_channel(1).0,
            },
            request,
        }
    }
    fn read(
        store: &Store,
        journal: &ra2_map_mcp::journal::Journal,
        contexts: &mut VecDeque<Context>,
        client: &str,
    ) -> Value {
        execute(
            store,
            journal,
            contexts,
            &work(client, "editor_mission_library_state", json!({}), None),
        )
        .unwrap()
    }
    #[test]
    fn complete_library_baselines_isolate_clients_reuse_reads_and_bound_actual_pages() {
        let root = tempfile::tempdir().unwrap();
        let store = Store {
            root: root.path().join("templates"),
        };
        let journal = ra2_map_mcp::journal::Journal::new(root.path().join("receipts"));
        let mut contexts = VecDeque::new();
        let empty = read(&store, &journal, &mut contexts, "a");
        assert_eq!(empty["total"], 0);
        for index in 0..11 {
            store
                .save(&format!("中文{}{:02}", "名".repeat(114), index), b"package")
                .unwrap();
        }
        std::fs::write(store.root.join("dead.json"), b"bad JSON").unwrap();
        let first = read(&store, &journal, &mut contexts, "a");
        assert_eq!(first["invalid"], 1);
        assert_eq!(first["library_total"], 11);
        for _ in 0..200 {
            assert_eq!(
                read(&store, &journal, &mut contexts, "a")["library_context_id"],
                first["library_context_id"]
            );
        }
        assert_eq!(contexts.len(), 2);
        let other = read(&store, &journal, &mut contexts, "b");
        assert_ne!(other["library_context_id"], first["library_context_id"]);
        let scan = store.scan().unwrap();
        let mut offset = 0;
        let mut count = 0;
        loop {
            let page = page(
                &scan,
                &MissionLibraryState {
                    query: String::new(),
                    offset,
                    limit: 10,
                },
                "context",
            )
            .unwrap();
            assert!(serde_json::to_vec(&page["items"]).unwrap().len() < 1850);
            assert!(serde_json::to_vec(&page).unwrap().len() < 3000);
            count += page["items"].as_array().unwrap().len();
            match page["next_offset"].as_u64() {
                Some(next) => {
                    assert!(next > offset as u64);
                    offset = next as u32;
                }
                None => break,
            }
        }
        assert_eq!(count, 11);
        let entry = &scan.entries[0];
        let args = json!({"context_id":first["library_context_id"],"request_id":"cross","operation":{"op":"remove","id":entry.id,"expected_file_sha256":entry.file_sha256}});
        assert!(
            execute(
                &store,
                &journal,
                &mut contexts,
                &work("b", "editor_mission_library_edit", args, None)
            )
            .is_err()
        );
        std::fs::write(store.root.join("dead.json"), b"different bad JSON").unwrap();
        let stale = json!({"context_id":first["library_context_id"],"request_id":"stale","operation":{"op":"remove","id":entry.id,"expected_file_sha256":entry.file_sha256}});
        assert!(
            execute(
                &store,
                &journal,
                &mut contexts,
                &work("a", "editor_mission_library_edit", stale, None)
            )
            .is_err()
        );
        assert_eq!(store.list().unwrap().0.len(), 11);
        assert!(
            page(
                &scan,
                &MissionLibraryState {
                    offset: 12,
                    ..Default::default()
                },
                "c"
            )
            .is_err()
        );
        for index in 0..60 {
            capture(&mut contexts, "a", &format!("digest{index}"));
        }
        assert_eq!(contexts.len(), 48);
    }
    #[test]
    fn save_and_remove_retain_exact_receipts_after_restart_without_map_history_effects() {
        let scene = crate::test_support::terrain_scene();
        let (mut editor, _, editor_root) = crate::test_support::editor();
        editor.attach(&scene);
        let mut trigger = String::new();
        editor
            .edit_document(&scene, "source", |doc| {
                trigger = ra2_map_document::mission::authoring::create(
                    doc,
                    ra2_map_document::mission::authoring::Template::Empty,
                )?;
                Ok(())
            })
            .unwrap();
        let document = editor.document().unwrap();
        let before = document.snapshot().bytes().unwrap();
        let history = document.history_token(false);
        let expected = Package::export(document, &trigger)
            .unwrap()
            .to_bytes()
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let store = Store {
            root: root.path().join("templates"),
        };
        let journal_root = root.path().join("receipts");
        let journal = ra2_map_mcp::journal::Journal::new(journal_root.clone());
        let mut contexts = VecDeque::new();
        let mut saves = Vec::new();
        for index in 0..2 {
            let state = read(&store, &journal, &mut contexts, "a");
            let args = json!({"context_id":state["library_context_id"],"request_id":format!("save{index}"),"operation":{"op":"save_current","document_context_id":"validated-router-context","trigger":trigger,"name":"中文模板"}});
            let request = work(
                "a",
                "editor_mission_library_edit",
                args,
                Some(Box::new(document.fork())),
            );
            let result = execute(&store, &journal, &mut contexts, &request).unwrap();
            assert_eq!(result["applied"], true);
            assert_eq!(
                store.read(result["entry"]["id"].as_str().unwrap()).unwrap(),
                expected
            );
            assert_eq!(
                execute(&store, &journal, &mut contexts, &request).unwrap(),
                result
            );
            let restarted = ra2_map_mcp::journal::Journal::new(journal_root.clone());
            assert_eq!(
                execute(&store, &restarted, &mut VecDeque::new(), &request).unwrap(),
                result
            );
            saves.push(result);
        }
        assert_ne!(saves[0]["entry"]["id"], saves[1]["entry"]["id"]);
        assert_eq!(store.list().unwrap().0.len(), 2);
        let state = read(&store, &journal, &mut contexts, "a");
        let entry = &saves[0]["entry"];
        let request = work(
            "a",
            "editor_mission_library_edit",
            json!({"context_id":state["library_context_id"],"request_id":"remove","operation":{"op":"remove","id":entry["id"],"expected_file_sha256":entry["file_sha256"]}}),
            None,
        );
        let result = execute(&store, &journal, &mut contexts, &request).unwrap();
        assert_eq!(result["applied"], true);
        let restarted = ra2_map_mcp::journal::Journal::new(journal_root);
        assert_eq!(
            execute(&store, &restarted, &mut VecDeque::new(), &request).unwrap(),
            result
        );
        assert_eq!(store.list().unwrap().0.len(), 1);
        assert_eq!(document.snapshot().bytes().unwrap(), before);
        assert_eq!(document.history_token(false), history);
        drop(editor);
        std::fs::remove_dir_all(editor_root).unwrap();
    }
    #[test]
    fn frozen_template_import_uses_original_receipt_and_exact_candidate_after_file_removed() {
        let scene = crate::test_support::terrain_scene();
        let (mut editor, _, editor_root) = crate::test_support::editor();
        editor.attach(&scene);
        let mut trigger = String::new();
        editor
            .edit_document(&scene, "source", |doc| {
                trigger = ra2_map_document::mission::authoring::create(
                    doc,
                    ra2_map_document::mission::authoring::Template::Empty,
                )?;
                Ok(())
            })
            .unwrap();
        let before = editor.document().unwrap().snapshot().bytes().unwrap();
        let bytes = Package::export(editor.document().unwrap(), &trigger)
            .unwrap()
            .to_bytes()
            .unwrap();
        let root = tempfile::tempdir().unwrap();
        let store = Store {
            root: root.path().into(),
        };
        let entry = store.save("模板", &bytes).unwrap();
        let mut agent = Agent::default();
        let context = agent.handle(
            &Call {
                client: "a".into(),
                tool: "editor_get_context".into(),
                arguments: json!({"scope":{"kind":"document"}}),
            },
            &mut editor,
            &scene,
        );
        let query = Call {
            client: "a".into(),
            tool: "editor_query".into(),
            arguments: json!({"context_id":context["context_ref"],"query":{"kind":"mission_template_preview","id":entry.id,"expected_package_sha256":entry.package_sha256,"remaps":[]},"limit":100}),
        };
        let resolved_query = resolve(&store, &query).unwrap();
        let preview = agent.handle_resolved(&query, &resolved_query, &mut editor, &scene);
        assert!(preview.get("error").is_none(), "{preview}");
        let remaps: Vec<_> = preview["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "requirement")
            .map(|r| json!({"source":r["source"],"target":r["source"]["id"]}))
            .collect();
        let original = Call {
            client: "a".into(),
            tool: "mission_edit".into(),
            arguments: json!({"context_id":context["context_ref"],"request_id":"import","mode":"preview","operations":[{"op":"package_import_template","id":entry.id,"expected_package_sha256":entry.package_sha256,"remaps":remaps}]}),
        };
        let resolved = resolve(&store, &original).unwrap();
        store.remove_checked(&entry.id, &entry.file_sha256).unwrap();
        assert!(resolve(&store, &original).is_err());
        let plan = agent.handle_resolved(&original, &resolved, &mut editor, &scene);
        assert!(plan.get("error").is_none(), "{plan}");
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let mut different = resolved.clone();
        different.arguments["operations"][0]["package_base64"] = json!("invalid");
        assert_eq!(
            agent.handle_resolved(&original, &different, &mut editor, &scene),
            plan
        );
        let apply = Call {
            client: "a".into(),
            tool: "edit_apply".into(),
            arguments: json!({"plan_id":plan["plan_id"],"generation":1,"request_id":"apply"}),
        };
        let applied = agent.handle(&apply, &mut editor, &scene);
        assert_eq!(applied["applied"], true, "{applied}");
        let after = editor.document().unwrap().snapshot().bytes().unwrap();
        assert_ne!(after, before);
        assert_eq!(agent.handle(&apply, &mut editor, &scene), applied);
        editor.history(false, &scene);
        assert_eq!(
            editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        drop(editor);
        std::fs::remove_dir_all(editor_root).unwrap();
    }
}
