//! Client-bound aliases for background tasks. Domain modules retain their own work.
use ra2_map_mcp::Call;
use serde_json::Value;
use std::collections::VecDeque;

const PER_CLIENT: usize = 512;
const TOTAL: usize = PER_CLIENT * 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Owner {
    Validation,
    Playtest,
    Extension,
    Composition,
}
impl Owner {
    fn generated(reference: &str) -> Option<Self> {
        [
            ("map-validation-", Self::Validation),
            ("playtest-prepare-", Self::Playtest),
            ("extension-job-", Self::Extension),
            ("composition-job-", Self::Composition),
            ("composition-apply-", Self::Composition),
        ]
        .into_iter()
        .find_map(|(prefix, owner)| {
            let suffix = reference.strip_prefix(prefix)?;
            (suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit())).then_some(owner)
        })
    }
}
struct Alias {
    client: String,
    request: String,
    id: String,
    owner: Owner,
}
#[derive(Default)]
pub(super) struct Registry {
    aliases: VecDeque<Alias>,
}
impl Registry {
    pub fn observe(&mut self, call: &Call, result: &Value) {
        if result.get("error").is_some() {
            return;
        }
        let Some(request) = call.arguments["request_id"].as_str() else {
            return;
        };
        let job = if call.tool == "editor_composition_edit" {
            if !matches!(
                call.arguments["operation"]["op"].as_str(),
                Some("import" | "import_many" | "preview" | "apply")
            ) {
                return;
            }
            &result["observation"]["last_job"]
        } else {
            result
        };
        let Some(id) = job["job_id"].as_str() else {
            return;
        };
        let Some(owner) = Owner::generated(id) else {
            return;
        };
        let permitted = matches!(
            (call.tool.as_str(), owner),
            ("editor_validate", Owner::Validation)
                | ("editor_playtest_prepare", Owner::Playtest)
                | ("editor_extension_edit", Owner::Extension)
                | ("editor_composition_edit", Owner::Composition)
        );
        if !permitted {
            return;
        }
        self.aliases
            .retain(|a| a.client != call.client || a.request != request);
        while self
            .aliases
            .iter()
            .filter(|a| a.client == call.client)
            .count()
            >= PER_CLIENT
            || self.aliases.len() >= TOTAL
        {
            let index = self
                .aliases
                .iter()
                .position(|a| a.client == call.client)
                .unwrap_or(0);
            self.aliases.remove(index);
        }
        self.aliases.push_back(Alias {
            client: call.client.clone(),
            request: request.into(),
            id: id.into(),
            owner,
        });
    }
    pub fn resolve(&self, client: &str, reference: &str) -> Option<(Owner, String)> {
        // Exact request identities take precedence over generated-looking text.
        self.aliases
            .iter()
            .rev()
            .find(|a| a.client == client && a.request == reference)
            .map(|a| (a.owner, a.id.clone()))
            .or_else(|| {
                self.aliases
                    .iter()
                    .rev()
                    .find(|a| a.client == client && a.id == reference)
                    .map(|a| (a.owner, a.id.clone()))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn aliases_are_client_bound_and_busy_clients_keep_their_own_quota() {
        let mut registry = Registry::default();
        let job = format!("extension-job-{}", "a".repeat(32));
        let call = |client: &str, id: String| Call {
            client: client.into(),
            tool: "editor_extension_edit".into(),
            arguments: json!({"request_id":id}),
        };
        registry.observe(&call("quiet", "original".into()), &json!({"job_id":job}));
        for i in 0..PER_CLIENT + 20 {
            registry.observe(&call("busy", i.to_string()), &json!({"job_id":job}));
        }
        assert_eq!(
            registry.resolve("quiet", "original"),
            Some((Owner::Extension, job))
        );
        assert_eq!(registry.resolve("busy", "original"), None);
        assert_eq!(
            registry.resolve("stranger", &format!("extension-job-{}", "a".repeat(32))),
            None
        );
        assert_eq!(registry.aliases.len(), PER_CLIENT + 1);
        assert_eq!(
            registry.resolve("quiet", "extension-job-arbitrary-request"),
            None
        );
    }
    #[test]
    fn request_ids_cannot_hijack_routes_or_bind_errors() {
        let mut registry = Registry::default();
        let spoof = format!("map-validation-{}", "b".repeat(32));
        let job = format!("extension-job-{}", "c".repeat(32));
        let call = Call {
            client: "a".into(),
            tool: "editor_extension_edit".into(),
            arguments: json!({"request_id":spoof}),
        };
        registry.observe(&call, &json!({"job_id":job,"error":{"code":"failed"}}));
        assert!(registry.aliases.is_empty());
        registry.observe(&call, &json!({"job_id":job}));
        assert_eq!(registry.resolve("a", &spoof), Some((Owner::Extension, job)));
    }
    #[test]
    fn all_task_owners_bind_only_creation_requests() {
        let mut registry = Registry::default();
        for (tool, prefix, owner) in [
            ("editor_validate", "map-validation", Owner::Validation),
            (
                "editor_playtest_prepare",
                "playtest-prepare",
                Owner::Playtest,
            ),
            ("editor_extension_edit", "extension-job", Owner::Extension),
            (
                "editor_composition_edit",
                "composition-job",
                Owner::Composition,
            ),
        ] {
            let id = format!("{prefix}-{}", "a".repeat(32));
            let call = Call {
                client: "a".into(),
                tool: tool.into(),
                arguments: json!({"request_id":tool,"operation":{"op":"preview"}}),
            };
            let result = if owner == Owner::Composition {
                json!({"observation":{"last_job":{"job_id":id}}})
            } else {
                json!({"job_id":id})
            };
            registry.observe(&call, &result);
            assert_eq!(registry.resolve("a", tool), Some((owner, id.clone())));
            assert_eq!(registry.resolve("a", &id), Some((owner, id)));
        }
        let unrelated = Call {
            client: "a".into(),
            tool: "editor_composition_edit".into(),
            arguments: json!({"request_id":"pan","operation":{"op":"camera_pan"}}),
        };
        registry.observe(&unrelated,&json!({"observation":{"last_job":{"job_id":format!("composition-job-{}","a".repeat(32))}}}));
        assert_eq!(registry.resolve("a", "pan"), None);
    }
}
