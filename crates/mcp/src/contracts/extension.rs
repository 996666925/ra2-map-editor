use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionState {
    #[schemars(length(min = 1, max = 256))]
    pub job_id: Option<String>,
    pub path: Option<ExtensionPath>,
    #[serde(default)]
    pub path_offset: u32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionPath {
    Project,
    RulesSource,
    UiSource,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionEdit {
    #[schemars(length(min = 1, max = 256))]
    pub context_id: String,
    #[schemars(length(min = 1, max = 256))]
    pub request_id: String,
    pub operation: ExtensionOperation,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExtensionOperation {
    ProjectCreate {
        #[schemars(length(min = 1, max = 4096))]
        path: String,
        #[serde(default)]
        language: ExtensionLanguage,
    },
    ProjectOpen {
        #[schemars(length(min = 1, max = 4096))]
        path: String,
    },
    ProjectCheck,
    ProjectBuild {
        #[serde(default)]
        embed: bool,
    },
    ProjectOpenVscode,
    ModuleValidate {
        kind: ExtensionModuleKind,
        source: ExtensionModuleSource,
    },
    ModuleImport {
        #[schemars(length(min = 1, max = 2))]
        modules: Vec<ExtensionModuleFile>,
    },
    ModuleExport {
        kind: ExtensionModuleKind,
        #[schemars(length(min = 1, max = 4096))]
        path: String,
        #[serde(default)]
        overwrite: ExtensionOverwrite,
    },
    ModuleRemove {
        #[schemars(length(min = 1, max = 2))]
        kinds: Vec<ExtensionModuleKind>,
    },
    WatchStart {
        kind: ExtensionModuleKind,
        #[schemars(length(min = 1, max = 4096))]
        path: String,
    },
    WatchStop {
        kind: Option<ExtensionModuleKind>,
    },
    WatchReimport {
        kind: ExtensionModuleKind,
        #[schemars(length(min = 64, max = 64))]
        expected_sha256: String,
    },
    WatchDismiss {
        kind: ExtensionModuleKind,
        #[schemars(length(min = 64, max = 64))]
        expected_sha256: String,
    },
}

#[derive(Default, Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionLanguage {
    #[default]
    Csharp,
    Typescript,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionModuleKind {
    Rules,
    Ui,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ExtensionModuleSource {
    Embedded,
    File {
        #[schemars(length(min = 1, max = 4096))]
        path: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionModuleFile {
    pub kind: ExtensionModuleKind,
    #[schemars(length(min = 1, max = 4096))]
    pub path: String,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtensionOverwrite {
    #[default]
    Never,
    IfUnchanged,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtensionReport {
    #[schemars(length(min = 1, max = 256))]
    pub job_id: String,
    #[serde(default)]
    pub offset: u32,
}
