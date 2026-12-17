//! MCP response formatting. Presentation options never enter edit receipts.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SUMMARY_ITEMS: usize = 8;
const PAGE_BYTES: usize = 32768;

fn supported(name: &str) -> bool {
    matches!(
        name,
        "editor_get_state"
            | "editor_get_context"
            | "objects_edit"
            | "terrain_edit"
            | "region_edit"
            | "map_settings_edit"
            | "mission_edit"
            | "map_ui_edit"
            | "edit_apply"
            | "edit_status"
            | "editor_job"
            | "history_step"
    )
}

pub(crate) fn configure(tool: &mut Value) {
    let name = tool["name"].as_str().unwrap();
    if !supported(name) {
        return;
    }
    let paged = matches!(name, "edit_status" | "editor_job");
    let job = name == "editor_job";
    let properties = json!({
        "verbosity":{"type":"string","enum":["summary","full"],"default":"summary","description":"Summary omits operation echoes and shortens coordinate lists. Full returns the retained response. This option does not change request identity."}
    });
    fn inject(schema: &mut Value, properties: &Value) {
        if let Some(object) = schema.as_object_mut() {
            if let Some(Value::Object(fields)) = object.get_mut("properties") {
                fields.extend(properties.as_object().unwrap().clone());
            }
            if let Some(Value::Array(variants)) = object.get_mut("oneOf") {
                for variant in variants {
                    inject(variant, properties);
                }
            }
        }
    }
    let mut properties = properties;
    if paged {
        properties["result_page"] = json!({"type":"object","additionalProperties":false,"required":["path"],"properties":{
            "path":{"type":"string","minLength":1,"maxLength":1024,"pattern":"^/","description":"JSON Pointer to a retained result array, e.g. /results/0/result/cells. For editor_job, use op=get."},
            "offset":{"type":"integer","minimum":0,"maximum":u32::MAX,"default":0},
            "limit":{"type":"integer","minimum":1,"maximum":128,"default":64},
            "sha256":{"type":"string","pattern":"^[0-9a-f]{64}$","description":"Use the returned hash on subsequent pages; changed results are rejected."}
        }});
    }
    inject(&mut tool["inputSchema"], &properties);
    if job {
        tool["inputSchema"]["allOf"] = json!([{"if":{"required":["result_page"]},"then":{"properties":{"op":{"const":"get"}}}}]);
    }
    let description = tool["description"].as_str().unwrap().to_owned();
    tool["description"] = json!(format!(
        "{description} Returns summary by default; verbosity=full reads all details. Large result arrays include result_page queries."
    ));
}

#[derive(Default)]
pub struct Options {
    full: bool,
    page: Option<Page>,
}
#[derive(Clone, Deserialize, Serialize)]
struct Page {
    path: String,
    #[serde(default)]
    offset: u32,
    #[serde(default = "page_limit")]
    limit: u16,
    sha256: Option<String>,
}
fn page_limit() -> u16 {
    64
}

impl Options {
    /// Call after validating the public schema, before routing the edit.
    pub fn take(name: &str, arguments: &mut Value) -> Result<Self, Value> {
        if !supported(name) {
            return Ok(Self::default());
        }
        let fields = arguments.as_object_mut().unwrap();
        let full = fields.remove("verbosity").is_some_and(|v| v == "full");
        let page = fields
            .remove("result_page")
            .map(serde_json::from_value::<Page>)
            .transpose()
            .map_err(|error| crate::failure("invalid_arguments", error))?;
        if page.is_some() && name == "editor_job" && arguments["op"] != "get" {
            return Err(crate::failure(
                "invalid_arguments",
                "result_page requires editor_job op=get",
            ));
        }
        Ok(Self { full, page })
    }

