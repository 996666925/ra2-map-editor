//! One configuration and one optional, validated snapshot for the generator.
use super::*;
use ra2_map_assets::catalog::{Catalog, TerrainPalette};
use ra2_map_scene::local_terrain::{self, Action, Config, Group, Layer, MAX_GROUPS, Plan};
use std::sync::Weak;

mod panel;
mod presets;
mod preview;
#[cfg(test)]
mod tests;

pub(super) use panel::show as panel;

#[derive(Default)]
pub(super) struct State {
    open: bool,
    config: Config,
    presets: presets::Library,
    picker: panel::Picker,
    theater: String,
    groups: BTreeMap<u16, String>,
    palette: Weak<TerrainPalette>,
    catalog: Weak<Catalog>,
    sprites: Weak<ra2_map_assets::sprites::SpritePalette>,
    preview: Option<Preview>,
    clear_check: Option<ClearCheck>,
    notice: Option<String>,
}

struct Preview {
    config: Config,
    auto_walls: bool,
    selection: Selection,
    plan: Plan,
}

impl Preview {
    fn status(&self) -> String {
        tr!(
            terrain.local_generator_preview_ready,
            ground = self.plan.ground.len(),
            objects = self.plan.objects().len(),
            overlays = self.plan.overlays.len(),
            smudges = self.plan.smudges().len()
        )
    }
}

struct ClearCheck {
    selection: Selection,
    layer: Layer,
    available: bool,
}

struct Selection {
    scope: BTreeSet<Cell>,
    document: u64,
    revision: u64,
}

impl Selection {
    fn new(doc: &MapDocument, scope: &BTreeSet<Cell>) -> Self {
        Self {
            scope: scope.clone(),
            document: doc.id,
            revision: doc.edit_revision(),
        }
    }

    fn matches(&self, doc: &MapDocument, scope: &BTreeSet<Cell>) -> bool {
        self.document == doc.id && self.revision == doc.edit_revision() && &self.scope == scope
    }
}

impl State {
    fn same_resources(&self, scene: &MapScene) -> bool {
        self.theater == scene.source.header.theater
            && self.palette.as_ptr() == Arc::as_ptr(&scene.palette)
            && self.catalog.as_ptr() == Arc::as_ptr(&scene.catalog)
            && self.sprites.as_ptr() == Arc::as_ptr(&scene.sprites)
    }

    fn sync_resources(&mut self, scene: &MapScene) {
        if self.same_resources(scene) {
            return;
        }
        self.invalidate();
        self.clear_check = None;
        self.groups = local_terrain::ground_groups(scene);
        self.palette = Arc::downgrade(&scene.palette);
        self.catalog = Arc::downgrade(&scene.catalog);
        self.sprites = Arc::downgrade(&scene.sprites);
        if self.theater != scene.source.header.theater {
            if !self.theater.is_empty() || self.config == Config::default() {
                self.load_config(Config::default(), String::new(), None);
                if let Some(&id) = self
                    .groups
                    .keys()
                    .find(|&&id| id != 0)
                    .or_else(|| self.groups.keys().next())
                {
                    self.config.ground.push(Group::new(350_000, vec![id]));
                }
            }
            self.theater.clone_from(&scene.source.header.theater);
        }
    }

    fn load_config(&mut self, config: Config, name: String, selected: Option<usize>) {
        self.clear();
        self.picker = panel::Picker::first(&config);
        self.config = config;
        self.presets.name = name;
        self.presets.selected = selected;
        self.presets.confirm = false;
    }

    fn current(
        &self,
        doc: &MapDocument,
        scene: &MapScene,
        scope: &BTreeSet<Cell>,
        auto_walls: bool,
    ) -> Option<&Plan> {
        let preview = self.preview.as_ref()?;
        (self.open
            && self.same_resources(scene)
            && preview.config == self.config
            && (preview.plan.action != Action::Clear(Layer::Overlay)
                || preview.auto_walls == auto_walls)
            && preview.selection.matches(doc, scope))
        .then_some(&preview.plan)
    }

