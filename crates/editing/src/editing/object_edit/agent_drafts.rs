//! Property draft publication uses the same complete validated plan as the GUI.
use super::*;
use serde_json::{Value, json};
fn values(draft: &Draft) -> Value {
    json!({"extra":draft.extra,"owner":draft.owner,"startup_owner":draft.startup_owner,"startup_garrison":draft.startup_garrison,"derelict":draft.derelict,"type_id":draft.type_id,"waypoint":draft.waypoint,"health":draft.health,"facing":draft.facing})
}
impl Editor {
    pub fn agent_property_draft_state(&self) -> Value {
        let record = self.selected.and_then(|id| self.records.get(&id));
        let mut original = Draft::default();
        original.load(self.document(), record);
        json!({"kind":"object_properties","active":record.is_some(),"dirty":self.object_properties_dirty(),"target":{"document_id":self.document().map(|d|d.id.to_string()),"state_id":self.document().map(|d|d.state_id.to_string()),"object_id":self.selected.map(|id|id.to_string())},"before":values(&original),"after":values(&self.property_draft),"error":self.property_error,"can_commit":!self.gesture_active(),"can_discard":!self.gesture_active(),"effect":"map_history"})
    }
    pub fn agent_property_draft_finish(
        &mut self,
        commit: bool,
        scene: Option<&MapScene>,
    ) -> Result<Value> {
        ensure!(
            !self.gesture_active(),
            "Finish the active map gesture before changing a property draft"
        );
        if commit && self.object_properties_dirty() {
            let (id, record) = self
                .selected
                .and_then(|id| self.records.get(&id).cloned().map(|r| (id, r)))
                .context("No selected object")?;
            self.apply_object_properties(scene.context("No map scene")?, &record, id)?;
        } else if !commit {
            self.select(self.selected);
        }
        Ok(
            json!({"status":"complete","applied":true,"effect":if commit{"map_history"}else{"draft_only"},"undo_policy":if commit{"shared_map_history"}else{"no_map_history"}}),
        )
    }
}
