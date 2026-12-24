use super::*;
use std::fmt;

#[derive(Debug)]
pub(super) struct OperationFailure {
    index: usize,
    operation: Json,
    message: String,
}
impl OperationFailure {
    pub(super) fn wrap(
        index: usize,
        operation: &impl serde::Serialize,
        error: anyhow::Error,
    ) -> anyhow::Error {
        let context = Self {
            index,
            operation: serde_json::to_value(operation).expect("operation serializes"),
            message: format!("{error:#}"),
        };
        error.context(context)
    }
}
impl fmt::Display for OperationFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "operations[{}] ({}): {}",
            self.index,
            self.operation["op"].as_str().unwrap_or("unknown"),
            self.message
        )
    }
}
impl std::error::Error for OperationFailure {}

#[derive(Debug)]
pub(super) struct InvalidType(pub(super) String);
impl fmt::Display for InvalidType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Type {} is not registered in the active resources",
            self.0
        )
    }
}
impl std::error::Error for InvalidType {}

#[derive(Debug)]
pub(super) struct StaleContext {
    pub(super) id: String,
    pub(super) same_document: bool,
    pub(super) candidate: Option<String>,
}
impl fmt::Display for StaleContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Context is stale; call editor_get_context again. The old edit was not retried")
    }
}
impl std::error::Error for StaleContext {}

#[derive(Debug)]
pub(super) struct ScopeExpansion {
    pub(super) scope_cells: usize,
    pub(super) changed_cells: usize,
    pub(super) outside_cells: Vec<Cell>,
}
impl fmt::Display for ScopeExpansion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "scope_expansion_required: {} changed cells outside the frozen scope of {} cells; capture a broader scope or explicitly use scope_policy=expand; first cells {:?}",
            self.outside_cells.len(),
            self.scope_cells,
            self.outside_cells.iter().take(12).collect::<Vec<_>>()
        )
    }
}
impl std::error::Error for ScopeExpansion {}

pub(super) fn failure(error: anyhow::Error, call: &Call) -> Json {
    let mut result = ra2_map_mcp::failure("edit_rejected", format!("{error:#}"));
    if let Some(reference) = error.downcast_ref::<ra2_map_scene::terrain_catalog::ReferenceError>()
    {
        result["error"]["code"] = json!(reference.code);
        result["error"]["reason"] = json!(reference.code);
        result["error"]["recovery"] =
            json!({"tool":"query_map","arguments":{"kind":"terrain_catalog"}});
    }
    if let Some(scope) = error.downcast_ref::<ScopeExpansion>() {
        result["error"]["reason"] = json!("scope_expansion_required");
        result["error"]["scope_cells"] = json!(scope.scope_cells);
        result["error"]["changed_cells"] = json!(scope.changed_cells);
        result["error"]["outside_scope_cells"] = json!(scope.outside_cells.len());
        result["error"]["conflict_cells"] =
            json!(scope.outside_cells.iter().take(12).collect::<Vec<_>>());
        if call.tool == "terrain_edit" {
            let suggestions: Vec<_> = call.arguments["operations"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(_, operation)| operation["op"] == "ground_fill")
                .map(|(index, operation)| {
                    let mut bounded = operation.clone();
                    bounded["op"] = json!("ground");
                    bounded.as_object_mut().unwrap().remove("seed");
                    json!({"operation_index":index,"operation":bounded})
                })
                .collect();
            if !suggestions.is_empty() {
                result["error"]["message"] = json!(format!(
                    "scope_expansion_required: {} changed cells outside the frozen scope of {} cells. This request includes ground_fill, which follows connected terrain beyond the scope; the scope does not clip the fill. To paint only the selected region, use ground. No candidate was retained or map changes applied.",
                    scope.outside_cells.len(),
                    scope.scope_cells
                ));
                result["error"]["suggested_operations"] = json!(suggestions);
                result["error"]["instruction"] = json!(
                    "For bounded painting, replace only the listed operations with ground and submit using a new request_id. AutoLAT may still touch neighboring edge cells. For an intentional connected fill, keep ground_fill and explicitly authorize scope_policy=expand. Review the scope and mission protection before retrying."
                );
            }
        }
    }
    if let Some(context) = error.downcast_ref::<StaleContext>() {
        let arguments = if let Some(candidate) = &context.candidate {
            json!({"candidate":{"plan_id":candidate,"generation":1}})
        } else if context.same_document {
            json!({"refresh_context_ref":context.id})
        } else {
            json!({})
        };
        result["error"]["recovery"] = json!({"tool":"editor_get_context","arguments":arguments,"same_scope":context.same_document && context.candidate.is_none(),"instruction":"Read the current state before submitting changed parameters with a new request_id. Exact retries retain their original arguments."});
    }
    if let Some(operation) = error.downcast_ref::<OperationFailure>() {
        result["error"]["message"] = json!(operation.to_string());
        result["error"]["operation_index"] = json!(operation.index);
        result["error"]["operation_index_base"] = json!(0);
        result["error"]["op"] = operation.operation["op"].clone();
        let field = if let Some(invalid) = error.downcast_ref::<InvalidType>() {
            result["error"]["type_id"] = json!(invalid.0);
            if let Some(types) = operation.operation["types"].as_array() {
                format!(
                    "/types/{}",
                    types.iter().position(|id| *id == invalid.0).unwrap_or(0)
                )
            } else if operation.operation["properties"]["type_id"].as_str()
                == Some(invalid.0.as_str())
            {
                "/properties/type_id".into()
            } else {
                "/type_id".into()
            }
        } else {
            String::new()
        };
        result["error"]["path"] = json!(format!("/operations/{}{field}", operation.index));
        if let Some(id) = operation.operation.get("type_id") {
            result["error"]["type_id"] = id.clone();
        }
    }
    if let Some(conflict) = error.downcast_ref::<ra2_map_scene::road_tools::RoadConflict>() {
        result["error"]["conflict_cells"] = json!([conflict.cell]);
        result["error"]["template_origin"] = json!(conflict.origin);
    }
    result
}
