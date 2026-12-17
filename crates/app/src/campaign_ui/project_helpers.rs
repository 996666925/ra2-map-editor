use super::*;
use anyhow::{Result, ensure};

impl CampaignUi {
    pub(super) fn new_from_map(&mut self, path: &Path) {
        let name = campaign_map_name(path).to_ascii_uppercase();
        self.project = Project {
            version: 1,
            id: "EDITOR_CAMPAIGN".into(),
            entry: name.clone(),
            missions: vec![Mission {
                file: name.clone(),
                source: path.to_string_lossy().into(),
                side: "GDI".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        self.current_file = name;
        self.path = None;
        self.selected = 0;
        self.saved.clear();
        self.report = None;
    }

    pub(super) fn project_for_save(&self, destination: &Path) -> Project {
        let mut project = self.project.clone();
        let root = self
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .or_else(|| destination.parent())
            .unwrap_or(Path::new("."));
        for mission in &mut project.missions {
            mission.source = root.join(&mission.source).to_string_lossy().into();
        }
        for asset in &mut project.assets {
            asset.source = root.join(&asset.source).to_string_lossy().into();
        }
        project
    }

    pub(super) fn source_root(&self) -> Result<PathBuf> {
        if let Some(root) = self.path.as_ref().and_then(|path| path.parent()) {
            return Ok(root.to_owned());
        }
        ensure!(
            self.project
                .missions
                .iter()
                .all(|mission| Path::new(&mission.source).is_absolute())
                && self
                    .project
                    .assets
                    .iter()
                    .all(|asset| Path::new(&asset.source).is_absolute()),
            "Save this campaign project first so relative mission and asset paths have a stable base"
        );
        Ok(std::env::current_dir()?)
    }

    pub(super) fn discard_project(&mut self) {
        self.project = serde_json::from_str(&self.saved).unwrap_or_default();
        self.selected = self
            .selected
            .min(self.project.missions.len().saturating_sub(1));
        if !self
            .project
            .missions
            .iter()
            .any(|mission| mission.file == self.current_file)
        {
            self.current_file.clear();
        }
        self.label.clear();
        self.text.clear();
        self.report = None;
    }
}
