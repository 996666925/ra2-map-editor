use crate::{Scope, domains::PlanIdentity};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorListSessions {}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorGetState {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required, length(min = 1, max = 256))]
    pub instance_id: Option<String>,
    #[serde(default)]
    pub capture_context: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required)]
    pub scope: Option<Scope>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorGetContext {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required, length(min = 1, max = 256))]
    pub instance_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required)]
    pub scope: Option<Scope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required)]
    pub candidate: Option<PlanIdentity>,
    /// Refresh a retained live-map scope after revision changes. Keeps its exact cells; requires the same document. Omit scope and candidate. Does not retry an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required, length(min = 1, max = 256))]
    pub refresh_context_ref: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryStep {
    #[schemars(length(min = 1, max = 256))]
    pub context_ref: String,
    pub direction: HistoryDirection,
    #[schemars(length(min = 1, max = 256))]
    pub expected_token: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryDirection {
    Undo,
    Redo,
}

#[cfg(test)]
mod tests {
    use crate::{session::validate_public, tools::validate};
    use serde_json::json;

    #[test]
    fn scope_limits_match_across_public_and_internal_tools() {
        for scope in [
            json!({}),
            json!({"kind":"selection"}),
            json!({"rectangle":[[0,1],[1023,1023]]}),
            json!({"polygon":[[0,0],[1,1],[2,0]]}),
            json!({"path":[[0,0],[1,1]]}),
        ] {
            validate_public("query_map", &json!({"kind":"cells","scope":scope})).unwrap();
            validate("editor_get_context", &json!({"scope":scope})).unwrap();
        }
        for scope in [
            json!({"kind":null}),
            json!({"rectangle":null}),
            json!({"unknown":true}),
            json!({"rectangle":[[0,0]]}),
            json!({"cells":[[0,1024]]}),
            json!({"cells":[[0]]}),
            json!({"polygon":[[0,0],[1,1]]}),
            json!({"path":[[0,0]]}),
            json!({"path":vec![[0,0];257]}),
            json!({"cells":vec![[0,0];4097]}),
        ] {
            assert!(
                validate_public("query_map", &json!({"kind":"cells","scope":scope})).is_err(),
                "{scope}"
            );
            assert!(
                validate("editor_get_context", &json!({"scope":scope})).is_err(),
                "{scope}"
            );
        }
        for scope in ["whole_map", "selection", "document"] {
            validate_public("query_map", &json!({"kind":"cells","scope":scope})).unwrap();
            assert!(validate("editor_get_state", &json!({"scope":scope})).is_err());
        }
    }

    #[test]
    fn refreshing_a_context_excludes_new_targets() {
        validate("editor_get_context", &json!({"refresh_context_ref":"c"})).unwrap();
        for mut args in [
            json!({"candidate":{"plan_id":"p","generation":1}}),
            json!({"scope":{}}),
        ] {
            validate("editor_get_context", &args).unwrap();
            args["refresh_context_ref"] = json!("c");
            assert!(validate("editor_get_context", &args).is_err());
        }
    }
}
