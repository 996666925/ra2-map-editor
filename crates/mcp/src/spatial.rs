//! Spatial operations expose existing authoring planners, never arbitrary scripts.
use crate::domains::FieldPatch;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum ObjectSection {
    Structures,
    Units,
    Infantry,
    Aircraft,
    Terrain,
    Smudge,
}
impl ObjectSection {
    pub fn name(self) -> &'static str {
        match self {
            Self::Structures => "Structures",
            Self::Units => "Units",
            Self::Infantry => "Infantry",
            Self::Aircraft => "Aircraft",
            Self::Terrain => "Terrain",
            Self::Smudge => "Smudge",
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObjectProperties {
    #[schemars(length(min = 1, max = 64))]
    pub type_id: Option<String>,
    #[schemars(length(min = 1, max = 64))]
    pub owner: Option<String>,
    #[schemars(range(max = 256))]
    pub health: Option<u16>,
    pub facing: Option<u8>,
    pub derelict: Option<bool>,
    pub startup_owner: Option<StartupOwner>,
    pub startup_garrison: Option<FieldPatch>,
    #[serde(default)]
    #[schemars(length(max = 16))]
    pub fields: Vec<ObjectField>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum StartupOwner {
    Set {
        #[schemars(range(max = 119))]
        slot: u8,
    },
    Clear,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObjectField {
    #[schemars(range(max = 16))]
    pub index: u8,
    #[schemars(length(min = 1, max = 256))]
    pub value: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ObjectOperation {
    /// Paint in path order with GUI cell interpolation, visited-cell and footprint
    /// deduplication. At most 4096 interpolated samples, including repeated cells.
    Brush {
        section: ObjectSection,
        #[schemars(length(min = 1, max = 64))]
        type_id: String,
        #[schemars(length(min = 1, max = 256))]
        path: Vec<[u16; 2]>,
        #[serde(default = "neutral")]
        #[schemars(length(min = 1, max = 64))]
        owner: String,
        #[serde(default)]
        properties: ObjectProperties,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Place exactly count objects within the frozen scope, preserving occupied cells.
    Scatter {
        section: ObjectSection,
        #[schemars(length(min = 1, max = 32))]
        types: Vec<String>,
        #[schemars(range(min = 1, max = 1000))]
        count: u16,
        seed: u64,
        #[serde(default = "one")]
        #[schemars(range(min = 1, max = 32))]
        spacing: u16,
        #[serde(default = "neutral")]
        #[schemars(length(min = 1, max = 64))]
        owner: String,
        #[serde(default)]
        properties: ObjectProperties,
        #[serde(default)]
        #[schemars(length(max = 4096))]
        avoid: Vec<[u16; 2]>,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    Place {
        section: ObjectSection,
        #[schemars(length(min = 1, max = 64))]
        type_id: String,
        cell: [u16; 2],
        #[serde(default = "neutral")]
        #[schemars(length(min = 1, max = 64))]
        owner: String,
        #[schemars(length(min = 1, max = 64))]
        alias: Option<String>,
        #[serde(default)]
        properties: ObjectProperties,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
        #[schemars(length(min = 1, max = 64))]
        mirror_alias: Option<String>,
    },
    Patch {
        /// Decimal object identity from editor_query, or @alias created earlier in this batch.
        #[schemars(length(min = 1, max = 64))]
        object_id: String,
        properties: ObjectProperties,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    Move {
        #[schemars(length(min = 1, max = 1000))]
        objects: Vec<String>,
        delta: [i16; 2],
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(length(max = 1000))]
        counterpart_mapping: Vec<ObjectIdentityPair>,
    },
    Copy {
        #[schemars(length(min = 1, max = 64))]
        object_id: String,
        cell: [u16; 2],
        #[schemars(length(min = 1, max = 64))]
        alias: Option<String>,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
        #[schemars(length(min = 1, max = 64))]
        mirror_alias: Option<String>,
    },
    Delete {
        #[schemars(length(min = 1, max = 1000))]
        objects: Vec<String>,
        /// Explicitly retain references (UI semantics) or reject referenced waypoints/units.
        reference_policy: ObjectReferencePolicy,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        #[schemars(length(max = 1000))]
        counterpart_mapping: Vec<ObjectIdentityPair>,
    },
    Waypoint {
        #[schemars(range(max = 18277))]
        index: u32,
        cell: [u16; 2],
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
        #[schemars(range(max = 18277))]
        mirror_index: Option<u32>,
    },
    RenumberWaypoint {
        #[schemars(length(min = 1, max = 64))]
        object_id: String,
        #[schemars(range(max = 18277))]
        index: u32,
        reference_policy: ObjectReferencePolicy,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ObjectIdentityPair {
    #[schemars(length(min = 1, max = 64))]
    pub object_id: String,
    #[schemars(length(min = 1, max = 64))]
    pub counterpart_id: String,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObjectReferencePolicy {
    Reject,
    Retain,
}
fn neutral() -> String {
    "Neutral".into()
}
fn one() -> u16 {
    1
}
fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HeightMode {
    Raise,
    Lower,
    Set,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    Ore,
    Gems,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub enum ResourceQuantity {
    Count {
        #[schemars(range(min = 1, max = 1000))]
        count: u16,
    },
    Density {
        /// Floor(eligible_cells * percent / 100), after all exclusions. Maximum 1000 cells.
        #[schemars(range(max = 100))]
        percent: u8,
    },
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResourceDistribution {
    #[default]
    Compact,
    Uniform,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResourceReplace {
    #[default]
    EmptyOnly,
    /// Empty cells or registered overlays whose loaded Rules metadata has Tiberium=yes.
    ResourcesOnly,
}
fn resource_seed() -> u64 {
    1
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum TerrainOperation {
    /// Compile the exact actual GUI terrain-path draft, including accepted road
    /// routing. Read both identities from editor_map_view_state.terrain_path.draft.
    PathDraft {
        #[schemars(length(min = 1, max = 256))]
        source_draft_id: String,
        #[schemars(length(min = 64, max = 64))]
        source_content_id: String,
    },
    /// Seeded resource placement within the frozen scope; insufficient capacity rejects the batch.
    Resources {
        resource: ResourceKind,
        quantity: ResourceQuantity,
        #[serde(default = "resource_seed")]
        seed: u64,
        #[serde(default)]
        distribution: ResourceDistribution,
        #[serde(default)]
        #[schemars(length(max = 4096))]
        avoid: Vec<[u16; 2]>,
        #[serde(default)]
        replace: ResourceReplace,
    },
    Tunnel {
        /// Optional exact GUI draft identity from editor_map_view_state.tunnel.draft.id.
        /// All route/configuration fields must match that draft. Successful publication
        /// clears only the still-unchanged original draft; ordinary routes omit this.
        #[schemars(length(min = 1, max = 256))]
        source_draft_id: Option<String>,
        #[schemars(length(min = 2, max = 100))]
        path: Vec<[u16; 2]>,
        #[schemars(length(min = 1, max = 64))]
        replace_key: Option<String>,
        #[schemars(range(max = 7))]
        exit_facing: u8,
        #[serde(default = "yes")]
        auto_art: bool,
        art_family: Option<u16>,
    },
    TunnelFacing {
        #[schemars(length(min = 1, max = 64))]
        key: String,
        #[schemars(range(max = 7))]
        exit_facing: u8,
        #[serde(default = "yes")]
        auto_art: bool,
        art_family: Option<u16>,
    },
    TunnelDelete {
        #[schemars(length(min = 1, max = 64))]
        key: String,
        #[serde(default)]
        reciprocal: bool,
    },
    /// Paint flat ground cells in the frozen scope. Use this for rectangles,
    /// quadrants or other bounded regions. AutoLAT may also change neighboring
    /// transition cells, subject to scope_policy and mission protection.
    Ground {
        /// Legacy raw material ID. Supply exactly one of material and material_ref.
        material: Option<i32>,
        #[schemars(length(min = 1, max = 512))]
        material_ref: Option<String>,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Flood the seed's connected ground group using the GUI fill planner.
    /// The frozen scope does NOT clip the flood; a uniform map can select the
    /// entire map. Strict scope rejects outside changes without applying them.
    /// Use Ground to paint a rectangle or quadrant. Use scope_policy=expand only
    /// when the full connected region is intended. AutoLAT may affect edges.
    GroundFill {
        seed: [u16; 2],
        material: Option<i32>,
        #[schemars(length(min = 1, max = 512))]
        material_ref: Option<String>,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Place an exact terrain template. For a new cliff or plateau, prefer Plateau or
    /// CliffPolyline so the GUI planner chooses complete cliff pieces and corners.
    Stamp {
        /// Supply tile_id or template_ref, never both. References bind the resource snapshot.
        tile_id: Option<u16>,
        #[schemars(length(min = 1, max = 512))]
        template_ref: Option<String>,
        variant: Option<u8>,
        /// Selected anchor subtile; cell is its map position, not necessarily the template origin.
        /// With template_ref, omission chooses the default valid anchor from terrain_details.
        subtile: Option<u8>,
        cell: [u16; 2],
        #[serde(default = "yes")]
        whole_template: bool,
        #[schemars(range(max = 127))]
        base_level: Option<u8>,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Change existing ground elevation. To create enclosed cliff high ground,
    /// use Plateau or one closed CliffPolyline; both already fill the interior.
    Height {
        mode: HeightMode,
        change: HeightChange,
        #[serde(default)]
        smooth: bool,
        #[serde(default = "yes")]
        auto_lat: bool,
        origin: Option<[u16; 2]>,
        #[serde(default)]
        connected: bool,
        #[serde(default)]
        steep: bool,
        #[serde(default)]
        vertices: bool,
        #[serde(default)]
        force: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Fill heights within existing cliff boundaries, preserving terrain art.
    /// Use for standalone height edits or repairs, not as a second step after
    /// Plateau or a closed CliffPolyline, which already fill their interiors.
    HeightFill {
        seed: [u16; 2],
        #[schemars(range(max = 127))]
        level: u8,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Repair cliff heights relative to the supplied base tier.
    CliffHeightRepair {
        #[schemars(range(max = 127))]
        base: u8,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// 高地/高台：按区域一次生成完整悬崖边和内部高地。Create or extend a plateau
    /// from the frozen scope's FULL INTERIOR area, not just its perimeter.
    /// The GUI planner builds connected cliff edges and sets the interior to base+4
    /// in the same operation. No separate Height or HeightFill step is needed.
    Plateau {
        /// Low-ground tier, not the desired top height. The plateau top is base+4.
        #[schemars(range(max = 123))]
        base: u8,
        /// false creates/extends high ground; true cuts an existing plateau.
        #[serde(default)]
        cut: bool,
        /// Explicit frozen axes; active symmetry supports raised plateaus only.
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Cut a rectangular edge from an existing plateau. Uses the GUI's picked-tier inference.
    /// Omitted base selects the lowest wall tier, then the terrace at start.
    PlateauCutRectangle {
        start: [u16; 2],
        end: [u16; 2],
        #[schemars(range(max = 123))]
        base: Option<u8>,
    },
    /// Cut an existing connected plateau at the first wall crossed by this line.
    /// Target is clamped to the selected wall's base..base+3, as in the GUI.
    CliffCutLine {
        start: [u16; 2],
        end: [u16; 2],
        side: CliffCutSide,
        #[schemars(range(max = 127))]
        target: Option<u8>,
    },
    /// 悬崖轮廓：一次生成崖边及封闭区域的高度。For outline-based high ground, send
    /// ONE CLOSED path with the high side facing inward. It builds the cliff edges
    /// and fills the whole interior to base+4; do not split the loop into open edges
    /// followed by Height or HeightFill. A closed outward high side makes a pit at
    /// base-4. An OPEN path draws only the cliff edge and does not fill either side.
    /// Open paths and pits can use explicit symmetry only through a terrain_path draft.
    CliffPolyline {
        /// Ordered logical-cell vertices. Repeat the first vertex as the final vertex
        /// to close the contour; otherwise it is an open edge, even if endpoints are near.
        #[schemars(length(min = 2, max = 256))]
        path: Vec<[u16; 2]>,
        /// Exterior ground height. A raised closed contour fills to base+4;
        /// a pit fills to base-4. The exterior beside a closed contour must match base.
        #[schemars(range(max = 123))]
        base: u8,
        /// High side along the directed path on the isometric canvas. For
        /// [[40,40],[64,40],[64,64],[40,64],[40,40]], false raises the interior;
        /// true makes a pit. Reverse the path and invert this flag for the same result.
        high_left: bool,
        /// Explicit symmetry directly supports closed raised contours; open paths and pits use terrain_path drafts.
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Repair broken cliff edges in the current scope using the GUI planner.
    CliffRepair,
    /// Open or widen a native entrance along an existing cliff.
    Ramp {
        start: [u16; 2],
        end: [u16; 2],
        #[schemars(range(max = 123))]
        base: u8,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Grade a strip between two landings. Omit either level to sample the
    /// ground. The shoulders may extend beyond the strip's width.
    GradedRamp {
        start: [u16; 2],
        end: [u16; 2],
        #[schemars(range(min = 1, max = 50))]
        width: u16,
        #[schemars(range(max = 127))]
        start_level: Option<u8>,
        #[schemars(range(max = 127))]
        end_level: Option<u8>,
        #[serde(default)]
        steep: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    Bridge {
        start: [u16; 2],
        end: [u16; 2],
        kind: BridgeKind,
        #[serde(default)]
        repair_huts: bool,
        /// Store this high bridge and its huts as VERA span rows. Enable for both decks of a crossing.
        #[serde(default)]
        multilevel: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    BridgeErase {
        cell: [u16; 2],
    },
    Road {
        #[schemars(length(min = 2, max = 256))]
        path: Vec<[u16; 2]>,
        style: RoadStyle,
        #[serde(default)]
        cut: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// One ordinary GUI road gesture, including endpoint axis locking.
    /// Road removal always locks to an axis, matching the GUI planner.
    RoadSegment {
        start: [u16; 2],
        end: [u16; 2],
        style: RoadStyle,
        #[serde(default)]
        cut: bool,
        #[serde(default)]
        axis_lock: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    Water {
        #[serde(default)]
        cut: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Close a click-authored polygon and fit the same complete shores as the GUI.
    WaterPolyline {
        #[schemars(length(min = 3, max = 256))]
        path: Vec<[u16; 2]>,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    /// Close a sampled outline, using the GUI's bounded shoreline fitting.
    WaterOutline {
        #[schemars(length(min = 3, max = 4096))]
        path: Vec<[u16; 2]>,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    ShoreRepair {
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    CoastalCliff,
    Ice {
        #[serde(default = "yes")]
        mark_growth: bool,
        #[serde(default = "yes")]
        soften_shore: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    IceGrowth {
        enabled: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    Overlay {
        #[schemars(length(min = 1, max = 64))]
        type_id: String,
        frame: u8,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    RemoveOverlays {
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
    Erase {
        layers: EraseLayers,
        #[serde(default = "yes")]
        auto_walls: bool,
        #[serde(default)]
        symmetry: Option<crate::contracts::SymmetryConfiguration>,
    },
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EraseLayers {
    #[serde(default)]
    pub overlays: bool,
    #[serde(default)]
    pub terrain: bool,
    #[serde(default)]
    pub height: bool,
    #[serde(default)]
    pub objects: bool,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BridgeKind {
    Concrete,
    Wood,
    LowConcrete,
    LowWood,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoadStyle {
    Paved,
    Dirt,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CliffCutSide {
    Left,
    Right,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum HeightChange {
    Step {
        #[schemars(range(min = 1, max = 127))]
        steps: u8,
    },
    To {
        #[schemars(range(max = 127))]
        level: u8,
    },
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionLayers {
    #[serde(default)]
    pub terrain: bool,
    #[serde(default)]
    pub overlays: bool,
    #[serde(default)]
    pub structures: bool,
    #[serde(default)]
    pub units: bool,
    #[serde(default)]
    pub infantry: bool,
    #[serde(default)]
    pub aircraft: bool,
    #[serde(default)]
    pub trees: bool,
    #[serde(default)]
    pub smudges: bool,
    #[serde(default)]
    pub waypoints: bool,
    #[serde(default)]
    pub cell_tags: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum RegionOperation {
    /// Paste the identified GUI clipboard through the same validated region transfer.
    Paste {
        #[schemars(length(min = 64, max = 64))]
        content_id: String,
        anchor: [u16; 2],
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    /// Copy the frozen layers through the actual GUI reflection/template mapping.
    Mirror {
        axis: crate::contracts::SymmetryAxis,
        offset: i16,
        layers: RegionLayers,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    Copy {
        anchor: [u16; 2],
        layers: RegionLayers,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    Move {
        anchor: [u16; 2],
        layers: RegionLayers,
        #[serde(default)]
        allow_overlap: bool,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    Delete {
        layers: RegionLayers,
        #[serde(default = "yes")]
        auto_lat: bool,
        #[serde(default = "yes")]
        auto_walls: bool,
    },
    IceGrowth {
        enabled: bool,
    },
}
