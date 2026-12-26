//! Object forms patch selected CSV columns and preserve every other byte.
use super::*;
use crate::i18n::tr;
use ra2_map_document::object_properties::{self, Kind};
use ra2_map_document::{startup_garrison, startup_owner};
mod agent_drafts;
mod draft;
mod form;
pub(crate) mod plan;
pub(crate) use draft::Draft;

impl Editor {
    pub fn check_property_draft(&mut self) -> bool {
        if !self.object_properties_dirty() {
            return true;
        }
        self.status = if self.property_error.is_empty() {
            tr!(editing.finish_property_input_first_correct_invalid).into()
        } else {
            self.property_error.clone()
        };
        false
    }
    pub fn object_properties_dirty(&self) -> bool {
        self.property_draft.is_dirty(
            self.session.document.as_ref(),
            self.selected.and_then(|id| self.records.get(&id)),
        )
    }
    pub fn select_from_canvas(&mut self, id: Option<u64>) -> bool {
        if self.selected != id && !self.check_property_draft() {
            return false;
        }
        if self.selected != id {
            self.select(id);
        }
        true
    }
    pub fn select(&mut self, id: Option<u64>) {
        self.selected = id;
        self.property_error.clear();
        self.property_completion = Default::default();
        self.property_draft.load(
            self.session.document.as_ref(),
            id.and_then(|id| self.records.get(&id)),
        );
    }
    pub fn finish_property_edit(&mut self, ctx: &egui::Context, scene: &MapScene) {
        self.finish_property_edit_inner(ctx, scene, false);
    }
    pub fn finish_property_for_save(&mut self, ctx: &egui::Context, scene: &MapScene) {
        self.finish_property_edit_inner(ctx, scene, true);
    }
    fn finish_property_edit_inner(&mut self, ctx: &egui::Context, scene: &MapScene, save: bool) {
        if !self.gesture_active()
            && self.object_properties_dirty()
            && (save
                || ctx.input(|i| i.viewport().close_requested())
                || self.property_completion.ready(ctx))
            && let Some((id, record)) = self
                .selected
                .and_then(|id| self.records.get(&id).cloned().map(|r| (id, r)))
        {
            match self.apply_object_properties(scene, &record, id) {
                Ok(()) => self.status = tr!(editing.properties_applied_automatically_undone).into(),
                Err(error) => {
                    self.property_error =
                        tr!(common.not_applied_error, error = format!("{error:#}"));
                    self.status = self.property_error.clone();
                }
            }
        }
        self.property_completion.observe(ctx);
    }
    pub(super) fn houses(&self, scene: &MapScene) -> Vec<String> {
        let mut houses = BTreeSet::from(["Neutral".to_owned(), "Special".to_owned()]);
        if let Some(doc) = &self.session.document {
            houses.extend(ra2_map_document::mission::ids(
                doc,
                ra2_map_document::mission::Kind::House,
            ));
            for r in self.records.values().filter(|r| {
                matches!(
                    r.section.as_str(),
                    "Structures" | "Units" | "Infantry" | "Aircraft"
                )
            }) {
                if let Some(owner) = r.fields().first() {
                    houses.insert(owner.clone());
                }
            }
        }
        for name in scene
            .catalog
            .rules
            .section_or_empty("Countries")
            .registry_ids()
        {
            houses.insert(name.to_owned());
        }
        houses.into_iter().filter(|s| !s.is_empty()).collect()
    }
    pub(super) fn house_picker(ui: &mut egui::Ui, id: &str, value: &mut String, houses: &[String]) {
        egui::ComboBox::from_id_salt(id)
            .selected_text(value.as_str())
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for house in houses {
                    ui.selectable_value(value, house.clone(), house);
                }
            })
            .response
            .accessible_name(tr!(common.house));
        let choices: Vec<_> = houses
            .iter()
            .map(|house| (house.clone(), house.clone()))
            .collect();
        crate::completion::reference(
            ui,
            ui.make_persistent_id((id, "text")),
            value,
            &choices,
            tr!(editing.house_id),
            ui.available_width(),
        );
    }
    pub(super) fn apply_object_properties(
        &mut self,
        scene: &MapScene,
        r: &Record,
        id: u64,
    ) -> Result<()> {
        if r.section == "Waypoints" {
            self.session
                .document
                .as_mut()
                .context(tr!(common.no_map))?
                .renumber_waypoint(id, self.property_draft.waypoint)?;
            self.commit(scene, crate::i18n::source!(editing.change_waypoint_number));
            self.select(Some(id));
            // Clicking a marker arms move mode; completing a property edit
            // ends that preview so Ctrl+Z immediately undoes the renumbering.
            if self.tool == Tool::Move {
                self.cancel_active(scene);
            }
            return Ok(());
        }
        let doc = self.session.document.as_mut().context(tr!(common.no_map))?;
        let plan = plan::Plan::prepare(
            doc,
            scene,
            r,
            id,
            &self.property_draft,
            self.allow_overlap,
            self.auto_walls,
        )?;
        plan.apply(doc, scene)?;
        self.commit(
            scene,
            crate::i18n::source!(editing.change_object_properties),
        );
        self.select(Some(id));
        Ok(())
    }
}

fn garrison_capacity(scene: &MapScene, id: &str) -> Option<u16> {
    let rules = scene.catalog.rules.section(id)?;
    let count = rules.read_int("MaxNumberOccupants", 0);
    (rules.read_bool("CanBeOccupied", false)
        && (1..=i32::from(startup_garrison::MAX_COUNT)).contains(&count))
    .then_some(count as u16)
}

fn can_garrison(scene: &MapScene, id: &str) -> bool {
    scene
        .catalog
        .object_types
        .get("Infantry")
        .is_some_and(|types| types.iter().any(|kind| kind == id))
        && scene
            .catalog
            .rules
            .section_or_empty(id)
            .read_bool("Occupier", false)
}
