//! Durable receipts for external effects. An interrupted operation is never silently replayed.
use crate::{Call, identity};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Journal {
    root: PathBuf,
    epoch: String,
}
#[derive(Serialize, Deserialize)]
struct Receipt {
    version: u32,
    epoch: String,
    call: Call,
    result: Value,
}
impl Journal {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            epoch: identity("process"),
        }
    }
    fn path(&self, client: &str, request: &str) -> PathBuf {
        let digest = Sha256::digest(serde_json::to_vec(&(client, request)).unwrap());
        self.root.join(format!("{digest:x}.json"))
    }
    fn read(&self, client: &str, request: &str) -> Result<Option<Receipt>> {
        let path = self.path(client, request);
        let metadata = match path.metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            metadata.len() <= 9 * 1024 * 1024,
            "Operation receipt exceeds 9 MiB"
        );
        let receipt: Receipt = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(
            receipt.version == 1
                && receipt.call.client == client
                && receipt.call.arguments["request_id"] == request,
            "Operation receipt identity mismatch"
        );
        Ok(Some(receipt))
    }
    pub fn lookup(
        &self,
        client: &str,
        request: &str,
        call: Option<&Call>,
    ) -> Result<Option<Value>> {
        let Some(receipt) = self.read_reference(client, request)? else {
            return Ok(None);
        };
        if let Some(call) = call.filter(|call| {
            call.tool != receipt.call.tool || call.arguments != receipt.call.arguments
        }) {
            return Ok(Some(crate::request_conflict(
                &receipt.call.tool,
                &receipt.call.arguments,
                call,
                &receipt.result,
            )));
        }
        let mut receipt = receipt;
        if receipt.result["status"] == "committing" && receipt.epoch != self.epoch {
            if let Some(value) = receipt.result.as_object_mut() {
                value.remove("_operation_report");
                value.remove("_report_reference");
            }
            return Ok(Some(
                json!({"error":{"code":"operation_uncertain","message":"The editor stopped during an external operation. Inspect the recorded target before preparing a new operation; this request will not be replayed."},"request_id":request,"last_recorded_state":receipt.result}),
            ));
        }
        let mut result = receipt.result;
        if let Some(result) = result.as_object_mut() {
            result.remove("_operation_report");
            result.remove("_report_reference");
        }
        Ok(Some(result))
    }
    fn report_alias(&self, client: &str, reference: &str) -> PathBuf {
        self.path(client, reference)
            .with_extension("operation-ref.json")
    }
    fn read_reference(&self, client: &str, reference: &str) -> Result<Option<Receipt>> {
        if let Some(receipt) = self.read(client, reference)? {
            return Ok(Some(receipt));
        }
        let mut alias = None;
        for path in [self.report_alias(client, reference)] {
            let bytes = match fs::read(path) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            ensure!(
                bytes.len() <= 4096,
                "Operation report reference exceeds 4 KiB"
            );
            alias = Some(serde_json::from_slice::<Value>(&bytes)?);
            break;
        }
        let Some(alias) = alias else { return Ok(None) };
        ensure!(
            alias["client"] == client
                && (alias["reference"] == reference || alias["file_plan_id"] == reference),
            "Operation report reference identity mismatch"
        );
        let request = alias["request_id"]
            .as_str()
            .context("Operation reference request missing")?;
        let receipt = self
            .read(client, request)?
            .context("Operation report reference has no receipt")?;
        ensure!(
            receipt.result["_report_reference"] == reference
                || receipt.result["file_plan_id"] == reference,
            "Operation receipt reference identity mismatch"
        );
        Ok(Some(receipt))
    }
    /// Full retained operation report, available after restart by reference or original request ID.
    pub fn report(&self, client: &str, reference: &str) -> Result<Option<Value>> {
        Ok(self
            .read_reference(client, reference)?
            .and_then(|receipt| receipt.result.get("_operation_report").cloned()))
    }
    /// Store full diagnostics with a bounded result, sharing the durable operation identity.
    pub fn record_report(
        &self,
        call: &Call,
        mut result: Value,
        report: Value,
        reference: &str,
    ) -> Result<()> {
        ensure!(
            !reference.is_empty()
                && reference.chars().count() <= 256
                && !reference.chars().any(char::is_control),
            "Operation report reference must be 1..256 printable characters"
        );
        ensure!(
            serde_json::to_vec(&report)?.len() <= 8 * 1024 * 1024,
            "Operation report exceeds 8 MiB"
        );
        ensure!(
            serde_json::to_vec(&result)?.len() < 7168,
            "Operation receipt summary exceeds 7 KiB"
        );
        let request = call.arguments["request_id"]
            .as_str()
            .context("Operation report requires request_id")?;
        result["_operation_report"] = report;
        result["_report_reference"] = json!(reference);
        self.record(call, result)?;
        let path = self.report_alias(&call.client, reference);
        let alias =
            json!({"version":1,"client":call.client,"request_id":request,"reference":reference});
        if path.exists() {
            ensure!(
                serde_json::from_slice::<Value>(&fs::read(&path)?)? == alias,
                "Operation report reference conflict"
            );
            return Ok(());
        }
        let temp = path.with_extension(format!("{}.tmp", identity("operation-reference")));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(&serde_json::to_vec(&alias)?)?;
        file.sync_all()?;
        drop(file);
        let result = fs::hard_link(&temp, &path);
        let _ = fs::remove_file(temp);
        result.context("Could not reserve operation report reference")
    }
    pub fn record(&self, call: &Call, result: Value) -> Result<()> {
        let request = call.arguments["request_id"]
            .as_str()
            .context("Durable operation requires request_id")?;
        let previous = self.read(&call.client, request)?;
        if let Some(previous) = &previous {
            ensure!(
                previous.call.tool == call.tool && previous.call.arguments == call.arguments,
                "Persisted request_id conflict"
            );
            ensure!(
                previous.epoch == self.epoch,
                "Operation belongs to another editor process; query its receipt instead of replaying"
            );
        }
        let bytes = serde_json::to_vec(&Receipt {
            version: 1,
            epoch: self.epoch.clone(),
            call: call.clone(),
            result,
        })?;
        ensure!(
            bytes.len() <= 9 * 1024 * 1024,
            "Operation receipt exceeds 9 MiB"
        );
        fs::create_dir_all(&self.root)?;
        let path = self.path(&call.client, request);
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        temp.write_all(&bytes)?;
        temp.as_file().sync_all()?;
        if previous.is_none() {
            // Hard-link publication reserves this identity atomically across editors.
            // A competing editor cannot replace a reservation made after our read.
            let result = fs::hard_link(temp.path(), &path)
                .context("Could not reserve durable operation identity");
            result
        } else {
            replace(temp.path(), &path).context("Could not persist operation receipt")
        }
    }
}
fn replace(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_receipts_roundtrip_and_oversize_writes_leave_no_temporary_files() {
        let root = tempfile::tempdir().unwrap();
        let journal = Journal::new(root.path().into());
        let mut call = Call {
            client: "test".into(),
            tool: "objects_edit".into(),
            arguments: json!({"request_id":"large"}),
        };
        let result = json!({"result":"x".repeat(2*1024*1024)});
        journal.record(&call, result.clone()).unwrap();
        assert_eq!(journal.lookup("test", "large", None).unwrap(), Some(result));
        call.arguments["request_id"] = json!("oversize");
        assert!(
            journal
                .record(&call, json!({"result":"x".repeat(9*1024*1024)}))
                .is_err()
        );
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
    #[test]
    fn operation_report_reference_preserves_exact_report_with_bounded_lookup() {
        let root = tempfile::tempdir().unwrap();
        let journal = Journal::new(root.path().into());
        let call = Call {
            client: "report-client".into(),
            tool: "editor_playtest_report".into(),
            arguments: json!({"request_id":"export"}),
        };
        let result = json!({"status":"complete","job_id":"operation-job-one","applied":true});
        let report = json!({"files":[{"path":"完整输出路径.map","sha256":"f".repeat(64)}],"diagnostics":"x".repeat(1024*1024)});
        journal
            .record_report(&call, result.clone(), report.clone(), "operation-job-one")
            .unwrap();
        drop(journal);
        let restarted = Journal::new(root.path().into());
        for reference in ["export", "operation-job-one"] {
            assert_eq!(
                restarted.report(&call.client, reference).unwrap(),
                Some(report.clone())
            );
            assert_eq!(
                restarted.lookup(&call.client, reference, None).unwrap(),
                Some(result.clone())
            );
        }
    }
    #[test]
    fn concurrent_editors_cannot_both_reserve_or_replace_an_operation() {
        let root = tempfile::tempdir().unwrap();
        let first = Journal::new(root.path().into());
        let second = Journal::new(root.path().into());
        let call = Call {
            client: "shared".into(),
            tool: "file_apply".into(),
            arguments: json!({"request_id":"one"}),
        };
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
        let results = std::thread::scope(|scope| {
            let a = scope.spawn(|| {
                barrier.wait();
                first.record(&call, json!({"status":"committing"}))
            });
            let b = scope.spawn(|| {
                barrier.wait();
                second.record(&call, json!({"status":"committing"}))
            });
            (a.join().unwrap().is_ok(), b.join().unwrap().is_ok())
        });
        assert_ne!(results.0, results.1);
        let (owner, other) = if results.0 {
            (&first, &second)
        } else {
            (&second, &first)
        };
        assert!(other.record(&call, json!({"status":"complete"})).is_err());
        owner
            .record(&call, json!({"status":"complete","applied":true}))
            .unwrap();
        assert_eq!(
            other
                .lookup(&call.client, "one", Some(&call))
                .unwrap()
                .unwrap()["applied"],
            true
        );
    }
    #[test]
    fn restart_keeps_completed_receipts_and_blocks_uncertain_replay_and_conflicting_ids() {
        let root = tempfile::tempdir().unwrap();
        let journal = Journal::new(root.path().into());
        let mut call = Call {
            client: "user-agent".into(),
            tool: "file_apply".into(),
            arguments: json!({"request_id":"save-one","file_plan_id":"plan","generation":1}),
        };
        journal
            .record(&call, json!({"status":"committing","path":"test.map"}))
            .unwrap();
        assert_eq!(
            journal
                .lookup(&call.client, "save-one", Some(&call))
                .unwrap()
                .unwrap()["status"],
            "committing"
        );
        let restarted = Journal::new(root.path().into());
        assert_eq!(
            restarted
                .lookup(&call.client, "save-one", Some(&call))
                .unwrap()
                .unwrap()["error"]["code"],
            "operation_uncertain"
        );
        journal
            .record(&call, json!({"status":"complete","applied":true}))
            .unwrap();
        assert_eq!(
            restarted
                .lookup(&call.client, "save-one", Some(&call))
                .unwrap()
                .unwrap()["applied"],
            true
        );
        call.arguments["file_plan_id"] = json!("different");
        let conflict = restarted
            .lookup(&call.client, "save-one", Some(&call))
            .unwrap()
            .unwrap();
        assert_eq!(
            conflict["error"]["different_fields"],
            json!(["file_plan_id"])
        );
        assert_eq!(
            conflict["error"]["recovery"]["arguments"]["reference"],
            "save-one"
        );
        assert_eq!(conflict["error"]["original_receipt"]["applied"], true);
        let recovery = &conflict["error"]["recovery"];
        crate::tools::validate_public(recovery["tool"].as_str().unwrap(), &recovery["arguments"])
            .unwrap();
        assert_eq!(
            restarted
                .lookup(&call.client, "save-one", Some(&call))
                .unwrap()
                .unwrap()["error"]["code"],
            "request_id_conflict"
        );
        assert!(restarted.record(&call, json!({})).is_err());
    }
}
