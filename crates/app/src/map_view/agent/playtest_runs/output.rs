//! Read-only background access to a launch's logs and frozen directory lists.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use ra2_map_io::{playtest_output as io, playtest_runtime::Runtime};

struct Snapshot {
    id: String,
    client: String,
    launch_id: String,
    inventory: io::Inventory,
}
enum Payload {
    Log(Value),
    Inventory(io::Inventory),
}
enum Task {
    Log {
        stream: String,
        offset: u64,
        limit: u32,
        cursor: Option<io::LogCursor>,
    },
    Inventory,
}
struct Reader {
    pending: Option<Pending>,
    started: Instant,
    launch_id: String,
    offset: u32,
    limit: u32,
    receiver: mpsc::Receiver<Result<Payload>>,
}
#[derive(Default)]
pub(super) struct Reads {
    workers: Vec<Reader>,
    snapshots: VecDeque<Snapshot>,
}
fn page(snapshot: &Snapshot, offset: u32, limit: u32) -> Result<Value> {
    ensure!(
        (1..=10).contains(&limit),
        "Artifact page must contain 1..10 entries"
    );
    let total = snapshot.inventory.entries.len();
    ensure!(
        offset as usize <= total,
        "Artifact offset exceeds the snapshot"
    );
    let end = total.min(offset as usize + limit as usize);
    let items: Vec<_> = snapshot.inventory.entries[offset as usize..end]
        .iter()
        .map(|entry| {
            json!({"path":super::super::playtest::path_preview(&entry.path),"kind":entry.kind,
            "bytes":entry.bytes,"modified_unix_ms":entry.modified_unix_ms,"origin":entry.origin})
        })
        .collect();
    Ok(
        json!({"launch_id":snapshot.launch_id,"inventory_ref":snapshot.id,"inventory_sha256":snapshot.inventory.sha256,
        "captured_snapshot":true,"items":items,"offset":offset,"total":total,
        "next_offset":(end<total).then_some(end),"refresh":"Call artifacts without inventory_ref for a new snapshot"}),
    )
}
fn report(snapshot: &Snapshot, offset: u32) -> Result<Value> {
    let total = snapshot.inventory.text.chars().count();
    ensure!(
        offset as usize <= total,
        "Artifact report offset exceeds the snapshot"
    );
    let text: String = snapshot
        .inventory
        .text
        .chars()
        .skip(offset as usize)
        .take(768)
        .collect();
    let end = offset as usize + text.chars().count();
    Ok(
        json!({"launch_id":snapshot.launch_id,"inventory_ref":snapshot.id,
        "page":{"text":text,"offset":offset,"next_offset":(end<total).then_some(end),
            "total_chars":total,"sha256":snapshot.inventory.sha256}}),
    )
}
impl Reads {
    pub(super) fn check_forget(&self, launch_id: &str) -> Result<()> {
        ensure!(
            !self
                .workers
                .iter()
                .any(|worker| worker.launch_id == launch_id),
            "Wait for this launch's output readers to finish"
        );
        Ok(())
    }
    pub(super) fn forget(&mut self, launch_id: &str) {
        self.snapshots
            .retain(|snapshot| snapshot.launch_id != launch_id);
        for reader in &mut self.workers {
            if reader.launch_id == launch_id
                && let Some(pending) = reader.pending.take()
            {
                let _ = pending.reply.send(failure(
                    "playtest_output_rejected",
                    "This launch record was cleared; output files were preserved",
                ));
            }
        }
    }
    fn retained(&self, client: &str, launch: &str, id: &str) -> Result<&Snapshot> {
        self.snapshots.iter().find(|snapshot| snapshot.client == client && snapshot.launch_id == launch && snapshot.id == id)
            .context("Unknown artifact inventory or it belongs to another client/launch; request a new snapshot")
    }
    pub(super) fn request(
        &mut self,
        pending: Pending,
        request: PlaytestControl,
        runtime: Runtime,
        ctx: &egui::Context,
    ) {
        let immediate = match &request {
            PlaytestControl::Artifacts {
                launch_id,
                inventory_ref: Some(id),
                offset,
                limit,
            } => Some(
                self.retained(&pending.call.client, launch_id, id)
                    .and_then(|snapshot| page(snapshot, *offset, *limit)),
            ),
            PlaytestControl::ArtifactReport {
                launch_id,
                inventory_ref,
                offset,
            } => Some(
                self.retained(&pending.call.client, launch_id, inventory_ref)
                    .and_then(|snapshot| report(snapshot, *offset)),
            ),
            _ => None,
        };
        if let Some(result) = immediate {
            let _ =
                pending.reply.send(result.unwrap_or_else(|error| {
                    failure("playtest_output_rejected", format!("{error:#}"))
                }));
            return;
        }
        let prepare = (|| -> Result<_> {
            ensure!(
                self.workers.len() < 2,
                "Two playtest readers are still occupied; wait for a reader to finish"
            );
            Ok(match request {
                PlaytestControl::Log {
                    stream,
                    offset,
                    limit,
                    cursor,
                    ..
                } => (
                    Task::Log {
                        stream: stream.as_str().into(),
                        offset,
                        limit,
                        cursor: cursor.map(|cursor| io::LogCursor {
                            file_id: cursor.file_id,
                            length: cursor.length,
                            prefix_sha256: cursor.prefix_sha256,
                        }),
                    },
                    0,
                    0,
                ),
                PlaytestControl::Artifacts {
                    inventory_ref: None,
                    offset,
                    limit,
                    ..
                } => {
                    ensure!(offset == 0, "Start a new artifact snapshot at offset 0");
                    (Task::Inventory, offset, limit)
                }
                _ => anyhow::bail!("Unknown playtest read operation"),
            })
        })();
        let (task, offset, limit) = match prepare {
            Ok(value) => value,
            Err(error) => {
                let _ = pending
                    .reply
                    .send(failure("playtest_output_rejected", format!("{error:#}")));
                return;
            }
        };
        let (sender, receiver) = mpsc::sync_channel(1);
        let repaint = ctx.clone();
        let launch_id = runtime.launch_id.clone();
        let spawned = std::thread::Builder::new().name("playtest-read".into()).spawn(move || {
            let result = match task {
                Task::Log { stream, offset, limit, cursor } => io::read_log(&runtime.folder, &stream, offset, limit, cursor.as_ref()).map(|page|
                    Payload::Log(json!({"launch_id":runtime.launch_id,"stream":stream,"encoding":"base64",
                        "data":STANDARD.encode(&page.bytes),"byte_length":page.bytes.len(),"offset":page.offset,
                        "next_offset":page.next_offset,"file_length":page.cursor.length,"eof":page.next_offset == page.cursor.length,"cursor":page.cursor}))),
                Task::Inventory => io::inventory(&runtime.folder, &runtime.input_paths).map(Payload::Inventory),
            };
            let _ = sender.send(result);
            repaint.request_repaint();
        });
        if let Err(error) = spawned {
            let _ = pending.reply.send(failure(
                "playtest_output_rejected",
                format!("Start playtest reader: {error}"),
            ));
            return;
        }
        self.workers.push(Reader {
            pending: Some(pending),
            started: Instant::now(),
            launch_id,
            offset,
            limit,
            receiver,
        });
        ctx.request_repaint_after(Duration::from_millis(25));
    }
    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let mut index = 0;
        while index < self.workers.len() {
            let reader = &mut self.workers[index];
            if reader.started.elapsed() > Duration::from_secs(10)
                && let Some(pending) = reader.pending.take()
            {
                let _ = pending.reply.send(failure("playtest_read_timeout", "Output read exceeded 10 seconds; its thread still occupies a slot until it finishes"));
            }
            let result = match reader.receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(anyhow::anyhow!(
                    "Output reader stopped without a result"
                ))),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(result) = result {
                let reader = self.workers.remove(index);
                if let Some(pending) = reader.pending {
                    let result = result
                        .and_then(|payload| match payload {
                            Payload::Log(value) => Ok(value),
                            Payload::Inventory(inventory) => {
                                let snapshot = Snapshot {
                                    id: identity("playtest-inventory"),
                                    client: pending.call.client.clone(),
                                    launch_id: reader.launch_id,
                                    inventory,
                                };
                                let response = page(&snapshot, reader.offset, reader.limit)?;
                                if self.snapshots.len() >= 24 {
                                    self.snapshots.pop_front();
                                }
                                self.snapshots.push_back(snapshot);
                                Ok(response)
                            }
                        })
                        .unwrap_or_else(|error| {
                            failure("playtest_output_rejected", format!("{error:#}"))
                        });
                    let _ = pending.reply.send(result);
                }
            } else {
                index += 1;
            }
        }
        if !self.workers.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(25));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot() -> Snapshot {
        let entries = (0..12)
            .map(|index| io::Entry {
                path: format!("{index:02}-{}.log", "试玩目录".repeat(100)),
                kind: "file".into(),
                bytes: index,
                modified_unix_ms: None,
                origin: "runtime_output".into(),
            })
            .collect::<Vec<_>>();
        let text = serde_json::to_string(&entries).unwrap();
        Snapshot {
            id: "inventory".into(),
            client: "a".into(),
            launch_id: "launch".into(),
            inventory: io::Inventory {
                sha256: sha256_hex(text.as_bytes()),
                text,
                entries,
            },
        }
    }
    fn pending(client: &str) -> (Pending, mpsc::Receiver<Value>) {
        let (reply, receiver) = mpsc::sync_channel(1);
        (
            Pending {
                call: Call {
                    client: client.into(),
                    tool: "editor_playtest_control".into(),
                    arguments: json!({}),
                },
                reply,
            },
            receiver,
        )
    }
    #[test]
    fn inventories_are_client_and_launch_bound_and_full_report_preserves_long_unicode_paths() {
        let snapshot = snapshot();
        let mut rebuilt = String::new();
        let mut offset = 0;
        loop {
            let response = report(&snapshot, offset).unwrap();
            assert!(serde_json::to_vec(&response).unwrap().len() < 6000);
            rebuilt.push_str(response["page"]["text"].as_str().unwrap());
            if let Some(next) = response["page"]["next_offset"].as_u64() {
                offset = next as u32;
            } else {
                break;
            }
        }
        assert_eq!(rebuilt, snapshot.inventory.text);
        let first = page(&snapshot, 0, 10).unwrap();
        assert_eq!(first["next_offset"], 10);
        assert_eq!(first["items"][0]["path"]["truncated"], true);
        assert!(serde_json::to_vec(&first).unwrap().len() < 7168);
        assert_eq!(
            page(&snapshot, 10, 10).unwrap()["items"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert!(page(&snapshot, 13, 1).is_err());
        let mut reads = Reads::default();
        reads.snapshots.push_back(snapshot);
        assert!(reads.retained("a", "launch", "inventory").is_ok());
        assert!(reads.retained("b", "launch", "inventory").is_err());
        assert!(reads.retained("a", "other", "inventory").is_err());
    }
    #[test]
    fn timed_out_reader_keeps_slot_until_finished_and_discards_late_snapshot() {
        let (pending, reply) = pending("a");
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut reads = Reads::default();
        reads.workers.push(Reader {
            pending: Some(pending),
            started: Instant::now() - Duration::from_secs(11),
            launch_id: "launch".into(),
            offset: 0,
            limit: 8,
            receiver,
        });
        let ctx = egui::Context::default();
        reads.poll(&ctx);
        assert_eq!(
            reply.recv().unwrap()["error"]["code"],
            "playtest_read_timeout"
        );
        assert_eq!(reads.workers.len(), 1);
        sender
            .send(Ok(Payload::Inventory(snapshot().inventory)))
            .unwrap();
        reads.poll(&ctx);
        assert!(reads.workers.is_empty());
        assert!(reads.snapshots.is_empty());
    }
    #[test]
    fn gui_record_cleanup_discards_inflight_read_without_releasing_worker_early() {
        let (pending, reply) = pending("a");
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut reads = Reads::default();
        reads.snapshots.push_back(snapshot());
        reads.workers.push(Reader {
            pending: Some(pending),
            started: Instant::now(),
            launch_id: "launch".into(),
            offset: 0,
            limit: 2,
            receiver,
        });
        assert!(reads.check_forget("launch").is_err());
        assert!(reads.retained("a", "launch", "inventory").is_ok());
        reads.forget("launch");
        assert_eq!(
            reply.recv().unwrap()["error"]["code"],
            "playtest_output_rejected"
        );
        assert!(reads.snapshots.is_empty());
        assert_eq!(reads.workers.len(), 1);
        sender
            .send(Ok(Payload::Inventory(snapshot().inventory)))
            .unwrap();
        reads.poll(&egui::Context::default());
        assert!(reads.workers.is_empty());
        assert!(reads.snapshots.is_empty());
    }
}