    pub fn format(self, name: &str, arguments: &Value, mut value: Value) -> Value {
        if !supported(name) || value.get("error").is_some() {
            return value;
        }
        if let Some(page) = self.page {
            return read_page(name, arguments, &value, page);
        }
        if self.full {
            return value;
        }
        let mut omitted = Vec::new();
        if let Some(results) = value.get_mut("results").and_then(Value::as_array_mut) {
            for (index, result) in results.iter_mut().enumerate() {
                let path = format!("/results/{index}");
                if let Some(fields) = result.as_object_mut() {
                    if let Some(operation) = fields.remove("operation") {
                        fields.insert("op".into(), operation["op"].clone());
                    }
                }
                shorten(result, &path, &mut omitted);
            }
        }
        compact_context(&mut value);
        if let Some(context) = value.get_mut("context") {
            compact_context(context);
        }
        if let Some(scope) = value.get_mut("scope") {
            compact_scope(scope);
        }
        if !omitted.is_empty() {
            let query = if let Some(plan) = value.get("plan_id").filter(|id| id.is_string()) {
                Some(json!({"tool":"edit_status","arguments":{"plan_id":plan}}))
            } else if name == "editor_job" {
                Some(json!({"tool":"editor_job","arguments":arguments}))
            } else {
                None
            };
            if let Some(query) = query {
                for entry in &mut omitted {
                    let mut read = query.clone();
                    read["arguments"]["result_page"] =
                        json!({"path":entry["path"],"offset":0,"limit":64});
                    entry["read"] = read;
                }
            }
        }
        if value.get("results").is_some() || !omitted.is_empty() {
            value["response_details"] = json!({"verbosity":"summary","operation_echoes_omitted":true,"arrays":omitted,"full_details":"Use verbosity=full on edit_status or editor_job get."});
        }
        value
    }
}

