//! Bounded local RPC and MCP data contracts. No editor, engine, UI or GPU dependency.
pub mod catalog;
pub mod contracts;
pub mod dispatch;
pub mod domains;
pub mod help;
pub mod journal;
pub mod output;
pub mod response;
pub mod session;
pub mod spatial;
pub mod tools;
pub mod transport;

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROTOCOL: u32 = 1;
pub const MAX_MESSAGE: u64 = 8 * 1024 * 1024;

pub fn identity(prefix: &str) -> String {
    format!("{prefix}-{:032x}", rand::random::<u128>())
}

pub fn failure(code: &str, message: impl ToString) -> Value {
    output::value(output::Failure {
        error: output::ErrorDetail {
            code: code.into(),
            message: message.to_string(),
        },
    })
}

/// Explain changed top-level fields without copying large or sensitive payloads.
pub fn request_conflict(
    original_tool: &str,
    original_arguments: &Value,
    attempted: &Call,
    receipt: &Value,
) -> Value {
    let mut fields = std::collections::BTreeSet::new();
    if original_tool != attempted.tool {
        fields.insert("tool");
    }
    if let Some(arguments) = original_arguments.as_object() {
        for key in arguments.keys() {
            if original_arguments.get(key) != attempted.arguments.get(key) {
                fields.insert(key.as_str());
            }
        }
    }
    if let Some(arguments) = attempted.arguments.as_object() {
        for key in arguments.keys() {
            if original_arguments.get(key) != attempted.arguments.get(key) {
                fields.insert(key.as_str());
            }
        }
    }
    let mut summary = json!({"tool":original_tool,"request_id":attempted.arguments["request_id"]});
    for key in [
        "status",
        "applied",
        "plan_id",
        "generation",
        "changed_targets",
        "transaction_ref",
        "job_ref",
    ] {
        if let Some(value) = receipt.get(key) {
            summary[key] = value.clone();
        }
    }
    if let Some(error) = receipt.get("error") {
        for key in ["code", "operation_index", "path", "type_id"] {
            if let Some(value) = error.get(key) {
                summary["error"][key] = value.clone();
            }
        }
        if let Some(message) = error["message"].as_str() {
            summary["error"]["message"] = json!(message.chars().take(512).collect::<String>());
        }
    }
    json!({"error":{"code":"request_id_conflict",
        "message":"This request_id already belongs to a different request. A retry must preserve ALL original arguments, including the ORIGINAL context_id/context_ref; use a fresh request_id for a new operation.",
        "different_fields":fields.iter().take(32).collect::<Vec<_>>(),"different_fields_truncated":fields.len()>32,"original_receipt":summary,
        "recovery":{"tool":"editor_job","arguments":{"op":"get","reference":attempted.arguments["request_id"]},"instruction":"Inspect the retained receipt or current status. Exact retries must keep their original context; changed parameters need a new request_id."}}})
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub client: String,
    pub tool: String,
    #[serde(default)]
    pub arguments: Value,
}

// Schema for the editor's [x, y] arrays, bounded by the logical cell grid.
#[derive(JsonSchema)]
#[schemars(inline)]
#[allow(dead_code)]
struct ScopeCell(#[schemars(inner(range(max = 1023)))] [u16; 2]);

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct Scope {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required)]
    pub kind: Option<ScopeKind>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<ScopeCell>", length(max = 4096))]
    pub cells: Vec<[u16; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(with = "[ScopeCell; 2]")]
    pub rectangle: Option<[[u16; 2]; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<ScopeCell>", length(min = 3, max = 256))]
    pub polygon: Vec<[u16; 2]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(with = "Vec<ScopeCell>", length(min = 2, max = 256))]
    pub path: Vec<[u16; 2]>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum ScopeKind {
    Selection,
    Cells,
    Rectangle,
    Polygon,
    Path,
    WholeMap,
    Document,
}

#[derive(Clone, Debug, Serialize, Deserialize, rmcp::schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Preview,
    Apply,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Scatter {
        #[serde(default = "terrain_section")]
        section: String,
        #[serde(default)]
        types: Vec<String>,
        count: u16,
        #[serde(default = "default_seed")]
        seed: u64,
        #[serde(default = "default_spacing")]
        spacing: u16,
        #[serde(default)]
        avoid: Vec<[u16; 2]>,
    },
    Resources {
        #[serde(default)]
        gems: bool,
        count: u16,
        #[serde(default = "default_seed")]
        seed: u64,
    },
    Ground {
        material: i32,
        #[serde(default = "yes")]
        auto_lat: bool,
    },
    MoveObject {
        object_ref: u64,
        at: [u16; 2],
    },
    DeleteObject {
        object_ref: u64,
    },
}
fn terrain_section() -> String {
    "Terrain".into()
}
fn default_seed() -> u64 {
    1
}
fn default_spacing() -> u16 {
    2
}
fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub context_ref: String,
    pub request_id: String,
    pub mode: Mode,
    pub operations: Vec<Operation>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Revise {
    pub context_ref: String,
    pub request_id: String,
    pub basis_ref: String,
    pub mode: Mode,
    /// New count for a single scatter/resource operation, preserving seed and placement order.
    pub count: u16,
}