    fn can_clear_existing(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        scope: &BTreeSet<Cell>,
        layer: Layer,
    ) -> bool {
        if let Some(check) = &self.clear_check
            && check.layer == layer
            && check.selection.matches(doc, scope)
        {
            return check.available;
        }
        // Use the same protections and ground transitions as the preview, once per selection.
        let available = local_terrain::plan_action(
            doc,
            scene,
            scope,
            &Config::default(),
            Action::Clear(layer),
            0,
            false, // Wall repairs do not change which cells can be cleared.
        )
        .is_ok_and(|plan| !plan.cleared.is_empty());
        self.clear_check = Some(ClearCheck {
            selection: Selection::new(doc, scope),
            layer,
            available,
        });
        available
    }

    fn invalidate(&mut self) {
        if self.preview.take().is_some() {
            self.notice = Some(tr!(terrain.local_generator_stale).into());
        }
    }

    fn clear(&mut self) {
        self.preview = None;
        self.notice = None;
    }
}

impl Editor {
    fn generator_plan(&self, scene: &MapScene) -> Option<&Plan> {
        self.local_generator.current(
            self.document()?,
            scene,
            &self.gesture.region.cells,
            self.auto_walls,
        )
    }

    pub fn local_generator_cells(&self, scene: &MapScene) -> Option<&BTreeSet<Cell>> {
        let cells = &self.generator_plan(scene)?.cells;
        (!cells.is_empty()).then_some(cells)
    }

    pub fn local_generator_cleared(&self, scene: &MapScene) -> Option<&BTreeSet<Cell>> {
        let cells = &self.generator_plan(scene)?.cleared;
        (!cells.is_empty()).then_some(cells)
    }

    fn generate_preview(&mut self, scene: &MapScene) -> Result<()> {
        self.build_preview(scene, Action::Generate, rand::random())
    }

    fn toggle_preview_layer(&mut self, scene: &MapScene, layer: Layer) -> Result<()> {
        let Some(plan) = self.generator_plan(scene) else {
            return self.build_preview(scene, Action::Clear(layer), 0);
        };
        if plan.action == Action::Clear(layer) {
            // The document still holds the originals. Discard only the pending clear.
            self.local_generator.clear();
            self.status = tr!(terrain.local_generator_restored).into();
            return Ok(());
        }
        let preview = self
            .local_generator
            .preview
            .as_mut()
            .expect("checked preview");
        preview.plan.toggle_generated_layer(scene, layer)?;
        self.local_generator.notice = None;
        self.status = preview.status();
        Ok(())
    }

    fn build_preview(&mut self, scene: &MapScene, action: Action, variation: u64) -> Result<()> {
        let doc = self
            .session
            .document
            .as_ref()
            .context(tr!(common.no_editable_map))?;
        let scope = &self.gesture.region.cells;
        let state = &mut self.local_generator;
        state.clear();
        self.gesture.feedback.clear();
        let plan = local_terrain::plan_action(
            doc,
            scene,
            scope,
            &state.config,
            action,
            variation,
            self.auto_walls,
        )?;
        let preview = Preview {
            config: state.config.clone(),
            auto_walls: self.auto_walls,
            selection: Selection::new(doc, scope),
            plan,
        };
        self.status = preview.status();
        state.preview = Some(preview);
        Ok(())
    }

    fn apply_generator(&mut self, scene: &MapScene) -> Result<()> {
        ensure!(self.check_property_draft(), "{}", self.status);
        ensure!(
            self.local_generator_cells(scene).is_some(),
            tr!(terrain.local_generator_stale)
        );
        let Preview { mut plan, .. } = self
            .local_generator
            .preview
            .take()
            .expect("checked preview");
        let cells = std::mem::take(&mut plan.cells);
        self.edit_document(scene, tr!(terrain.local_generator_history), |doc| {
            plan.apply(doc)
        })?;
        self.gesture.feedback = cells;
        Ok(())
    }
}
