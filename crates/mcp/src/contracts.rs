//! Typed application commands. The official SDK's schemars generates their contracts.
use crate::Mode;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

mod editor;
mod extension;
mod sketch;
mod structure_report;
mod terrain_path;
mod validation;
pub use editor::*;
pub use extension::*;
pub use sketch::*;
pub use structure_report::*;
pub use terrain_path::*;
pub use validation::*;

fn tool_page_limit() -> u32 {
    5
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaytestPath {
    Executable,
    Bot,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestPrepare {
    #[schemars(length(min = 1, max = 256))]
    pub context_ref: String,
    #[schemars(length(min = 1, max = 256))]
    pub settings_context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestReport {
    #[schemars(length(min = 1, max = 256))]
    pub job_id: String,
    /// Full report JSON character offset, at most 768 characters per page.
    #[serde(default)]
    pub offset: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestLaunch {
    #[schemars(length(min = 1, max = 256))]
    pub job_id: String,
    #[schemars(length(min = 64, max = 64))]
    pub report_sha256: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaytestControl {
    Forget {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
        #[schemars(length(min = 1, max = 256))]
        request_id: String,
    },
    RecoveryError {
        #[serde(default)]
        offset: u32,
    },
    List {
        #[serde(default)]
        offset: u32,
        #[serde(default = "playtest_run_limit")]
        #[schemars(range(min = 1, max = 2))]
        limit: u32,
    },
    Recheck {
        #[schemars(length(min = 1, max = 256))]
        request_id: String,
    },
    Dismiss {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
        #[schemars(length(min = 1, max = 256))]
        request_id: String,
    },
    Get {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
    },
    Stop {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
        #[schemars(length(min = 1, max = 256))]
        request_id: String,
    },
    Log {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
        stream: PlaytestLogStream,
        #[serde(default)]
        offset: u64,
        #[serde(default = "playtest_log_limit")]
        #[schemars(range(min = 1, max = 1536))]
        limit: u32,
        cursor: Option<PlaytestLogCursor>,
    },
    Artifacts {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
        #[schemars(length(min = 1, max = 256))]
        inventory_ref: Option<String>,
        #[serde(default)]
        offset: u32,
        #[serde(default = "playtest_artifact_limit")]
        #[schemars(range(min = 1, max = 10))]
        limit: u32,
    },
    ArtifactReport {
        #[schemars(length(min = 1, max = 256))]
        launch_id: String,
        #[schemars(length(min = 1, max = 256))]
        inventory_ref: String,
        #[serde(default)]
        offset: u32,
    },
}
fn playtest_log_limit() -> u32 {
    1024
}
fn playtest_run_limit() -> u32 {
    2
}
fn playtest_artifact_limit() -> u32 {
    8
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaytestLogStream {
    Stdout,
    Stderr,
    Engine,
    Exception,
}
impl PlaytestLogStream {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
            Self::Engine => "engine",
            Self::Exception => "exception",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestLogCursor {
    #[schemars(length(min = 1, max = 128))]
    pub file_id: String,
    #[schemars(range(max = 67108864))]
    pub length: u64,
    #[schemars(length(min = 64, max = 64))]
    pub prefix_sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestState {
    pub path: Option<PlaytestPath>,
    #[serde(default)]
    pub path_offset: u32,
    #[serde(default)]
    pub display_offset: u32,
    #[serde(default = "tool_page_limit")]
    #[schemars(range(min = 1, max = 10))]
    pub display_limit: u32,
}
impl Default for PlaytestState {
    fn default() -> Self {
        Self {
            path: None,
            path_offset: 0,
            display_offset: 0,
            display_limit: tool_page_limit(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlaytestDisplay {
    Automatic,
    Named {
        #[schemars(length(min = 1, max = 256))]
        id: String,
    },
    Index {
        index: u32,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub patch: PlaytestPatch,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlaytestFog {
    Map,
    On,
    Off,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlaytestPatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(length(max = 4096))]
    pub executable: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display: Option<PlaytestDisplay>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub full_screen: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 10000))]
    pub zoom: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mission: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observer: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 2))]
    pub mission_difficulty: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 9))]
    pub side: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 7))]
    pub color: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 119))]
    pub start: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 119))]
    pub ai: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 9))]
    pub ai_side: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 3))]
    pub difficulty: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 2147483647))]
    pub credits: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 8))]
    pub speed: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 255))]
    pub units: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(max = 10))]
    pub tech: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub superweapons: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dropship_loadout: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automation_allowed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crates: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_game: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fog_of_war: Option<PlaytestFog>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = -2147483648i64, max = 2147483647))]
    pub seed: Option<i32>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionLibraryState {
    #[serde(default)]
    #[schemars(length(max = 256))]
    pub query: String,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "tool_page_limit")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: u32,
}
impl Default for MissionLibraryState {
    fn default() -> Self {
        Self {
            query: String::new(),
            offset: 0,
            limit: tool_page_limit(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionLibraryEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub operation: MissionLibraryOperation,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MissionLibraryOperation {
    SaveCurrent {
        #[schemars(length(min = 1, max = 256))]
        document_context_id: String,
        #[schemars(length(min = 1, max = 23))]
        trigger: String,
        #[schemars(length(min = 1, max = 120))]
        name: String,
    },
    Remove {
        #[schemars(length(min = 1, max = 100))]
        id: String,
        #[schemars(length(min = 64, max = 64))]
        expected_file_sha256: String,
    },
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapViewState {
    /// Optional exact GUI clipboard text page; absent reads only the small summary.
    pub clipboard: Option<ClipboardPage>,
    /// Optional complete terrain-path page, bound to the draft's current content identity.
    pub terrain_path: Option<TerrainPathRead>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClipboardPage {
    #[schemars(length(min = 1, max = 80))]
    pub content_id: String,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "clipboard_page_limit")]
    #[schemars(range(min = 4, max = 2048))]
    pub limit: u16,
}
fn clipboard_page_limit() -> u16 {
    1024
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RandomDraftState {}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RandomDraftEdit {
    /// draft_context_id from editor_random_state; independent of the active document.
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    #[schemars(length(min = 1, max = 16))]
    pub operations: Vec<RandomDraftOperation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RandomDraftOperation {
    /// Replace the full recipe, usually read and modified from editor_random_state.
    Replace { options: RandomMap },
    /// Change only supplied parameters; all other recipe fields keep their values.
    Parameters { parameters: RandomParameters },
    /// Set the landscape if supplied, then recommend only water and ruggedness.
    Recommend { landscape: Option<RandomLandscape> },
    /// Choose an explicit seed different from the current seed; never generate a map.
    FreshSeed,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapViewEdit {
    /// view_context_id from editor_map_view_state, independent of document and docking contexts.
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    #[schemars(length(min = 1, max = 32))]
    pub operations: Vec<MapViewOperation>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MapViewOperation {
    /// Edit the actual deferred cliff, water or road path. Publishes GUI state only.
    /// A path batch contains only terrain_path operations; cancel_interaction is separate.
    TerrainPath {
        operation: TerrainPathDraftOperation,
    },
    Tunnel {
        operation: TunnelDraftOperation,
    },
    /// Cancel only the current map interaction using GUI Escape semantics; must be the sole operation.
    CancelInteraction,
    TerrainOptions {
        configuration: TerrainConfiguration,
    },
    /// Copy the planned GUI selection with effective region layers; never edits the map.
    ClipboardCopy,
    ClipboardClear,
    ClipboardImport {
        #[schemars(length(min = 1, max = 1048576))]
        text: String,
    },
    /// GUI defaults for future region gestures; does not alter the current selection or map.
    RegionOptions {
        configuration: RegionConfiguration,
    },
    /// Select a prepared object from editor_query.object_types and activate Place.
    ObjectMaterial {
        section: crate::spatial::ObjectSection,
        #[schemars(length(min = 1, max = 64))]
        type_id: String,
    },
    PlacementOwner {
        #[schemars(length(min = 1, max = 64))]
        owner: String,
    },
    /// Select editor_query.overlay_types.type_id, reset frame to zero and activate Overlay.
    OverlayMaterial {
        #[schemars(length(min = 1, max = 64))]
        type_id: String,
    },
    /// Stable identity from editor_query.terrain_templates. Retains an active Fill tool.
    TerrainMaterial {
        tile_id: u16,
        variant: u8,
        subtile: u8,
        subtiles: bool,
    },
    ToolParameters {
        parameters: ToolParameters,
    },
    /// Activate the GUI Terrain tool and its mode, including normal panel/picking side effects.
    TerrainMode {
        mode: EditorTerrainMode,
    },
    /// Activate an existing GUI tool, checking the same selection/clipboard prerequisites.
    Tool {
        tool: EditorTool,
    },
    /// Logical map cells; modifies the GUI selection, never an existing frozen edit scope.
    SelectionCells {
        action: SelectionAction,
        #[schemars(length(min = 1, max = 4096))]
        cells: Vec<[u16; 2]>,
    },
    /// Inclusive logical rectangle, clipped to actual terrain. At most 65536 input cells.
    SelectionRect {
        action: SelectionAction,
        min: [u16; 2],
        max: [u16; 2],
    },
    /// Close and fill a logical cell outline, including its rasterized boundary, then clip to actual terrain.
    /// The bounding box contains at most 65536 cells; each axis span is bounded by selection_limits.
    /// Uses the same enclosure as frozen polygon scopes; degenerate outlines are rejected.
    SelectionPolygon {
        action: SelectionAction,
        #[schemars(length(min = 3, max = 256))]
        vertices: Vec<[u16; 2]>,
    },
    /// Grow the current planned region selection through actual terrain; retains the original cells.
    /// At most 65536 resulting cells. Empty selections are rejected. Never changes a frozen scope.
    SelectionExpand {
        #[schemars(range(min = 1, max = 32))]
        steps: u8,
        neighborhood: SelectionNeighborhood,
    },
    /// Select matching object anchors in the current planned selection, or an inclusive rectangle.
    /// Filters are combined with AND. Empty matches clear a replaced selection. Never edits objects.
    SelectionFilter {
        action: SelectionAction,
        rectangle: Option<[[u16; 2]; 2]>,
        section: Option<SelectionSection>,
        #[schemars(length(min = 1, max = 64))]
        type_id: Option<String>,
        #[schemars(length(min = 1, max = 64))]
        owner: Option<String>,
    },
    /// Sample a logical cell into the real material/tool state. Auto prefers its sole object.
    /// Multiple objects at the same anchor require an explicit terrain source or object_material.
    /// Actual values are returned in context.state.materials and context.state.tool_id.
    Pick {
        cell: [u16; 2],
        #[serde(default)]
        source: MapPickSource,
    },
    SelectionClear {
        target: SelectionTarget,
    },
    SelectionObject {
        /// Decimal identity from editor_query.objects; no candidate IDs or aliases.
        #[schemars(length(min = 1, max = 20))]
        object_id: String,
    },
    /// Actual GUI symmetry configuration. Both axis offsets are retained independently.
    Symmetry {
        configuration: SymmetryConfiguration,
    },
    Display {
        option: MapDisplayOption,
        enabled: bool,
    },
    Mode {
        mode: MapViewMode,
    },
    CameraSet {
        /// World pixels in the current mode, never screenshot pixels.
        center_world: [f32; 2],
        #[schemars(range(min = 0.01, max = 8))]
        zoom: f32,
    },
    CameraPan {
        delta_world: [f32; 2],
    },
    CameraZoom {
        #[schemars(range(min = 0.01, max = 8))]
        zoom: f32,
        /// World point to retain at the same screen position; null keeps the center fixed.
        anchor_world: Option<[f32; 2]>,
    },
    CameraFit,
    CameraFocusCell {
        cell: [u16; 2],
        #[schemars(range(min = 0.01, max = 8))]
        zoom: Option<f32>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TunnelDraftOperation {
    Configuration {
        configuration: TunnelConfiguration,
    },
    Select {
        #[schemars(length(min = 1, max = 64))]
        key: Option<String>,
    },
    New,
    Redraw {
        #[schemars(length(min = 1, max = 64))]
        key: String,
    },
    Path {
        #[schemars(length(max = 100))]
        points: Vec<[u16; 2]>,
        #[schemars(range(max = 7))]
        exit_facing: u8,
    },
    Append {
        #[schemars(length(min = 1, max = 100))]
        points: Vec<[u16; 2]>,
    },
    Truncate {
        #[schemars(range(max = 100))]
        keep: u8,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TunnelConfiguration {
    pub auto_art: bool,
    pub art: TunnelArt,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum TunnelArt {
    Auto,
    Family { id: u16 },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TerrainConfiguration {
    pub road_style: RoadStyle,
    pub bridge_kind: BridgeKind,
    pub bridge_repair_huts: bool,
    pub cliff_high_side: TerrainSide,
    #[schemars(range(min = 0, max = 123))]
    pub cliff_repair_base: u8,
    #[schemars(range(min = 1, max = 50))]
    pub cliff_brush_width: u16,
    #[schemars(range(min = 1, max = 50))]
    pub shore_brush_width: u16,
    pub plateau_cut_method: PlateauCutMethod,
    pub cut_side: TerrainSide,
    pub cut_height: CutHeight,
    #[serde(default)]
    pub ramp: RampConfiguration,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RampMethod {
    Cliff,
    TwoPoint,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RampConfiguration {
    pub method: RampMethod,
    #[schemars(range(min = 1, max = 50))]
    pub width: u16,
    /// A missing height samples the terrain at that end of the stroke.
    #[schemars(range(max = 127))]
    pub start_level: Option<u8>,
    #[schemars(range(max = 127))]
    pub end_level: Option<u8>,
    pub steep: bool,
}
impl Default for RampConfiguration {
    fn default() -> Self {
        Self {
            method: RampMethod::Cliff,
            width: 3,
            start_level: None,
            end_level: None,
            steep: false,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoadStyle {
    Paved,
    Dirt,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BridgeKind {
    HighConcrete,
    HighWood,
    LowWood,
    LowConcrete,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainSide {
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PlateauCutMethod {
    Rectangle,
    TwoPoint,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum CutHeight {
    Auto,
    Fixed {
        #[schemars(range(min = 0, max = 126))]
        level: u8,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionAction {
    Replace,
    Add,
    Subtract,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionNeighborhood {
    /// Four neighbors sharing a logical grid edge (Manhattan distance).
    Edge,
    /// Eight neighbors sharing an edge or corner (Chebyshev distance).
    EdgeAndCorner,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapPickSource {
    #[default]
    Auto,
    Object,
    Terrain,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum SelectionSection {
    Structures,
    Units,
    Infantry,
    Aircraft,
    Terrain,
    Smudge,
    Waypoints,
}
impl SelectionSection {
    pub fn name(self) -> &'static str {
        match self {
            Self::Structures => "Structures",
            Self::Units => "Units",
            Self::Infantry => "Infantry",
            Self::Aircraft => "Aircraft",
            Self::Terrain => "Terrain",
            Self::Smudge => "Smudge",
            Self::Waypoints => "Waypoints",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionConfiguration {
    pub layers: crate::spatial::RegionLayers,
    pub custom: bool,
    pub selection_action: SelectionAction,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SelectionTarget {
    Region,
    Object,
    All,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditorTool {
    Select,
    Region,
    Paste,
    RegionMove,
    Clone,
    Terrain,
    Ore,
    Gems,
    Overlay,
    Erase,
    Place,
    Move,
    Waypoint,
    Pick,
    Tunnel,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditorTerrainMode {
    Subtile,
    Template,
    Fill,
    Raise,
    Lower,
    Flatten,
    HeightFill,
    CliffHeightRepair,
    CliffRepair,
    Plateau,
    CliffOutline,
    CliffPolyline,
    PlateauCut,
    RampEntrance,
    Bridge,
    Water,
    WaterOutline,
    WaterPolyline,
    IceFill,
    LandFill,
    ShoreRepair,
    Road,
    RoadPolyline,
    RoadCut,
    CoastalCliff,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditorFillStyle {
    Rectangle,
    Brush,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum TemplateHeight {
    FollowGround,
    Fixed {
        #[schemars(range(max = 127))]
        level: u8,
    },
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolParameters {
    #[schemars(range(min = 1, max = 50))]
    pub brush_size: Option<u16>,
    #[schemars(range(min = 1, max = 50))]
    pub erase_brush_size: Option<u16>,
    #[schemars(range(min = 1, max = 50))]
    pub fill_brush_size: Option<u16>,
    pub fill_style: Option<EditorFillStyle>,
    pub erase_layers: Option<crate::spatial::EraseLayers>,
    pub auto_lat: Option<bool>,
    pub auto_walls: Option<bool>,
    pub allow_overlap: Option<bool>,
    #[schemars(range(max = 4))]
    pub infantry_subcell: Option<u8>,
    pub overlay_frame: Option<u8>,
    #[schemars(range(max = 18277))]
    pub waypoint: Option<u32>,
    pub ice_fill_growth: Option<bool>,
    pub ice_soften_shore: Option<bool>,
    pub smooth_heights: Option<bool>,
    pub height_absolute: Option<bool>,
    pub height_vertices: Option<bool>,
    #[schemars(range(min = 1, max = 127))]
    pub height_step: Option<u8>,
    #[schemars(range(max = 127))]
    pub height_target: Option<u8>,
    #[schemars(range(max = 127))]
    pub flatten_level: Option<u8>,
    pub flatten_fixed: Option<bool>,
    pub template_height: Option<TemplateHeight>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SymmetryMode {
    Off,
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SymmetryConfiguration {
    pub mode: SymmetryMode,
    pub horizontal_offset: i16,
    pub vertical_offset: i16,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SymmetryAxis {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapViewMode {
    Isometric,
    Flat,
    Framework,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapDisplayOption {
    Overlays,
    Objects,
    Waypoints,
    TaskLabels,
    BaseNodes,
    Tunnels,
    MapBoundaries,
    Remap,
    Lighting,
    FlatHeights,
    FlatTemplates,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub mode: Mode,
    pub operation: DocumentOperation,
    /// A dirty document is protected unless the caller explicitly requests discard.
    #[serde(default)]
    pub dirty_policy: DirtyPolicy,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapUiViewState {}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompositionState {
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub job_id: Option<String>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "composition_page_size")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: usize,
    /// Optional exact imported-layer source path, paged by UTF8 byte offset.
    #[serde(default)]
    pub source_page: Option<CompositionSourcePage>,
}
fn composition_page_size() -> usize {
    5
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompositionSourcePage {
    pub layer_index: usize,
    /// SHA256 of the complete source path text returned in layer provenance.
    #[schemars(length(min = 64, max = 64))]
    pub content_id: String,
    #[serde(default)]
    pub offset: u64,
    #[serde(default = "composition_source_page_size")]
    #[schemars(range(min = 4, max = 2048))]
    pub limit: u16,
}
fn composition_source_page_size() -> u16 {
    1024
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CompositionEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub operation: CompositionOperation,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum CompositionOperation {
    Begin,
    Cancel,
    Import {
        #[schemars(length(min = 1, max = 32767))]
        path: String,
    },
    ImportMany {
        #[schemars(length(min = 1, max = 16))]
        paths: Vec<String>,
    },
    Preview,
    Apply {
        #[schemars(length(min = 1, max = 256))]
        preparation_id: String,
    },
    Show,
    Fit,
    Focus {
        index: usize,
    },
    CameraSet {
        center_world: [f32; 2],
        zoom: f32,
    },
    CameraPan {
        delta_world: [f32; 2],
    },
    CameraZoom {
        zoom: f32,
        #[serde(default)]
        anchor_world: Option<[f32; 2]>,
    },
    Layers {
        #[schemars(length(min = 1, max = 64))]
        operations: Vec<CompositionLayerOperation>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum CompositionLayerOperation {
    Select {
        index: usize,
    },
    Offset {
        index: usize,
        value: [i32; 2],
    },
    Rename {
        index: usize,
        #[schemars(length(min = 1, max = 120))]
        name: String,
    },
    Remove {
        index: usize,
    },
    Reorder {
        index: usize,
        to: usize,
    },
}
fn editor_image_dimension() -> u32 {
    512
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapUiViewImage {
    #[schemars(length(min = 1, max = 256))]
    pub view_context_id: String,
    #[serde(default = "editor_image_dimension")]
    #[schemars(range(min = 1, max = 1024))]
    pub max_dimension: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapUiViewEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub operation: MapUiViewOperation,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MapUiViewOperation {
    Show,
    Hide,
    Fit,
    Select {
        #[schemars(length(min = 1, max = 52))]
        name: Option<String>,
    },
    Configure {
        configuration: MapUiViewConfiguration,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapUiViewConfiguration {
    pub screen: [u32; 2],
    #[schemars(range(min = 0.1, max = 16.0))]
    pub zoom: f32,
    pub pan_points: [f32; 2],
    pub preview_only: bool,
    pub grid: bool,
    pub snap: bool,
    pub grid_step: u32,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionGraphState {
    pub nodes: Option<GraphPage>,
    pub edges: Option<GraphPage>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphPage {
    #[schemars(length(min = 1, max = 256))]
    pub snapshot_id: String,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "graph_page_limit")]
    #[schemars(range(min = 1, max = 10))]
    pub limit: u8,
}
fn graph_page_limit() -> u8 {
    5
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphKind {
    Trigger,
    Variable,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum GraphNode {
    Identity(GraphIdentity),
    Index(GraphIndex),
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphIdentity {
    pub kind: GraphKind,
    #[schemars(length(min = 1, max = 256))]
    pub id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GraphIndex {
    #[schemars(length(min = 1, max = 256))]
    pub snapshot_id: String,
    pub index: u32,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GraphDirection {
    Upstream,
    Downstream,
    Both,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionGraphEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub operation: GraphOperation,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum GraphOperation {
    Search {
        #[schemars(length(max = 1024))]
        query: String,
    },
    Direction {
        direction: GraphDirection,
    },
    Focus {
        node: Option<GraphNode>,
    },
    Select {
        node: Option<GraphNode>,
    },
    Page {
        node_page: u32,
        edge_page: u32,
    },
    Reset,
    AutoLayout,
    Fit,
    OneToOne,
    CameraSet {
        #[schemars(range(min = 0.001, max = 2.0))]
        zoom: f32,
        pan_points: [f32; 2],
    },
    Pan {
        delta_points: [f32; 2],
    },
    Zoom {
        #[schemars(range(min = 0.001, max = 1000.0))]
        factor: f32,
        anchor_points: [f32; 2],
    },
    Show,
    Hide,
    OpenDefinition {
        node: GraphNode,
    },
    LocateSource {
        edge: GraphIndex,
    },
    Back,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StructureEdit {
    /// Application context captured using editor_get_state.
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub mode: Mode,
    pub operation: StructureOperation,
    #[serde(default)]
    pub protection_policy: crate::domains::ProtectionPolicy,
    #[serde(default)]
    pub reveal: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum StructureOperation {
    Resize {
        #[schemars(range(min = 20, max = 1004))]
        width: u16,
        #[schemars(range(min = 20, max = 1004))]
        height: u16,
        /// Position of the old projected left/top within the new map, as in the GUI.
        offset: [i32; 2],
        /// LocalSize [left,top,width,height] in projected coordinates, with engine margins.
        local: [i32; 4],
        #[schemars(range(max = 127))]
        fill_level: u8,
        /// Explicitly allow the shared planner to delete removable out-of-bounds contents.
        #[serde(default)]
        delete_outside: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirtyPolicy {
    #[default]
    Reject,
    Discard,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum DocumentOperation {
    NewBlank {
        /// Absolute game resources directory.
        #[schemars(length(min = 1, max = 32767))]
        directory: String,
        options: BlankMap,
    },
    NewRandom {
        #[schemars(length(min = 1, max = 32767))]
        directory: String,
        options: RandomMap,
    },
    Open {
        #[schemars(length(min = 1, max = 32767))]
        directory: String,
        /// Absolute disk path, or a single registered MIX member name for archive.
        #[schemars(length(min = 1, max = 32767))]
        path: String,
        /// Explicit byte source. Omitted means disk, never a missing-file fallback.
        #[serde(default)]
        source: DocumentSource,
    },
    /// Restore an editor recovery snapshot as a dirty document, preserving its original save target.
    RestoreRecovery {
        /// Absolute .yrrec path returned by editor_query.recoveries.
        #[schemars(length(min = 1, max = 32767))]
        path: String,
    },
    Reload,
    Close,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocumentSource {
    #[default]
    Disk,
    Archive,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlankMap {
    #[schemars(length(min = 1, max = 120))]
    pub title: String,
    #[serde(default)]
    #[schemars(length(max = 127))]
    pub author: String,
    pub theater: Theater,
    #[schemars(range(min = 20, max = 1004))]
    pub width: u16,
    #[schemars(range(min = 20, max = 1004))]
    pub height: u16,
    #[schemars(range(max = 127))]
    pub level: u8,
    #[schemars(range(min = 2, max = 120))]
    pub players: u8,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum Theater {
    Temperate,
    Snow,
    Urban,
    Newurban,
    Desert,
    Lunar,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RandomMap {
    #[schemars(length(min = 1, max = 120))]
    pub title: String,
    pub environment: RandomEnvironment,
    pub landscape: RandomLandscape,
    /// Size presets, 0=small through 7=maximum, as in the editor generator.
    #[schemars(range(max = 7))]
    pub width_size: u8,
    #[schemars(range(max = 7))]
    pub height_size: u8,
    #[schemars(range(min = 2, max = 120))]
    pub players: u8,
    pub seed: u16,
    #[serde(default)]
    pub parameters: RandomParameters,
    #[serde(default)]
    pub extras: RandomExtras,
    #[serde(default = "enabled")]
    pub ore: bool,
    #[serde(default = "enabled")]
    pub gems: bool,
    #[serde(default = "enabled")]
    pub tech_buildings: bool,
    #[serde(default = "enabled")]
    pub default_lighting: bool,
    #[serde(default)]
    #[schemars(range(max = 3))]
    pub time: u8,
}
fn enabled() -> bool {
    true
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RandomEnvironment {
    Temperate,
    Snow,
    Urban,
    Desert,
    Newurban,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RandomLandscape {
    Archipelago,
    Continent,
    Islands,
    InlandLakes,
    Mountainous,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RandomParameters {
    #[schemars(range(max = 100))]
    pub water: Option<u8>,
    #[schemars(range(max = 100))]
    pub ruggedness: Option<u8>,
    #[schemars(range(max = 100))]
    pub vegetation: Option<u8>,
    #[schemars(range(max = 100))]
    pub accessibility: Option<u8>,
    #[schemars(range(max = 100))]
    pub region_size: Option<u8>,
    #[schemars(range(min = 1, max = 100))]
    pub tiberium: Option<u8>,
    #[schemars(range(max = 100))]
    pub tiberium_layout: Option<u8>,
    #[schemars(range(max = 100))]
    pub urban_presence: Option<u8>,
    pub urban_enabled: Option<bool>,
    pub urban_areas: Option<bool>,
    pub fair_starts: Option<bool>,
    #[schemars(range(max = 3))]
    pub resources: Option<u8>,
    #[schemars(range(max = 100))]
    pub tech_building_amount: Option<u8>,
    #[schemars(range(max = 100))]
    pub derelict_amount: Option<u8>,
    #[schemars(range(max = 100))]
    pub damage_amount: Option<u8>,
    #[schemars(range(max = 100))]
    pub civilian_amount: Option<u8>,
    #[schemars(range(max = 100))]
    pub animal_amount: Option<u8>,
    #[schemars(range(max = 100))]
    pub wild_amount: Option<u8>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RandomExtras {
    #[serde(default)]
    #[schemars(range(max = 9))]
    pub ore_variant: u8,
    #[serde(default)]
    #[schemars(range(max = 9))]
    pub town_variant: u8,
    /// 0 for classic districts, 1 for planned street grids.
    #[serde(default)]
    #[schemars(range(max = 1))]
    pub town_style: u8,
    #[serde(default)]
    #[schemars(range(max = 5))]
    pub mood: u8,
    #[serde(default)]
    #[schemars(range(max = 2))]
    pub ruins: u8,
    #[serde(default)]
    #[schemars(range(max = 2))]
    pub countryside: u8,
    #[serde(default)]
    pub landmark: bool,
    #[serde(default)]
    pub fences: bool,
    #[serde(default)]
    #[schemars(range(max = 2))]
    pub centre_gems: u8,
    #[serde(default)]
    pub fair_tech: bool,
    #[serde(default)]
    pub roads: bool,
    #[serde(default)]
    pub base_room: bool,
    #[serde(default)]
    pub sea_access: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditApply {
    #[schemars(length(min = 1, max = 256))]
    pub plan_id: String,
    #[schemars(range(min = 1))]
    pub generation: u32,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditStatus {
    #[schemars(length(min = 1, max = 256))]
    pub plan_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorImage {
    /// Application context; a candidate uses the same context that prepared it.
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    pub candidate: Option<crate::domains::PlanIdentity>,
    /// Closed logical-cell rectangle, at most 4096 cells. Image pixels are a separate coordinate system.
    pub rectangle: [[u16; 2]; 2],
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditDiscard {
    #[schemars(length(min = 1, max = 256))]
    pub plan_id: String,
    #[schemars(range(min = 1))]
    pub generation: u32,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FilePrepare {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub operation: FileOperation,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileOperation {
    /// Current unsaved snapshot through the GUI VERA renderer; engine is explicit, preferences unchanged.
    ExportHdPreview {
        #[schemars(length(min = 1, max = 32767))]
        path: String,
        overwrite: Overwrite,
        #[schemars(length(min = 1, max = 32767))]
        engine: String,
    },
    /// Import a local image as PNG or WebP and update the resource sidecar. Bind separately.
    ImportUiPng {
        #[schemars(length(min = 1, max = 32767))]
        source: String,
    },
    SaveMap {
        #[schemars(length(min = 1, max = 32767))]
        path: String,
        overwrite: Overwrite,
    },
    /// Exact originally loaded bytes, including wrappers and unknown data; excludes unsaved edits.
    ExportLoadedOriginal {
        #[schemars(length(min = 1, max = 32767))]
        path: String,
        overwrite: Overwrite,
    },
    /// Decode the originally loaded PreviewPack to PNG; never regenerates a thumbnail.
    ExportPreviewPack {
        #[schemars(length(min = 1, max = 32767))]
        path: String,
        overwrite: Overwrite,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Overwrite {
    Deny,
    IfUnchanged,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileApply {
    #[schemars(length(min = 1, max = 256))]
    pub file_plan_id: String,
    #[schemars(range(min = 1))]
    pub generation: u32,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum EditorJob {
    Get {
        #[schemars(length(min = 1, max = 256))]
        reference: String,
    },
    Cancel {
        #[schemars(length(min = 1, max = 256))]
        reference: String,
        #[schemars(length(min = 1, max = 256))]
        request_id: String,
    },
    Release {
        #[schemars(length(min = 1, max = 256))]
        reference: String,
        #[schemars(length(min = 1, max = 256))]
        request_id: String,
    },
}
impl EditorJob {
    pub fn reference(&self) -> &str {
        match self {
            Self::Get { reference }
            | Self::Cancel { reference, .. }
            | Self::Release { reference, .. } => reference,
        }
    }
    pub fn is_get(&self) -> bool {
        matches!(self, Self::Get { .. })
    }
    pub fn with_reference(mut self, id: String) -> Self {
        match &mut self {
            Self::Get { reference }
            | Self::Cancel { reference, .. }
            | Self::Release { reference, .. } => *reference = id,
        }
        self
    }
}

/// Some clients present only root properties to the model and omit root oneOf.
/// Publish generated field hints while preserving the exact tagged-union validator.
#[derive(JsonSchema)]
#[allow(dead_code)]
struct JobFieldHints {
    /// get queries live state; cancel/release discard uncommitted work.
    op: JobOperationHint,
    #[schemars(length(min = 1, max = 256))]
    reference: String,
    /// Required for cancel/release, omitted for get. Retain exact arguments on retry.
    #[schemars(length(min = 1, max = 256))]
    request_id: Option<String>,
}
#[derive(JsonSchema)]
#[schemars(inline)]
#[serde(rename_all = "snake_case")]
#[allow(dead_code)]
enum JobOperationHint {
    Get,
    Cancel,
    Release,
}

pub fn job_schema() -> serde_json::Value {
    let mut contract = schema::<EditorJob>();
    let hints = schema::<JobFieldHints>();
    contract["properties"] = hints["properties"].clone();
    contract["required"] = hints["required"].clone();
    contract
}

pub fn schema<T: JsonSchema>() -> serde_json::Value {
    let mut schema = serde_json::to_value(schemars::schema_for!(T)).expect("typed command schema");
    // MCP tool arguments always have an object root, including tagged unions.
    schema["type"] = serde_json::json!("object");
    schema
}
