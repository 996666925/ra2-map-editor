use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SketchQuery {
    kind: SketchKind,
    /// Sketch only. Return this legend entry and its full footprint including covered cells.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required, length(min = 1, max = 64))]
    pub region_id: Option<String>,
    /// Sketch only. Require the same sketch as the previous read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required, length(min = 1, max = 128))]
    pub sketch_id: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum SketchKind {
    Sketch,
}

/// Direct apply only.
/// Read query_map(kind=sketch) first.
/// Supply one generated texture for each visible Ground region in one call.
/// Blends adjacent textures and shorelines automatically.
/// Every four-level step uses native geometry with new map-local cliff art.
/// For each cliffs.region_ids entry generate a separate vertical wall PNG as cliff_source.
/// Keep walls out of ground source.
/// Do not issue separate cliff commands.
/// Check new_cliff_tiles and cliff_cells.
/// Places visible native bridge spans on the resulting terrain.
/// Waypoint coordinates and IDs are preserved, including when resurfacing beneath them.
/// Never move or delete waypoints.
/// CellTags and tagged objects remain protected.
/// For bridges alone use materials=[] and no new resources are created.
/// Ground materials produce map-local TMP and PNG tiles plus resource sidecar and ramps including nearby transition cells.
/// Edits the open saved map in one undo step.
/// Check waypoints_on_water and preserved_waypoints for affected positions.
/// Does not save the map.
/// At most 512 distinct tile variants.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SketchApply {
    op: SketchOperation,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    #[serde(default)]
    mode: SketchMode,
    #[schemars(length(min = 1, max = 128))]
    pub sketch_id: String,
    /// Ground only. Use [] for bridges alone. Never supply bridge PNGs.
    #[schemars(length(min = 0, max = 195))]
    pub materials: Vec<SketchMaterial>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum SketchOperation {
    ApplySketch,
}

#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
enum SketchMode {
    #[default]
    Apply,
}

// The public catalog embeds the materials field without the root schema's $defs.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(inline)]
pub struct SketchMaterial {
    #[schemars(length(min = 1, max = 64))]
    pub region_id: String,
    /// Absolute path on the editor machine to an opaque seamless top-down PNG, no baked slopes. X and Y correspond to logical map axes.
    #[schemars(length(min = 1, max = 4096))]
    pub source: PathBuf,
    /// Required for each cliffs.region_ids entry. Absolute path to a separate original opaque, seamless front-facing vertical cliff texture PNG (16..4096 px per side). Match the region brief. No skyline, ground, silhouettes, borders or perspective.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required, length(min = 1, max = 4096))]
    pub cliff_source: Option<PathBuf>,
    /// Optional. Inherit legend.surface by default (water or clear). Only land regions permit clear, rock, beach, road or rough. Water regions require water.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(required)]
    pub land_type: Option<SketchLandType>,
    /// Texture period along each logical axis in cells.
    #[serde(default = "default_repeat")]
    #[schemars(range(min = 1, max = 8))]
    pub repeat: u16,
}

fn default_repeat() -> u16 {
    2
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(inline)]
pub enum SketchLandType {
    Clear,
    Rock,
    Water,
    Beach,
    Road,
    Rough,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{help, session::validate_public, tools::validate};
    use serde_json::{Value, json};

    #[test]
    fn sketch_query_ids_are_optional_but_bounded() {
        for args in [
            json!({"kind":"sketch"}),
            json!({"kind":"sketch","region_id":"r".repeat(64),"sketch_id":"s".repeat(128)}),
        ] {
            validate_public("query_map", &args).unwrap();
            validate("editor_sketch", &args).unwrap();
            serde_json::from_value::<SketchQuery>(args).unwrap();
        }
        for (field, value) in [
            ("region_id", json!("")),
            ("region_id", json!("r".repeat(65))),
            ("sketch_id", Value::Null),
            ("sketch_id", json!("s".repeat(129))),
        ] {
            let args = json!({"kind":"sketch", (field): value});
            assert!(validate_public("query_map", &args).is_err());
            assert!(validate("editor_sketch", &args).is_err());
        }
    }

    #[test]
    fn sketch_apply_shares_materials_and_keeps_request_id_internal() {
        let schema = help::find_op_schema("terrain", "apply_sketch").unwrap();
        let fields = &schema["properties"]["materials"]["items"]["properties"];
        assert_eq!(fields["repeat"]["default"], 2);
        assert!(
            fields["cliff_source"]["description"]
                .as_str()
                .unwrap()
                .contains("cliffs.region_ids")
        );
        assert!(schema["properties"].get("request_id").is_none());

        let material = json!({"region_id":"g1","source":"D:/tiles.png"});
        let mut args = json!({"op":"apply_sketch","sketch_id":"s","materials":[material]});
        validate_public("edit_terrain", &args).unwrap();
        assert!(validate("editor_apply_sketch", &args).is_err());
        args["request_id"] = json!("r");
        assert!(validate_public("edit_terrain", &args).is_err());
        validate("editor_apply_sketch", &args).unwrap();
        let request: SketchApply = serde_json::from_value(args.clone()).unwrap();
        assert_eq!(request.materials[0].repeat, 2);

        for (field, value) in [
            ("region_id", json!("r".repeat(65))),
            ("source", json!("")),
            ("cliff_source", json!("x".repeat(4097))),
            ("cliff_source", Value::Null),
            ("land_type", Value::Null),
            ("land_type", json!("lava")),
            ("repeat", json!(0)),
            ("repeat", json!(9)),
            ("unknown", json!(true)),
        ] {
            let mut bad = args.clone();
            bad["materials"][0][field] = value;
            assert!(validate("editor_apply_sketch", &bad).is_err(), "{field}");
            bad.as_object_mut().unwrap().remove("request_id");
            assert!(validate_public("edit_terrain", &bad).is_err(), "{field}");
        }
        args["materials"] = json!(vec![material; 196]);
        assert!(validate("editor_apply_sketch", &args).is_err());
        args["materials"] = json!([]);
        args["mode"] = json!("preview");
        assert!(validate("editor_apply_sketch", &args).is_err());
    }
}