fn compact_context(context: &mut Value) {
    if context.get("context_ref").is_none() {
        return;
    }
    if let Some(scope) = context.get_mut("scope") {
        compact_scope(scope);
    }
    let fields = context.as_object_mut().unwrap();
    for key in ["defaults", "operations", "domain_tools"] {
        fields.remove(key);
    }
}
fn compact_scope(scope: &mut Value) {
    if let Some(fields) = scope.as_object_mut() {
        if fields.remove("cells").is_some() {
            fields.insert("preview_count".into(), json!(0));
            let nonempty = fields
                .get("count")
                .and_then(Value::as_u64)
                .is_some_and(|n| n > 0);
            fields.insert("truncated".into(), json!(nonempty));
            fields.insert("complete".into(), json!(!nonempty));
        }
    }
}
fn shorten(value: &mut Value, path: &str, omitted: &mut Vec<Value>) {
    if let Some(fields) = value.as_object_mut() {
        for (key, child) in fields {
            let child_path = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
            if matches!(
                key.as_str(),
                "cells" | "placements" | "object_ids" | "skipped_items" | "skips" | "changed_cells"
            ) {
                if let Some(items) = child.as_array_mut() {
                    if items.len() > SUMMARY_ITEMS {
                        omitted.push(json!({"path":child_path,"total":items.len(),"returned":SUMMARY_ITEMS,"truncated":true}));
                        items.truncate(SUMMARY_ITEMS);
                    }
                }
            } else {
                shorten(child, &child_path, omitted);
            }
        }
    }
}
fn read_page(name: &str, arguments: &Value, value: &Value, mut page: Page) -> Value {
    let Some(items) = value.pointer(&page.path).and_then(Value::as_array) else {
        return crate::failure(
            "invalid_result_path",
            "result_page.path must point to a retained result array",
        );
    };
    let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(items).unwrap()));
    if page
        .sha256
        .as_ref()
        .is_some_and(|expected| *expected != digest)
    {
        return crate::failure(
            "result_changed",
            "The result changed; restart this result_page from offset zero",
        );
    }
    let offset = page.offset as usize;
    if offset > items.len() {
        return crate::failure("invalid_result_offset", "Result offset exceeds total");
    }
    let mut end = offset
        .saturating_add(usize::from(page.limit))
        .min(items.len());
    loop {
        let next = (end < items.len()).then_some(end);
        page.sha256 = Some(digest.clone());
        let mut next_arguments = arguments.clone();
        if let Some(next) = next {
            page.offset = next as u32;
        }
        next_arguments["result_page"] = serde_json::to_value(&page).unwrap();
        let result = json!({"path":page.path,"items":&items[offset..end],"total":items.len(),"offset":offset,"next_offset":next,"sha256":digest,"next_arguments":next.map(|_|next_arguments),"tool":name});
        if serde_json::to_vec(&result).unwrap().len() <= PAGE_BYTES {
            return result;
        }
        if end <= offset + 1 {
            return crate::failure(
                "result_item_too_large",
                "An item exceeds the 32 KiB page budget; query a nested array path or request verbosity=full",
            );
        }
        end = offset + (end - offset) / 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(name: &str, mut arguments: Value, value: Value) -> Value {
        crate::tools::validate_public(name, &arguments).unwrap();
        let options = Options::take(name, &mut arguments).unwrap();
        crate::tools::validate(name, &arguments).unwrap();
        options.format(name, &arguments, value)
    }

    #[test]
    fn summary_retains_ids_geometry_and_counts_and_pages_all_resource_cells() {
        let cells: Vec<_> = (0..1000).map(|n| json!([n / 50, n % 50])).collect();
        let source = json!({"plan_id":"p","generation":1,"applied":true,"transaction_ref":"undo","results":[
            {"operation":{"op":"place","type_id":"B1"},"object_id":"1234","alias":"base"},
            {"operation":{"op":"resources"},"result":{"placed":1000,"changed_cells":1000,"cells":cells}}
        ],"context":{"context_ref":"next","map":{"geometry":{"boundary":"diamond"}},"scope":{"cells":cells[..128].to_vec(),"count":1000,"preview_count":128,"scope_retained":true},"defaults":{"ore":1}}});
        let args = json!({"context_id":"c","request_id":"r","mode":"apply","operations":[{"op":"height_fill","seed":[20,20],"level":4}]});
        let summary = format("terrain_edit", args, source.clone());
        assert_eq!(summary["results"][0]["object_id"], "1234");
        assert_eq!(summary["results"][0]["alias"], "base");
        assert_eq!(summary["transaction_ref"], "undo");
        assert_eq!(summary["results"][1]["result"]["placed"], 1000);
        assert_eq!(summary["context"]["map"], source["context"]["map"]);
        assert!(summary["context"]["scope"].get("cells").is_none());
        assert_eq!(summary["context"]["scope"]["count"], 1000);
        assert_eq!(summary["context"]["scope"]["truncated"], true);
        assert!(
            serde_json::to_vec(&summary).unwrap().len() * 3
                < serde_json::to_vec(&source).unwrap().len()
        );
        let read = &summary["response_details"]["arrays"][0]["read"];
        let mut arguments = read["arguments"].clone();
        let mut complete = Vec::new();
        loop {
            let page = format("edit_status", arguments, source.clone());
            assert_eq!(page["total"], 1000);
            complete.extend(page["items"].as_array().unwrap().clone());
            match page.get("next_arguments").filter(|v| !v.is_null()) {
                Some(next) => arguments = next.clone(),
                None => break,
            }
        }
        assert_eq!(complete, cells);
        assert_eq!(
            format(
                "edit_status",
                json!({"plan_id":"p","verbosity":"full"}),
                source.clone()
            ),
            source
        );
    }

    #[test]
    fn page_hash_detects_changed_results_and_pages_obey_byte_budget() {
        let value = json!({"rows":vec!["中".repeat(1000);40]});
        let page = format(
            "edit_status",
            json!({"plan_id":"p","result_page":{"path":"/rows","limit":40}}),
            value.clone(),
        );
        assert!(page["items"].as_array().unwrap().len() < 40);
        assert!(serde_json::to_vec(&page).unwrap().len() <= PAGE_BYTES);
        let mut changed = value;
        changed["rows"][0] = json!("changed");
        assert_eq!(
            format("edit_status", page["next_arguments"].clone(), changed)["error"]["code"],
            "result_changed"
        );
    }

    #[test]
    fn public_options_validate_and_never_reach_edit_identity_or_hide_errors() {
        let mut args = json!({"context_id":"c","request_id":"r","mode":"apply","operations":[{"op":"height_fill","seed":[20,20],"level":4}],"verbosity":"full"});
        crate::tools::validate_public("terrain_edit", &args).unwrap();
        Options::take("terrain_edit", &mut args).unwrap();
        assert!(args.get("verbosity").is_none());
        crate::tools::validate("terrain_edit", &args).unwrap();
        for args in [
            json!({"op":"get","reference":"r","verbosity":"full"}),
            json!({"op":"get","reference":"r","result_page":{"path":"/results"}}),
        ] {
            crate::tools::validate_public("editor_job", &args).unwrap();
        }
        let mut cancel = json!({"op":"cancel","reference":"r","request_id":"cancel","result_page":{"path":"/results"}});
        assert!(crate::tools::validate_public("editor_job", &cancel).is_err());
        assert!(Options::take("editor_job", &mut cancel).is_err());
        let error = json!({"error":{"code":"edit_rejected","operation_index":28,"path":"/operations/28/type_id","type_id":"GAAIRP"}});
        assert_eq!(format("terrain_edit", args, error.clone()), error);
        assert!(
            crate::tools::validate_public(
                "edit_status",
                &json!({"plan_id":"p","verbosity":"tiny"})
            )
            .is_err()
        );
    }
}
