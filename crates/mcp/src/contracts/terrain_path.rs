//! Exact deferred GUI terrain paths; geometry is published by terrain_edit.path_draft.
use super::{RoadStyle, SymmetryConfiguration, TerrainSide};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainPathReadPart {
    #[default]
    Path,
    AcceptedRoadPath,
}

/// Read complete GUI paths in bounded pages without changing the draft or map.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainPathRead {
    #[schemars(length(min = 1, max = 80))]
    pub content_id: String,
    #[serde(default)]
    pub part: TerrainPathReadPart,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "terrain_path_read_limit")]
    #[schemars(range(min = 1, max = 256))]
    pub limit: u16,
}

fn terrain_path_read_limit() -> u16 {
    128
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainPathMode {
    CliffPolyline,
    WaterPolyline,
    RoadPolyline,
}

/// Frozen settings for one deferred path, independent of later GUI preferences.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainPathConfiguration {
    pub mode: TerrainPathMode,
    /// Null picks the reference tier once at the path start. State reports resolved_base.
    #[schemars(range(max = 127))]
    pub base: Option<u8>,
    pub high_side: TerrainSide,
    pub road_style: RoadStyle,
    pub symmetry: SymmetryConfiguration,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainPathDraftOperation {
    /// Start a new identity. Cancel an existing path before replacing it.
    New {
        start: [u16; 2],
        configuration: TerrainPathConfiguration,
    },
    /// Update the frozen settings while retaining identity. Mode changes require New.
    Configuration {
        configuration: TerrainPathConfiguration,
    },
    /// Replace confirmed vertices without committing terrain; invalid drafts remain editable.
    Path {
        #[schemars(length(min = 1, max = 256))]
        points: Vec<[u16; 2]>,
    },
    /// Extend confirmed vertices, retaining accepted road-route prefixes.
    Append {
        #[schemars(length(min = 1, max = 255))]
        points: Vec<[u16; 2]>,
    },
    /// Keep an existing prefix. Cannot extend the path or remove its start.
    Truncate {
        #[schemars(range(min = 1, max = 256))]
        keep: u16,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::MapViewOperation;
    use serde_json::json;

    #[test]
    fn terrain_path_contract_roundtrips_full_configuration_and_rejects_unknown_fields() {
        let configuration = json!({"mode":"road_polyline","base":null,"high_side":"left",
            "road_style":"dirt","symmetry":{"mode":"horizontal","horizontal_offset":-2,"vertical_offset":3}});
        let input = json!({"op":"terrain_path","operation":{"op":"new","start":[20,20],"configuration":configuration}});
        let command: MapViewOperation = serde_json::from_value(input.clone()).unwrap();
        assert_eq!(serde_json::to_value(command).unwrap(), input);
        let mut unknown = input;
        unknown["operation"]["configuration"]["axis_lock"] = json!(true);
        assert!(serde_json::from_value::<MapViewOperation>(unknown).is_err());
    }

    #[test]
    fn terrain_path_schema_publishes_full_bounded_edit_surface() {
        let schema =
            serde_json::to_value(schemars::schema_for!(TerrainPathDraftOperation)).unwrap();
        let operations = schema["oneOf"].as_array().unwrap();
        let field = |op: &str| {
            operations
                .iter()
                .find(|item| item["properties"]["op"]["const"] == op)
                .unwrap()
        };
        assert_eq!(field("path")["properties"]["points"]["minItems"], 1);
        assert_eq!(field("path")["properties"]["points"]["maxItems"], 256);
        assert_eq!(field("append")["properties"]["points"]["maxItems"], 255);
        assert_eq!(field("truncate")["properties"]["keep"]["minimum"], 1);
        assert_eq!(field("truncate")["properties"]["keep"]["maximum"], 256);
    }

    #[test]
    fn terrain_path_read_contract_defaults_and_bounds_both_complete_path_parts() {
        let request: super::super::MapViewState =
            serde_json::from_value(json!({"terrain_path":{"content_id":"draft-content"}})).unwrap();
        let read = request.terrain_path.unwrap();
        assert_eq!(read.part, TerrainPathReadPart::Path);
        assert_eq!(read.offset, 0);
        assert_eq!(read.limit, 128);
        let read: TerrainPathRead = serde_json::from_value(json!({
            "content_id":"draft-content","part":"accepted_road_path","offset":256,"limit":256
        }))
        .unwrap();
        assert_eq!(read.part, TerrainPathReadPart::AcceptedRoadPath);
        let schema = serde_json::to_value(schemars::schema_for!(TerrainPathRead)).unwrap();
        assert_eq!(schema["properties"]["limit"]["minimum"], 1);
        assert_eq!(schema["properties"]["limit"]["maximum"], 256);
        assert!(
            serde_json::from_value::<TerrainPathRead>(json!({
                "content_id":"draft-content","hover":true
            }))
            .is_err()
        );
    }
}
