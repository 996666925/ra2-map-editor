//! Process-local batch reports. The worker never borrows the current editor.
use super::*;
use ra2_map_mcp::contracts::{EditorJob, ValidationReport, ValidationSection};
use std::{
    collections::VecDeque,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use vera20k_core::util::sha256::sha256_hex;

struct Report {
    value: Value,
    text: String,
    digest: String,
}
struct Job {
    id: String,
    client: String,
    operation: &'static str,
    status: &'static str,
    report: Option<Report>,
    error: Option<String>,
}
struct Worker {
    id: String,
    cancelled: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<Value>>,
}
enum Work {
    Snapshot(Box<ra2_map_io::batch_validation::FrozenMap>, bool, bool),
}
#[derive(Default)]
pub(super) struct Batches {
    jobs: VecDeque<Job>,
    worker: Option<Worker>,
}
impl Drop for Batches {
    fn drop(&mut self) {
        if let Some(worker) = &self.worker {
            worker.cancelled.store(true, Ordering::Release);
        }
    }
}
impl Batches {}
fn trim_strings(value: &mut Value, limit: usize) -> bool {
    match value {
        Value::String(text)
            if text.chars().count() > limit
                && !(text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())) =>
        {
            *text = text.chars().take(limit).collect();
            true
        }
        Value::Array(values) => values
            .iter_mut()
            .fold(false, |changed, value| trim_strings(value, limit) | changed),
        Value::Object(values) => values
            .values_mut()
            .fold(false, |changed, value| trim_strings(value, limit) | changed),
        _ => false,
    }
}
fn summary(job: &Job, occupied: bool) -> Value {
    let report = job.report.as_ref().map(|report| {
        let maps = report.value["maps"].as_array().unwrap();
        json!({"passed":report.value["passed"],"total_maps":maps.len(),"failed_maps":maps.iter().filter(|map|map["passed"]!=true).count(),"report_sha256":report.digest,"report_bytes":report.text.len(),"report_tool":"editor_validation_report"})
    });
    let last_error = job.error.as_ref().map(|error| json!({"message":error.chars().take(512).collect::<String>(),"truncated":error.chars().count()>512,"total_chars":error.chars().count()}));
    let mut result = ra2_map_mcp::output::value(ra2_map_mcp::output::JobSummary {
        job_id: job.id.clone(),
        operation: (job.operation).into(),
        status: ra2_map_mcp::output::JobState::internal(job.status),
        worker_occupied: occupied,
        output: json!(report),
        last_error: json!(last_error),
        retention: "current_editor_process".into(),
    });
    result["effect"] = json!("read_only");
    result["undo_policy"] = json!("no_map_history");
    result
}
impl Batches {
    pub(super) fn poll(&mut self, ctx: &egui::Context) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        let result = match worker.receiver.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(25));
                return;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                Err(anyhow::anyhow!("Batch worker stopped without a result"))
            }
        };
        let worker = self.worker.take().unwrap();
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|job| job.id == worker.id && job.status == "preparing")
        else {
            return;
        };
        match result.and_then(|value| {
            let text = serde_json::to_string(&value)?;
            ensure!(
                text.len() <= ra2_map_io::batch_validation::REPORT_LIMIT,
                "Batch report exceeds 8 MiB"
            );
            Ok(Report {
                digest: sha256_hex(text.as_bytes()),
                text,
                value,
            })
        }) {
            Ok(report) => {
                job.status = "complete";
                job.report = Some(report);
            }
            Err(error) => {
                job.status = "failed";
                job.error = Some(error.to_string());
            }
        }
    }
    pub(super) fn start_snapshot(
        &mut self,
        call: &Call,
        frozen: ra2_map_io::batch_validation::FrozenMap,
        strict: bool,
        dependencies: bool,
        ctx: &egui::Context,
    ) -> Result<Value> {
        self.spawn(
            call,
            Work::Snapshot(Box::new(frozen), strict, dependencies),
            ctx,
        )
    }
    fn spawn(&mut self, call: &Call, work: Work, ctx: &egui::Context) -> Result<Value> {
        ensure!(
            self.worker.is_none(),
            "Validation worker is still running; wait for worker_occupied=false"
        );
        let operation = "validate";
        let id = identity("map-validation");
        let cancelled = Arc::new(AtomicBool::new(false));
        let flag = cancelled.clone();
        let (sender, receiver) = mpsc::sync_channel(1);
        let context = ctx.clone();
        std::thread::Builder::new()
            .name("map-validation".into())
            .spawn(move || {
                let cancelled = || flag.load(Ordering::Acquire);
                let result = match work {
                    Work::Snapshot(frozen, strict, dependencies) => {
                        ra2_map_io::batch_validation::run_snapshot(
                            &frozen,
                            strict,
                            dependencies,
                            &cancelled,
                        )
                    }
                };
                let _ = sender.send(result);
                context.request_repaint();
            })?;
        if self.jobs.len() >= 24 {
            self.jobs.pop_front();
        }
        self.jobs.push_back(Job {
            id: id.clone(),
            client: call.client.clone(),
            operation,
            status: "preparing",
            report: None,
            error: None,
        });
        self.worker = Some(Worker {
            id,
            cancelled,
            receiver,
        });
        Ok(summary(self.jobs.back().unwrap(), true))
    }
    pub(super) fn job(&mut self, client: &str, request: EditorJob) -> Result<Value> {
        let (reference, operation) = match &request {
            EditorJob::Get { reference } => (reference, "get"),
            EditorJob::Cancel { reference, .. } => (reference, "cancel"),
            EditorJob::Release { reference, .. } => (reference, "release"),
        };
        let job = self
            .jobs
            .iter_mut()
            .find(|job| job.id == *reference && job.client == client)
            .context("Unknown batch job or it belongs to another client")?;
        if operation == "cancel" {
            ensure!(
                job.status == "preparing",
                "Only a preparing batch can be cancelled"
            );
            if let Some(worker) = self.worker.as_ref().filter(|worker| worker.id == job.id) {
                worker.cancelled.store(true, Ordering::Release);
            }
            job.status = "cancelled";
        } else if operation == "release" {
            ensure!(
                job.status != "preparing",
                "Cancel a preparing batch before releasing it"
            );
            job.status = "released";
            job.report = None;
            job.error = None;
        }
        let mut result = summary(job, self.worker.is_some());
        if operation == "cancel" {
            result["late_result_discarded"] = json!(true);
        }
        Ok(result)
    }
    pub(super) fn report(&self, client: &str, request: ValidationReport) -> Result<Value> {
        let job = self
            .jobs
            .iter()
            .find(|job| job.id == request.job_id && job.client == client)
            .context("Unknown batch job or it belongs to another client")?;
        let report = job
            .report
            .as_ref()
            .context("No retained report; query editor_job for status")?;
        let offset = request.offset as usize;
        let mut response = summary(job, self.worker.is_some());
        if matches!(request.section, ValidationSection::Json) {
            let total = report.text.chars().count();
            ensure!(offset <= total, "Report character offset is out of range");
            let text: String = report.text.chars().skip(offset).take(768).collect();
            let end = offset + text.chars().count();
            response["page"] = json!({"section":"json","offset":offset,"total":total,"text":text,"next_offset":(end < total).then_some(end),"report_sha256":report.digest});
            return Ok(response);
        }
        let maps = report.value["maps"].as_array().unwrap();
        let summaries: Option<Vec<Value>> = matches!(request.section, ValidationSection::Maps).then(||maps.iter().enumerate().map(|(index,map)|json!({"map_index":index,"input":map["input"],"input_source":map["input_source"],"source":map["source"],"origin":map["origin"],"passed":map["passed"],"source_sha256":map["source_sha256"],"byte_length":map["byte_length"],"resource_config_sha256":map["resource_config_sha256"],"resource_revision":map["resource_revision"],"issue_count":map["issues"].as_array().map(Vec::len),"dependency_count":map["dependencies"]["dependencies"].as_array().map(Vec::len),"warning_count":map["dependencies"]["warnings"].as_array().map(Vec::len)})).collect());
        let items: &[Value] = if let Some(summaries) = &summaries {
            summaries
        } else {
            let map = maps
                .get(request.map_index as usize)
                .context("Map index is out of range")?;
            let value = match request.section {
                ValidationSection::Issues => &map["issues"],
                ValidationSection::Dependencies => &map["dependencies"]["dependencies"],
                ValidationSection::Warnings => &map["dependencies"]["warnings"],
                ValidationSection::Files => &map["dependencies"]["files"],
                _ => unreachable!(),
            };
            value.as_array().map(Vec::as_slice).unwrap_or_default()
        };
        ensure!(offset <= items.len(), "Report item offset is out of range");
        let mut page = Vec::new();
        let mut budget = 0;
        for (index, item) in items
            .iter()
            .enumerate()
            .skip(offset)
            .take(request.limit as usize)
        {
            let mut value = item.clone();
            let mut truncated = trim_strings(&mut value, 120);
            let mut entry = json!({"index":index,"value":value,"preview_truncated":truncated});
            let mut bytes = serde_json::to_vec(&entry)?.len();
            for limit in [64, 32] {
                if bytes <= 4200 {
                    break;
                }
                truncated |= trim_strings(&mut entry["value"], limit);
                entry["preview_truncated"] = json!(truncated);
                bytes = serde_json::to_vec(&entry)?.len();
            }
            if budget + bytes > 4200 {
                break;
            }
            budget += bytes;
            page.push(entry);
        }
        ensure!(
            offset == items.len() || !page.is_empty(),
            "Report item exceeds response budget; read section=json"
        );
        let end = offset + page.len();
        response["page"] = json!({"section":request.section,"map_index":request.map_index,"offset":offset,"total":items.len(),"items":page,"next_offset":(end < items.len()).then_some(end)});
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn request(id: &str, section: ValidationSection, offset: u32) -> ValidationReport {
        ValidationReport {
            job_id: id.into(),
            section,
            map_index: 0,
            offset,
            limit: 10,
        }
    }
    #[test]
    fn cancel_release_isolation_and_late_results() {
        let ctx = egui::Context::default();
        let mut batches = Batches::default();
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        batches.worker = Some(Worker {
            id: "map-validation-test".into(),
            cancelled: cancelled.clone(),
            receiver,
        });
        batches.jobs.push_back(Job {
            id: "map-validation-test".into(),
            client: "owner".into(),
            operation: "validate",
            status: "preparing",
            report: None,
            error: None,
        });
        let get = || EditorJob::Get {
            reference: "map-validation-test".into(),
        };
        assert!(batches.job("owner", get()).unwrap().get("error").is_none());
        assert!(batches.job("other", get()).is_err());
        assert!(
            batches
                .job(
                    "owner",
                    EditorJob::Release {
                        reference: "map-validation-test".into(),
                        request_id: "release".into()
                    }
                )
                .is_err()
        );
        batches
            .job(
                "owner",
                EditorJob::Cancel {
                    reference: "map-validation-test".into(),
                    request_id: "cancel".into(),
                },
            )
            .unwrap();
        assert!(cancelled.load(Ordering::Acquire));
        assert!(batches.worker.is_some());
        sender.send(Ok(json!({"maps":[],"passed":true}))).unwrap();
        batches.poll(&ctx);
        assert!(batches.worker.is_none());
        assert_eq!(batches.job("owner", get()).unwrap()["status"], "cancelled");
        assert!(
            batches
                .report(
                    "owner",
                    request("map-validation-test", ValidationSection::Maps, 0)
                )
                .is_err()
        );
        batches
            .job(
                "owner",
                EditorJob::Release {
                    reference: "map-validation-test".into(),
                    request_id: "r".into(),
                },
            )
            .unwrap();
        assert_eq!(batches.job("owner", get()).unwrap()["status"], "released");
    }
    #[test]
    fn full_json_and_preview_pages_are_bounded_and_complete() {
        let long = "长\\\"".repeat(500);
        let value = json!({"passed":false,"maps":[{"input":long,"origin":long,"input_source":{"kind":"archive","path":long,"member":long,"containers":vec![long.clone();8]},"source":{"kind":"archive","path":long,"archive_sha256":"b".repeat(64),"member":long,"containers":(0..8).map(|_|json!({"member":long,"sha256":"c".repeat(64),"byte_length":268435456})).collect::<Vec<_>>()},"passed":false,"source_sha256":"a".repeat(64),"issues":(0..31).map(|i|json!({"code":"TEST","message":format!("{i}{}","中\\\"".repeat(500))})).collect::<Vec<_>>(),"dependencies":{"dependencies":[],"warnings":[],"files":[]}}]});
        let text = serde_json::to_string(&value).unwrap();
        let digest = sha256_hex(text.as_bytes());
        let mut batches = Batches::default();
        batches.jobs.push_back(Job {
            id: "j".into(),
            client: "owner".into(),
            operation: "validate",
            status: "complete",
            report: Some(Report {
                value,
                text: text.clone(),
                digest,
            }),
            error: None,
        });
        let maps = batches
            .report("owner", request("j", ValidationSection::Maps, 0))
            .unwrap();
        assert!(serde_json::to_vec(&maps).unwrap().len() < 7168);
        let map = &maps["page"]["items"][0];
        assert_eq!(map["preview_truncated"], true);
        assert_eq!(map["value"]["input_source"]["kind"], "archive");
        assert_eq!(
            map["value"]["source"]["containers"]
                .as_array()
                .unwrap()
                .len(),
            8
        );
        assert_eq!(map["value"]["source_sha256"], "a".repeat(64));
        let mut offset = 0;
        let mut restored = String::new();
        loop {
            let page = batches
                .report("owner", request("j", ValidationSection::Json, offset))
                .unwrap();
            assert!(serde_json::to_vec(&page).unwrap().len() < 7168);
            restored.push_str(page["page"]["text"].as_str().unwrap());
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = next as u32,
                None => break,
            }
        }
        assert_eq!(restored, text);
        let mut indices = Vec::new();
        let mut offset = 0;
        loop {
            let page = batches
                .report("owner", request("j", ValidationSection::Issues, offset))
                .unwrap();
            assert!(serde_json::to_vec(&page).unwrap().len() < 7168);
            for item in page["page"]["items"].as_array().unwrap() {
                assert_eq!(item["preview_truncated"], true);
                indices.push(item["index"].as_u64().unwrap());
            }
            match page["page"]["next_offset"].as_u64() {
                Some(next) => offset = next as u32,
                None => break,
            }
        }
        assert_eq!(indices, (0..31).collect::<Vec<_>>());
        assert!(
            batches
                .report("other", request("j", ValidationSection::Maps, 0))
                .is_err()
        );
        assert!(
            batches
                .report("owner", request("j", ValidationSection::Maps, 2))
                .is_err()
        );
    }
}
