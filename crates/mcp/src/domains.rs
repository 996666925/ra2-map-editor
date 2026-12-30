//! Concrete domain contracts, generated with the SDK schema library.
use crate::Mode;
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditRequest<T> {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub mode: Mode,
    #[schemars(length(min = 1, max = 64))]
    pub operations: Vec<T>,
    pub parent: Option<PlanIdentity>,
    #[schemars(length(max = 120))]
    pub label: Option<String>,
    #[serde(default)]
    pub scope_policy: ScopePolicy,
    #[serde(default)]
    pub protection_policy: ProtectionPolicy,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScopePolicy {
    #[default]
    Strict,
    Expand,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProtectionPolicy {
    #[default]
    PreserveMission,
    AllowMission,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanIdentity {
    #[schemars(length(min = 1, max = 256))]
    pub plan_id: String,
    #[schemars(range(min = 1))]
    pub generation: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldPatch {
    Set {
        #[schemars(length(max = 4096))]
        value: String,
    },
    Inherit,
}
impl FieldPatch {
    pub fn value(&self) -> Option<&str> {
        match self {
            Self::Set { value } => Some(value),
            Self::Inherit => None,
        }
    }
}

/// Resolve only within the request's validated document context/candidate.
/// The source digest binds the original baseline, not a reopened document instance.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IniEntryTarget {
    #[schemars(length(min = 64, max = 64))]
    pub source_sha256: String,
    #[schemars(length(min = 1, max = 64))]
    pub section: String,
    #[schemars(length(min = 1, max = 64))]
    pub key: String,
    pub entry: IniEntryIdentity,
}

/// Source line numbers are zero-based. Pending identities refer to fields
/// added to the current document/candidate, rather than appended source lines.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IniEntryIdentity {
    Line { line: usize },
    Pending,
}

/// Exact bytes, with no implicit text decoding or encoding conversion.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum IniBytePatch {
    Set {
        #[schemars(length(max = 480))]
        bytes: Vec<u8>,
    },
    Delete,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IniExpected {
    Missing,
    /// The raw physical value, including an explicitly empty value.
    Bytes {
        #[schemars(length(max = 480))]
        bytes: Vec<u8>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum SettingsOperation {
    RoomOption {
        key: RoomOptionKey,
        /// Defaults or forced lobby locks.
        target: RoomOptionTarget,
        /// Semantic value; null restores inheritance. Boolean values are 0/1.
        value: Option<i32>,
    },
    Players {
        #[schemars(range(min = 2, max = 120))]
        count: u8,
    },
    Information {
        section: InformationSection,
        #[schemars(length(min = 1, max = 256))]
        key: String,
        value: FieldPatch,
    },
    Production {
        #[schemars(length(max = 9))]
        disabled: Vec<ProductionRestriction>,
    },
    Rename {
        #[schemars(length(min = 1, max = 120))]
        title: String,
    },
    Author {
        #[schemars(length(max = 127))]
        author: String,
    },
    StartingBases {
        enabled: bool,
    },
    Lighting {
        key: LightingKey,
        value: FieldPatch,
    },
    Crate {
        key: CrateKey,
        value: FieldPatch,
    },
    /// Explicit advanced INI edit. Protected structure fields remain unavailable.
    Ini {
        #[schemars(length(min = 1, max = 256))]
        section: String,
        #[schemars(length(min = 1, max = 256))]
        key: String,
        value: FieldPatch,
        /// Optional compare-and-set on the physical value selected by the
        /// existing section/key operation, before this operation is evaluated.
        #[serde(default)]
        expected: Option<IniExpected>,
    },
    /// Replace/delete only the selected physical field; duplicate neighbours
    /// remain intact. Query ini_entries and supply its exact raw_bytes.
    IniEntry {
        target: IniEntryTarget,
        value: IniBytePatch,
        #[schemars(length(max = 480))]
        expected: Vec<u8>,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RoomOptionTarget {
    Default,
    Forced,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum RoomOptionKey {
    GameSpeed,
    Credits,
    UnitCount,
    TechLevel,
    ShortGame,
    Bases,
    BridgeDestroy,
    Superweapons,
    BuildOffAlly,
    Crates,
    MCVRedeploy,
    FogOfWar,
    MultiEngineer,
    HarvesterTruce,
    AlliesAllowed,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum InformationSection {
    AudioVisual,
    Basic,
    General,
    Map,
    SpecialFlags,
    MultiplayerDialogSettings,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProductionRestriction {
    Air,
    Naval,
    Land,
    Infantry,
    Buildings,
    Defenses,
    SuperweaponBuildings,
    Spies,
    StolenTech,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum LightingKey {
    Ambient,
    Red,
    Green,
    Blue,
    Ground,
    Level,
    IonAmbient,
    IonRed,
    IonGreen,
    IonBlue,
    IonGround,
    IonLevel,
    DominatorAmbient,
    DominatorRed,
    DominatorGreen,
    DominatorBlue,
    DominatorGround,
    DominatorLevel,
    DominatorAmbientChangeRate,
    NukeAmbientChangeRate,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum CrateKey {
    CrateMinimum,
    CrateMaximum,
    CrateRegen,
    CrateRadius,
    SoloCrateMoney,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MissionKind {
    Basic,
    House,
    Trigger,
    Tag,
    CellTag,
    TaskForce,
    Script,
    Team,
    Variable,
    AiTrigger,
    Global,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MissionOperation {
    /// Create a related definition and replace exactly one schema reference slot.
    InlineCreate {
        slot: MissionSlot,
        definition: InlineDefinition,
    },
    /// Editor-only colors; null clears the color and preserves opaque metadata.
    TriggerColor {
        #[schemars(length(min = 1, max = 1000))]
        triggers: Vec<String>,
        color: Option<TriggerColor>,
    },
    /// Import a versioned .r2logic package. Query mission_package_preview first.
    PackageImport {
        #[schemars(length(min = 1, max = 5592408))]
        package_base64: String,
        #[schemars(length(max = 4096))]
        remaps: Vec<MissionPackageRemap>,
    },
    /// Resolve once on the application worker; retained candidates never reread this file.
    PackageImportTemplate {
        #[schemars(length(min = 1, max = 100))]
        id: String,
        #[schemars(length(min = 64, max = 64))]
        expected_package_sha256: String,
        #[schemars(length(max = 4096))]
        remaps: Vec<MissionPackageRemap>,
    },
    BaseAppend {
        #[schemars(length(min = 1, max = 23))]
        house: String,
        #[schemars(length(min = 1, max = 64))]
        building: String,
        cell: [u16; 2],
    },
    BaseMove {
        #[schemars(length(min = 1, max = 23))]
        house: String,
        #[schemars(range(max = 9999))]
        index: u16,
        cell: [u16; 2],
    },
    BaseDelete {
        #[schemars(length(min = 1, max = 23))]
        house: String,
        #[schemars(range(max = 9999))]
        index: u16,
    },
    BaseReorder {
        #[schemars(length(min = 1, max = 23))]
        house: String,
        #[schemars(range(max = 9999))]
        from: u16,
        #[schemars(range(max = 9999))]
        to: u16,
    },
    BaseRebuild {
        #[schemars(length(min = 1, max = 23))]
        house: String,
        #[schemars(range(max = 9999))]
        index: u16,
        enabled: bool,
    },
    BaseImport {
        #[schemars(length(min = 1, max = 23))]
        house: String,
    },
    InstructionRows {
        kind: InstructionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        edit: InstructionEdit,
    },
    /// Edit an existing zero-based row. Use instruction_rows.insert before setting a missing row.
    /// Script jump operands keep the engine's one-based row numbers.
    InstructionSet {
        kind: InstructionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        #[schemars(range(max = 49))]
        index: u8,
        instruction: Instruction,
    },
    Create {
        kind: MissionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        #[schemars(length(min = 1, max = 23))]
        owner: String,
        cell: Option<[u16; 2]>,
    },
    Patch {
        kind: MissionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        #[schemars(length(min = 1, max = 128))]
        fields: Vec<MissionField>,
    },
    Delete {
        kind: MissionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        reference_policy: RejectReferences,
    },
    Rename {
        kind: MissionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        #[schemars(length(min = 3, max = 23))]
        new_id: String,
    },
    Copy {
        kind: MissionKind,
        #[schemars(length(min = 1, max = 23))]
        id: String,
        #[schemars(length(min = 3, max = 23))]
        new_id: String,
        dependencies: bool,
    },
    TriggerTemplate {
        template: TriggerTemplate,
    },
    TriggerBatch {
        #[schemars(length(min = 1, max = 1000))]
        triggers: Vec<String>,
        owner: Option<String>,
        enabled: Option<bool>,
        difficulties: Option<[bool; 3]>,
        group: Option<String>,
    },
    TriggerDuplicate {
        id: String,
        dependencies: bool,
        difficulty: Option<Difficulty>,
    },
    TriggerDelete {
        id: String,
    },
    Bind {
        tag: String,
        cell: [u16; 2],
        object_ref: Option<u64>,
        replace: bool,
    },
    RowInsert {
        trigger: String,
        list: TriggerList,
        #[schemars(range(max = 40))]
        index: u8,
        opcode: i32,
    },
    RowDelete {
        trigger: String,
        list: TriggerList,
        #[schemars(range(max = 39))]
        index: u8,
    },
    RowMove {
        trigger: String,
        list: TriggerList,
        #[schemars(range(max = 39))]
        from: u8,
        #[schemars(range(max = 39))]
        to: u8,
    },
    RowParameter {
        trigger: String,
        list: TriggerList,
        #[schemars(range(max = 39))]
        row: u8,
        #[schemars(range(max = 7))]
        index: u8,
        #[schemars(length(max = 256))]
        value: String,
    },
    Reinforcement {
        name: String,
        owner: String,
        #[schemars(range(max = 143165576))]
        seconds: u32,
        team: Option<String>,
        #[schemars(range(max = 18277))]
        waypoint: u32,
        #[schemars(length(max = 64))]
        members: Vec<ForceMember>,
        script: Option<String>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionSlot {
    pub source_kind: MissionKind,
    #[schemars(length(min = 1, max = 23))]
    pub source_id: String,
    /// Team: Script/TaskForce/Tag; Tag: Trigger; Trigger: Events/Actions.
    #[schemars(length(min = 1, max = 32))]
    pub field: String,
    #[schemars(range(max = 39))]
    pub row: Option<u8>,
    /// CSV column including opcode/parameter type. Direct Team fields use 0; Tag.Trigger uses 2.
    #[schemars(range(max = 7))]
    pub index: u8,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InlineKind {
    Script,
    TaskForce,
    Team,
    Trigger,
    Tag,
    Variable,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InlineDefinition {
    pub kind: InlineKind,
    #[schemars(length(min = 1, max = 120))]
    pub name: String,
    #[schemars(length(min = 1, max = 23))]
    pub owner: String,
    pub script: Option<String>,
    pub task_force: Option<String>,
    pub trigger: Option<String>,
    /// Required for TaskForce or Team without a selected task_force; must use a real type ID.
    pub member: Option<ForceMember>,
    /// Required for Script/Team; existing waypoint index, not a cell or letter token.
    #[schemars(range(max = 18277))]
    pub waypoint: Option<u32>,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum TriggerColor {
    Teal,
    Green,
    #[serde(rename = "Dark Green")]
    DarkGreen,
    #[serde(rename = "Lime Green")]
    LimeGreen,
    Yellow,
    Orange,
    Red,
    #[serde(rename = "Blood Red")]
    BloodRed,
    Pink,
    Cherry,
    Purple,
    #[serde(rename = "Sky Blue")]
    SkyBlue,
    Blue,
    Brown,
    Metalic,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PackageReferenceKind {
    Mission {
        category: MissionKind,
    },
    Waypoint {
        letters: bool,
    },
    Country,
    Type {
        #[schemars(length(min = 1, max = 64))]
        registry: String,
    },
    Resource {
        #[schemars(length(min = 1, max = 64))]
        name: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionPackageReference {
    pub reference: PackageReferenceKind,
    #[schemars(length(min = 1, max = 256))]
    pub id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionPackageRemap {
    pub source: MissionPackageReference,
    #[schemars(length(min = 1, max = 256))]
    pub target: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstructionKind {
    TaskForce,
    Script,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum InstructionEdit {
    Insert {
        #[schemars(range(max = 49))]
        index: u8,
    },
    Copy {
        #[schemars(range(max = 49))]
        index: u8,
    },
    Delete {
        #[schemars(range(max = 49))]
        index: u8,
    },
    Move {
        #[schemars(range(max = 49))]
        from: u8,
        #[schemars(range(max = 49))]
        to: u8,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Instruction {
    Force {
        #[schemars(range(min = 1, max = 1000))]
        count: u32,
        #[schemars(length(min = 1, max = 64))]
        type_id: String,
    },
    Script {
        opcode: i32,
        parameter: i32,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RejectReferences {
    Reject,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MissionField {
    #[schemars(length(min = 1, max = 256))]
    pub key: String,
    pub value: FieldPatch,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerTemplate {
    Empty,
    TimedVictory,
    Reinforcement,
    EnterCell,
    Destroyed,
    LocalVariable,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TriggerList {
    Events,
    Actions,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Difficulty {
    Easy,
    Normal,
    Hard,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ForceMember {
    #[schemars(range(min = 1, max = 1000))]
    pub count: u32,
    #[schemars(length(min = 1, max = 24))]
    pub type_id: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditorQuery {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    pub query: Query,
    pub candidate: Option<PlanIdentity>,
    #[serde(default)]
    pub offset: u32,
    #[serde(default = "page_limit")]
    #[schemars(range(min = 1, max = 100))]
    pub limit: u8,
}

/// Page cells from the current map or from one exact prepared spatial candidate.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapInspect {
    #[schemars(length(min = 1, max = 256))]
    pub context_ref: String,
    #[serde(default)]
    pub offset: u32,
    pub candidate: Option<PlanIdentity>,
}
fn page_limit() -> u8 {
    50
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Query {
    /// Actual logical-cell reflection. Invalid/outside destinations report unavailable.
    SymmetryMapping {
        axis: crate::contracts::SymmetryAxis,
        offset: i16,
        #[schemars(length(min = 1, max = 4096))]
        cells: Vec<[u16; 2]>,
    },
    /// Application query; context_id is an application_context_id and no map is required.
    Recoveries,
    RoomOptions,
    Tunnels,
    TunnelArtFamilies,
    MapUiTree,
    /// Actual published Image/Button resources, including their current source.
    MapUiArt,
    /// Exact explicit boxes in logical game pixels. Natural sizes/child positions report unavailable.
    MapUiGeometry {
        screen: MapUiScreen,
    },
    InformationFields,
    Production,
    BaseNodes {
        #[schemars(length(min = 1, max = 23))]
        house: String,
    },
    ScriptOpcodes,
    ObjectTypes {
        section: Option<crate::spatial::ObjectSection>,
        #[schemars(length(max = 256))]
        filter: Option<String>,
    },
    ObjectProperties {
        #[schemars(length(min = 1, max = 64))]
        object_id: String,
    },
    TerrainTemplates {
        tile_id: Option<u16>,
        #[schemars(length(max = 256))]
        filter: Option<String>,
    },
    TerrainMaterials,
    /// Current-resource terrain discovery. Page by catalog_ref; templates are complete, not subtiles.
    TerrainCatalog {
        #[serde(default)]
        view: TerrainCatalogView,
        category: Option<TerrainCategory>,
        group_id: Option<u16>,
        for_operation: Option<TerrainUse>,
        #[schemars(length(max = 256))]
        filter: Option<String>,
        #[schemars(length(min = 1, max = 512))]
        catalog_ref: Option<String>,
    },
    /// Geometry, anchors and supported uses for one returned material_ref or template_ref.
    TerrainDetails {
        #[schemars(length(min = 1, max = 512))]
        reference: String,
    },
    /// Numbered PNG. Appearance shows artwork; geometry shows logical cells, holes, heights and the anchor.
    TerrainAtlas {
        #[schemars(length(min = 1, max = 24))]
        references: Vec<String>,
        #[serde(default)]
        mode: TerrainAtlasMode,
    },
    OverlayTypes {
        #[schemars(length(max = 256))]
        filter: Option<String>,
    },
    MapSettings,
    MissionDefinitions {
        category: MissionKind,
        #[schemars(length(max = 256))]
        filter: Option<String>,
    },
    MissionFields {
        category: MissionKind,
        id: String,
    },
    MissionReferences {
        category: Option<MissionKind>,
        id: Option<String>,
    },
    MissionDiagnostics,
    /// Exact color names and RGB swatches accepted by trigger_color.
    TriggerColors,
    TriggerMarkers {
        #[schemars(length(max = 23))]
        trigger: Option<String>,
    },
    /// Export exact package bytes as ordered base64 chunks (32768 characters per item).
    /// Concatenate data_base64 fields in chunk order before preview/import or writing .r2logic.
    MissionPackageExport {
        #[schemars(length(min = 1, max = 23))]
        trigger: String,
    },
    /// Read-only dependency resolution and deterministic allocation; never imports.
    MissionPackagePreview {
        #[schemars(length(min = 1, max = 5592408))]
        package_base64: String,
        #[schemars(length(max = 4096))]
        remaps: Vec<MissionPackageRemap>,
    },
    MissionTemplatePreview {
        #[schemars(length(min = 1, max = 100))]
        id: String,
        #[schemars(length(min = 64, max = 64))]
        expected_package_sha256: String,
        #[schemars(length(max = 4096))]
        remaps: Vec<MissionPackageRemap>,
    },
    MissionOpcodes {
        list: TriggerList,
    },
    Objects {
        section: Option<String>,
        type_id: Option<String>,
    },
    IniSections,
    IniFields {
        section: String,
    },
    /// Complete physical field stream, including duplicate keys in all dialects.
    IniEntries {
        section: String,
    },
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainCatalogView {
    #[default]
    Summary,
    Groups,
    Materials,
    Templates,
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainAtlasMode {
    #[default]
    Appearance,
    Geometry,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainCategory {
    Ground,
    Cliff,
    Ramp,
    Road,
    Water,
    Shore,
    Bridge,
    Tunnel,
    Other,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TerrainUse {
    Ground,
    GroundFill,
    Stamp,
    Road,
    RoadSegment,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum MapUiOperation {
    /// Bind an actually loaded UiArt name; null restores inheritance.
    ArtReference {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(length(min = 1, max = 256))]
        resource: Option<String>,
    },
    /// Pointer-equivalent movement. Unmoved axes are preserved; null grid disables snap.
    Drag {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(range(min=-8192,max=8192))]
        dx: i32,
        #[schemars(range(min=-8192,max=8192))]
        dy: i32,
        grid: Option<MapUiGrid>,
    },
    /// Uses explicit Width/Height and the GUI resize kernel, including size limits.
    Resize {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        screen: MapUiScreen,
        handle: MapUiHandle,
        #[schemars(range(min=-8192,max=8192))]
        dx: i32,
        #[schemars(range(min=-8192,max=8192))]
        dy: i32,
        grid: Option<MapUiGrid>,
    },
    /// Preserve exact rectangle while changing the root Hold anchor.
    Reanchor {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        screen: MapUiScreen,
        anchor: MapUiAnchor,
    },
    /// Align roots to the selected bounding box. Requires explicit dimensions.
    Align {
        #[schemars(length(min = 2, max = 128))]
        names: Vec<String>,
        screen: MapUiScreen,
        alignment: MapUiAlignment,
    },
    /// Equal nonnegative gaps, stable position sort, endpoints fixed.
    Distribute {
        #[schemars(length(min = 3, max = 128))]
        names: Vec<String>,
        screen: MapUiScreen,
        axis: MapUiAxis,
    },
    Template {
        template: MapUiTemplate,
        #[schemars(length(min = 1, max = 52))]
        name: String,
    },
    Nudge {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(range(min=-8192,max=8192))]
        dx: i32,
        #[schemars(range(min=-8192,max=8192))]
        dy: i32,
    },
    Create {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        kind: MapUiKind,
        #[schemars(length(min = 1, max = 52))]
        parent: Option<String>,
        /// Prefer typed layout for anchors/coordinates/sizes. Other fields retain INI spellings.
        layout: Option<MapUiLayout>,
        #[serde(default)]
        #[schemars(length(max = 64))]
        fields: Vec<MissionField>,
    },
    /// Set explicit layout values. Hold changes offset interpretation; use reanchor to preserve the rectangle.
    Layout {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        layout: MapUiLayout,
    },
    Patch {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(length(min = 1, max = 64))]
        fields: Vec<MissionField>,
    },
    Rename {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(length(min = 1, max = 52))]
        new_name: String,
    },
    Clone {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(length(min = 1, max = 52))]
        new_name: String,
    },
    Delete {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[serde(default)]
        subtree: bool,
    },
    Move {
        #[schemars(length(min = 1, max = 52))]
        name: String,
        #[schemars(length(min = 1, max = 52))]
        parent: Option<String>,
        /// Insert before this sibling. Omit to append in the destination parent.
        #[schemars(length(min = 1, max = 52))]
        before: Option<String>,
    },
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapUiScreen {
    #[schemars(range(min = 320, max = 7680))]
    pub width: u32,
    #[schemars(range(min = 200, max = 4320))]
    pub height: u32,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MapUiLayout {
    /// Actual engine Hold anchor. The generic INI key is Hold, never Anchor.
    pub hold: Option<MapUiAnchor>,
    #[schemars(range(min=-8192,max=8192))]
    pub x: Option<i32>,
    #[schemars(range(min=-8192,max=8192))]
    pub y: Option<i32>,
    #[schemars(range(min = 1, max = 8192))]
    pub width: Option<u32>,
    #[schemars(range(min = 1, max = 8192))]
    pub height: Option<u32>,
}
impl MapUiScreen {
    pub fn pixels(self) -> [u32; 2] {
        [self.width, self.height]
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapUiGrid {
    Px4,
    Px8,
    Px16,
}
impl MapUiGrid {
    pub fn pixels(self) -> u8 {
        match self {
            Self::Px4 => 4,
            Self::Px8 => 8,
            Self::Px16 => 16,
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapUiHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}
impl MapUiHandle {
    pub fn edge(self) -> [i8; 2] {
        match self {
            Self::TopLeft => [-1, -1],
            Self::Top => [0, -1],
            Self::TopRight => [1, -1],
            Self::Right => [1, 0],
            Self::BottomRight => [1, 1],
            Self::Bottom => [0, 1],
            Self::BottomLeft => [-1, 1],
            Self::Left => [-1, 0],
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum MapUiAnchor {
    TopLeft,
    Top,
    TopRight,
    Left,
    Middle,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapUiAlignment {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
}
impl MapUiAlignment {
    pub fn axis_and_along(self) -> (usize, i8) {
        match self {
            Self::Left => (0, -1),
            Self::CenterX => (0, 0),
            Self::Right => (0, 1),
            Self::Top => (1, -1),
            Self::CenterY => (1, 0),
            Self::Bottom => (1, 1),
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapUiAxis {
    Horizontal,
    Vertical,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub enum MapUiKind {
    Button,
    Text,
    Image,
    Bar,
    List,
    Row,
    Column,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MapUiTemplate {
    Objectives,
    Actions,
    Status,
}
