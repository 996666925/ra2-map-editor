use crate::domains::PlanIdentity;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSection {
    #[default]
    Maps,
    Issues,
    Dependencies,
    Warnings,
    Files,
    Json,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ValidationReport {
    #[schemars(length(min = 1, max = 256))]
    pub job_id: String,
    #[serde(default)]
    pub section: ValidationSection,
    #[serde(default)]
    #[schemars(range(max = 15))]
    pub map_index: u32,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "validation_page_limit")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorValidate {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub candidate: Option<PlanIdentity>,
    #[serde(default)]
    pub strict: bool,
    #[serde(default = "validation_dependencies")]
    pub dependencies: bool,
}

fn validation_dependencies() -> bool {
    true
}

fn validation_page_limit() -> u32 {
    10
}
