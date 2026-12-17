//! Wire types for shared errors, map transactions, and background task summaries.
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct ErrorDetail {
    pub code: String,
    pub message: String,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct Failure {
    pub error: ErrorDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Preparing,
    Running,
    Cancelling,
    Cancelled,
    Ready,
    Complete,
    Failed,
    Released,
    Launched,
    Validating,
    Applied,
    Stale,
    Discarded,
    Superseded,
    Included,
    IncludedInCommit,
}
impl JobState {
    pub fn internal(value: &str) -> Self {
        serde_json::from_value(Value::String(value.into())).expect("known internal job state")
    }
}
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct JobSummary {
    pub job_id: String,
    pub operation: String,
    pub status: JobState,
    pub worker_occupied: bool,
    pub output: Value,
    pub last_error: Value,
    pub retention: String,
}
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct EditReceipt {
    pub request_id: String,
    pub job_ref: String,
    pub basis_ref: String,
    pub candidate_ref: Option<String>,
    pub plan_id: String,
    pub generation: u32,
    pub applied: bool,
    pub changed_targets: usize,
    pub placed: usize,
    pub preview_status: ImageState,
    pub transaction_ref: Option<String>,
    pub results: Vec<Value>,
    pub ancestors: Vec<String>,
}
#[derive(Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImageState {
    NotRequested,
    Pending,
    Ready,
    Failed,
}
#[derive(Serialize, Deserialize, JsonSchema)]
pub struct CandidateState {
    pub plan_id: String,
    pub generation: u32,
    pub status: JobState,
    pub applied: bool,
}
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum EditOutput {
    Receipt(EditReceipt),
    Candidate(CandidateState),
    Page(ResultPage),
    Error(Failure),
}
#[derive(JsonSchema)]
#[allow(dead_code)]
struct ResultPage {
    path: String,
    items: Vec<Value>,
    total: usize,
    offset: usize,
    next_offset: Option<usize>,
    sha256: String,
    next_arguments: Option<Value>,
    tool: String,
}
#[derive(JsonSchema)]
#[serde(untagged)]
#[allow(dead_code)]
enum JobOutput {
    Job(JobSummary),
    Error(Failure),
}

pub fn schema(tool: &str) -> Option<Value> {
    match tool {
        "objects_edit" | "terrain_edit" | "region_edit" | "map_settings_edit" | "mission_edit"
        | "map_ui_edit" | "edit_apply" | "edit_discard" | "edit_status" => {
            Some(crate::contracts::schema::<EditOutput>())
        }
        "editor_validate" | "editor_playtest_prepare" => {
            Some(crate::contracts::schema::<JobOutput>())
        }
        _ => None,
    }
}
pub fn value(result: impl Serialize) -> Value {
    serde_json::to_value(result).expect("wire result serializes")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn schemas_reject_missing_receipt_fields_and_unknown_job_states() {
        let edit = jsonschema::validator_for(&schema("objects_edit").unwrap()).unwrap();
        assert!(!edit.is_valid(&json!({"applied":true})));
        assert!(edit.is_valid(&crate::failure("rejected", "reason")));
        assert!(
            edit.is_valid(
                &json!({"plan_id":"p","generation":1,"applied":false,"status":"preparing"})
            )
        );
        let validator = jsonschema::validator_for(&schema("editor_validate").unwrap()).unwrap();
        let mut result = value(JobSummary {
            job_id: "j".into(),
            operation: "validate".into(),
            status: JobState::Complete,
            worker_occupied: false,
            output: Value::Null,
            last_error: Value::Null,
            retention: "current_editor_process".into(),
        });
        assert!(validator.is_valid(&result));
        result["status"] = json!("typo");
        assert!(!validator.is_valid(&result));
    }
}
