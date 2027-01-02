use super::{
    worker::{Job, Output, Worker},
    *,
};
use ra2_map_io::batch_validation::{FrozenBytes, FrozenMap};
use std::time::{Duration, Instant};

#[derive(PartialEq, Eq)]
struct Version {
    document: u64,
    dimensions: [u32; 2],
    state: u64,
    edit: u64,
    generation: u64,
    resources: String,
}

#[derive(Default)]
pub(super) struct Engine {
    thread: Option<Worker>,
    version: Option<Version>,
    options: Options,
    prepared: bool,
    searching: Option<Endpoint>,
    resume: Option<Instant>,
}

impl Analysis {
    pub(super) fn invalidate(&mut self) {
        if self.busy
            && let Some(thread) = &self.engine.thread
        {
            thread.cancel();
        }
        self.busy = false;
        self.error = None;
        self.grid = None;
        self.search = None;
        self.engine.searching = None;
        self.forget_route();
        self.drawing = draw::Cache::default();
    }

    pub(in crate::map_view) fn retry(&mut self) {
        self.invalidate();
        self.engine.thread = None;
        self.engine.prepared = false;
    }

    fn accept_grid(&mut self, grid: Arc<Grid>) {
        // Map rules can change the selected unit's SpeedType. Keep the picker
        // and the cached projection in sync without queuing another rebuild.
        self.options.profile = grid.profile;
        self.engine.options.profile = grid.profile;
        self.grid = Some(grid);
        self.engine.prepared = true;
    }

    fn run(
        &mut self,
        ctx: &egui::Context,
        freeze: impl FnOnce() -> FrozenMap,
    ) -> anyhow::Result<()> {
        if self.engine.searching.is_some() && self.engine.searching != self.start {
            if let Some(thread) = &self.engine.thread {
                thread.cancel();
            }
            self.engine.searching = None;
            self.busy = false;
        }
        if self.engine.thread.is_none() {
            self.engine.thread = Some(Worker::new(ctx.clone())?);
        }
        if self.busy
            && let Some(output) = self.engine.thread.as_ref().unwrap().poll()?
        {
            match output {
                Output::Grid(grid) => self.accept_grid(grid),
                Output::Search(search) => {
                    self.search = Some(search);
                    self.engine.searching = None;
                }
            }
            self.busy = false;
        }
        if !self.busy {
            let thread = self.engine.thread.as_ref().unwrap();
            if self.grid.is_none() {
                let snapshot = (!self.engine.prepared).then(|| Box::new(freeze()));
                thread.request(Job::Project(snapshot, self.options.clone()));
                self.busy = true;
            } else if let (Some(grid), Some(start), None) = (&self.grid, self.start, &self.search) {
                thread.request(Job::Search(grid.clone(), start));
                self.engine.searching = Some(start);
                self.busy = true;
            }
        }
        if self.busy {
            // Normally the worker wakes the UI. Also detect an unexpected exit.
            ctx.request_repaint_after(Duration::from_millis(250));
        }
        self.update_route();
        Ok(())
    }
}

impl MapView {
    pub(in crate::map_view) fn sync_analysis(&mut self, ctx: &egui::Context) {
        let analysis = &mut self.workbench.analysis;
        if !analysis.open {
            return;
        }
        let (Some(doc), Some(scene)) = (self.editor.document(), &self.scene) else {
            *analysis = Analysis::default();
            return;
        };
        let header = &doc.base.header;
        let version = Version {
            document: doc.id,
            dimensions: [header.width, header.height],
            state: doc.state_id,
            edit: doc.edit_revision(),
            generation: self.generation,
            resources: scene.revision.id(),
        };
        if let Some(old) = &analysis.engine.version
            && (old.document != version.document || old.dimensions != version.dimensions)
        {
            analysis.clear();
        }
        let changed = analysis.engine.version.as_ref() != Some(&version);
        let unstable = self.loading
            || self.editor.refresh
            || self.editor.structural_refresh_pending()
            || self.editor.gesture_active()
            || doc.pending_targets().next().is_some()
            || self.editor.object_properties_dirty()
            || self.workbench.map_settings.dirty()
            || self.editor.local_generator_cells(scene).is_some();
        if changed || unstable || analysis.engine.options != analysis.options {
            analysis.invalidate();
            if changed || unstable {
                if analysis.engine.version.is_some() || unstable {
                    analysis.engine.resume = Some(Instant::now() + Duration::from_millis(120));
                }
                analysis.engine.prepared = false;
                analysis.engine.version = Some(version);
            }
            analysis.engine.options.clone_from(&analysis.options);
        }
        if unstable || analysis.error.is_some() || self.preview_directory.as_os_str().is_empty() {
            return;
        }
        if let Some(delay) = analysis
            .engine
            .resume
            .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            ctx.request_repaint_after(delay);
            return;
        }
        analysis.engine.resume = None;
        if let Err(error) = analysis.run(ctx, || FrozenMap {
            bytes: FrozenBytes::Document(doc.snapshot()),
            directory: self.preview_directory.clone(),
            resources: self.preview_resources.clone(),
            expected_revision: scene.revision.id(),
            reads_ares: doc.base.reads_ares,
            name: scene.source.name.clone(),
            origin: scene.source.origin.clone(),
            source: serde_json::Value::Null,
        }) {
            analysis.retry();
            analysis.error = Some(tr!(analysis.error, arg0 = format!("{error:#}")));
        }
    }
}

#[test]
fn changed_unit_rules_update_the_picker_without_rebuilding_the_grid() {
    let mut analysis = Analysis::default();
    analysis.options.unit = Some("TANK".into());
    analysis.engine.options.clone_from(&analysis.options);
    let mut grid = Grid::new(1, 1);
    grid.unit_id = analysis.options.unit.clone();
    grid.profile = Profile::Wheel;
    analysis.accept_grid(Arc::new(grid));
    assert_eq!(analysis.options.unit.as_deref(), Some("TANK"));
    assert_eq!(analysis.options.profile, Profile::Wheel);
    assert_eq!(analysis.options, analysis.engine.options);
}
