//! Baseline inventory includes gaps; planned groups never imply callable tools.
use serde_json::{Value, json};
use std::sync::LazyLock;

const PUBLIC_DOMAINS: &[&str] = &[
    "base_nodes",
    "composition",
    "document",
    "extension",
    "map",
    "map_ui",
    "mission",
    "objects",
    "playtest",
    "region",
    "selection",
    "terrain",
    "waypoints",
];

pub fn query(arguments: &Value) -> Value {
    static INVENTORY: LazyLock<Vec<Value>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("capabilities.json")).expect("capability inventory")
    });
    let query = arguments["query"]
        .as_str()
        .unwrap_or_default()
        .to_lowercase();
    let tools = crate::tools::list();
    let callable_names: Vec<String> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect();
    let inventory: Vec<_> = INVENTORY
        .iter()
        .filter(|entry| {
            entry["domain"]
                .as_str()
                .is_some_and(|domain| PUBLIC_DOMAINS.contains(&domain))
                && arguments["domain"]
                    .as_str()
                    .is_none_or(|domain| entry["domain"] == domain)
                && arguments["status"]
                    .as_str()
                    .is_none_or(|status| entry["status"] == status)
                && (query.is_empty() || entry.to_string().to_lowercase().contains(&query))
        })
        .collect();
    let items: Vec<_> = inventory
        .into_iter()
        .map(|entry| {
            let action_text = entry["implemented_actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" ");
            let registered_tool_refs: Vec<_> = callable_names
                .iter()
                .filter(|name| {
                    let exact_name = action_text
                        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .any(|word| word == name.as_str());
                    let shorthand = name.strip_suffix("_edit").is_some_and(|prefix| {
                        action_text.contains(&format!("{prefix}_state/edit"))
                    }) || name.strip_suffix("_report").is_some_and(|prefix| {
                        action_text.contains(&format!("{prefix}_state/edit/report"))
                    });
                    exact_name || shorthand
                })
                .cloned()
                .collect();
            let mut traced = entry.clone();
            traced["registered_tool_refs"] = json!(registered_tool_refs);
            // Scenario references are deliberately explicit metadata. Existing prose
            // claims such as "Flash passed" are not enough to identify a reproducible
            // acceptance scenario, so absent references remain visible as a gap.
            traced["verification_scenarios"] = entry
                .get("verification_scenarios")
                .cloned()
                .unwrap_or_else(|| json!([]));
            traced
        })
        .collect();
    let offset = arguments["offset"]
        .as_u64()
        .unwrap_or(0)
        .min(usize::MAX as u64) as usize;
    let total = items.len();
    let unmapped_tools = items
        .iter()
        .filter(|entry| {
            entry["registered_tool_refs"]
                .as_array()
                .is_none_or(Vec::is_empty)
        })
        .count();
    let partially_verified = items
        .iter()
        .filter(|entry| {
            !entry["verification_scenarios"]
                .as_array()
                .is_none_or(Vec::is_empty)
        })
        .count();
    let unverified = items
        .iter()
        .filter(|entry| {
            entry["verification_scenarios"]
                .as_array()
                .is_none_or(Vec::is_empty)
        })
        .count();
    json!({
        "inventory_version":1,"inventory_unit":"capability_group","coverage_complete":false,
        "traceability":{"tool_refs":"exact registered tool-name matches in implemented_actions","verification_refs":"explicit verification_scenarios metadata","unmapped_tool_groups":unmapped_tools,"partially_verified_groups":partially_verified,"unverified_groups":unverified},
        "total":total,"items":items.into_iter().skip(offset).take(50).collect::<Vec<_>>(),
        "next_offset":(offset.saturating_add(50)<total).then_some(offset.saturating_add(50)),
        "callable_tools":callable_names,
        "notice":"Tool references are exact registered-name matches. Verification scenarios must be explicitly recorded; action prose and status do not prove acceptance."
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn callable_actions_do_not_advertise_removed_tool_names() {
        let inventory: Vec<Value> =
            serde_json::from_str(include_str!("capabilities.json")).unwrap();
        let catalog = crate::tools::list();
        let names: std::collections::BTreeSet<_> = catalog
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        for entry in inventory.iter().filter(|entry| {
            entry["domain"]
                .as_str()
                .is_some_and(|domain| PUBLIC_DOMAINS.contains(&domain))
        }) {
            for action in entry["implemented_actions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                for word in action.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                    if word.starts_with("editor_")
                        || word.starts_with("plan_")
                        || matches!(word, "map_image" | "job_get")
                    {
                        assert!(
                            names.contains(word),
                            "{} advertises removed tool {word}",
                            entry["id"]
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn chinese_cliff_and_plateau_queries_find_complete_authoring_operations() {
        for query_text in ["悬崖", "断崖", "高地", "高台"] {
            let result = query(&json!({"domain":"terrain","query":query_text}));
            let items = result["items"].as_array().unwrap();
            let cliffs = items
                .iter()
                .find(|item| item["id"] == "terrain.cliff.enclose/polyline/repair")
                .unwrap_or_else(|| panic!("missing cliffs for {query_text}"));
            assert!(
                cliffs["registered_tool_refs"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("terrain_edit"))
            );
            if query_text != "断崖" {
                assert!(
                    items
                        .iter()
                        .any(|item| item["id"] == "terrain.plateau.create/cut/fill_preserve_cliff")
                );
            }
        }
    }

    #[test]
    fn inventory_retains_missing_domains_and_paginates_without_false_coverage() {
        let all = query(&json!({}));
        assert!(all["total"].as_u64().unwrap() < 104);
        assert_eq!(all["items"].as_array().unwrap().len(), 50);
        assert_eq!(all["coverage_complete"], false);
        let verified = all["traceability"]["partially_verified_groups"]
            .as_u64()
            .unwrap();
        let unverified = all["traceability"]["unverified_groups"].as_u64().unwrap();
        assert!(verified > 0 && unverified > 0);
        assert_eq!(verified + unverified, all["total"].as_u64().unwrap());
        for item in all["items"].as_array().unwrap() {
            assert!(item["verification_scenarios"].is_array());
            for tool_ref in item["registered_tool_refs"].as_array().unwrap() {
                assert!(all["callable_tools"].as_array().unwrap().contains(tool_ref));
            }
        }
        let mission = query(&json!({"domain":"mission"}));
        assert!(!mission["items"].as_array().unwrap().is_empty());
        assert!(
            mission["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(
                    |item| item["id"] == "mission.definitions.list/get/create/update/delete"
                        && item["status"] == "partial"
                )
        );
        for removed in [
            "app",
            "assets",
            "batch",
            "campaign",
            "resources",
            "workspace",
        ] {
            assert!(
                query(&json!({"domain":removed}))["items"]
                    .as_array()
                    .unwrap()
                    .is_empty()
            );
        }
        assert!(
            mission["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["id"] == "mission.package.import/preview/export"
                    && item["status"] == "partial")
        );
        assert!(
            all["callable_tools"]
                .as_array()
                .unwrap()
                .contains(&json!("map_ui_edit"))
        );
        assert_eq!(query(&json!({"offset":100000}))["items"], json!([]));
    }

    #[test]
    fn inventory_verification_sources_and_tool_names_resolve() {
        let inventory: Vec<Value> =
            serde_json::from_str(include_str!("capabilities.json")).unwrap();
        let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let callable: std::collections::HashSet<String> = crate::tools::list()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect();

        for entry in inventory {
            for scenario in entry["verification_scenarios"]
                .as_array()
                .into_iter()
                .flatten()
            {
                let source = scenario["source"].as_str().unwrap();
                let mut parts = source.split("::");
                let path = repository.join(parts.next().unwrap());
                assert!(
                    path.is_file(),
                    "{}: missing verification source {source}",
                    entry["id"]
                );

                if path.extension().is_some_and(|extension| extension == "rs") {
                    let function = parts.last().unwrap_or_default();
                    let contents = std::fs::read_to_string(&path).unwrap();
                    assert!(
                        contents.contains(&format!("fn {function}(")),
                        "{}: missing verification function {source}",
                        entry["id"]
                    );
                }

                for tool in scenario["verified_tools"].as_array().into_iter().flatten() {
                    let tool = tool.as_str().unwrap();
                    assert!(
                        callable.contains(tool),
                        "{}: scenario references unregistered MCP tool {tool}",
                        entry["id"]
                    );
                }
            }
        }
    }
}
