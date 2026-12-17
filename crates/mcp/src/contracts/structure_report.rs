//! Complete immutable impact reports for structural map candidates.
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StructureReport {
    #[schemars(length(min = 1, max = 256))]
    pub plan_id: String,
    #[schemars(range(min = 1, max = 1))]
    pub generation: u32,
    /// UTF8 byte offset, not an affected-item index. Follow the returned next_offset exactly.
    #[serde(default)]
    pub offset: u64,
    /// Maximum UTF8 bytes of report text. The response may return fewer bytes to fit its JSON budget.
    #[serde(default = "report_limit")]
    #[schemars(range(min = 4, max = 8192))]
    pub limit: u16,
}

fn report_limit() -> u16 {
    4096
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structure_report_contract_has_byte_limits_defaults_and_strict_fields() {
        let schema = crate::contracts::schema::<StructureReport>();
        assert_eq!(schema["properties"]["limit"]["minimum"], 4);
        assert_eq!(schema["properties"]["limit"]["maximum"], 8192);
        assert_eq!(schema["properties"]["generation"]["maximum"], 1);
        let request: StructureReport =
            serde_json::from_value(serde_json::json!({"plan_id":"plan","generation":1})).unwrap();
        assert_eq!(request.offset, 0);
        assert_eq!(request.limit, 4096);
        assert!(
            serde_json::from_value::<StructureReport>(
                serde_json::json!({"plan_id":"plan","generation":1,"all":true})
            )
            .is_err()
        );
    }
}
