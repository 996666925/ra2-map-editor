//! Single-click tools and the handoff from selection to dragging an object.
use super::*;

impl Editor {
    pub(super) fn click_pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        release: bool,
        marker: Option<u64>,
    ) {
        let drop_object = self.tool == Tool::Move && self.update_pickup(at, press, release);
        if !press && !drop_object {
            return;
        }
        self.gesture.feedback.clear();
        match self.tool {
            Tool::Select => self.select_for_move(scene, at, marker, release),
            Tool::Pick => self.pick_terrain(scene, at),
            Tool::Waypoint | Tool::Move | Tool::Clone => {
                if let Some(at) = at
                    && let Err(error) = self.place_record(scene, at)
                {
                    self.status = format!("{error:#}");
                }
            }
            _ => unreachable!("pointer routed to the wrong tool"),
        }
    }

    fn select_for_move(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        marker: Option<u64>,
        release: bool,
    ) {
        if !self.select_from_canvas(marker) {
            return;
        }
        let Some(origin) = self
            .selected
            .and_then(|id| self.records.get(&id))
            .and_then(Record::cell)
        else {
            return;
        };
        self.activate_tool(Tool::Move);
        if self.tool == Tool::Move {
            // A label or sprite can extend beyond the map or cover another cell.
            self.gesture.move_pickup = Some(MovePickup {
                cell: at.unwrap_or(origin),
                held: !release,
            });
            self.capture_symmetry(scene);
        }
    }

    /// Release on a new cell completes a drag. A stationary click leaves Move armed.
    fn update_pickup(&mut self, at: Option<Cell>, press: bool, release: bool) -> bool {
        let Some(pickup) = &mut self.gesture.move_pickup else {
            return false;
        };
        let left_cell = at != Some(pickup.cell);
        let drop_object = pickup.held && release && left_cell && at.is_some();
        if release {
            pickup.held = false;
        }
        if press || (!pickup.held && left_cell) {
            self.gesture.move_pickup = None;
        }
        drop_object
    }

    fn pick_terrain(&mut self, scene: &MapScene, at: Option<Cell>) {
        if let Some(at) = at
            && let Some(value) = self.document().and_then(|doc| doc.terrain(at))
            && let Some(tile) = scene.palette.raw_ids.get(&value.tile)
            && let Some(index) = scene
                .brushes
                .iter()
                .position(|b| b.key.tile_id == *tile && b.key.sub_tile == value.sub)
        {
            self.select_terrain_material(index, true);
        }
    }

    fn place_record(&mut self, scene: &MapScene, at: Cell) -> Result<()> {
        let doc = self.session.document.as_mut().unwrap();
        if self.tool == Tool::Waypoint {
            doc.waypoint(self.waypoint, at)?;
        } else {
            let id = self.selected.context(if self.tool == Tool::Move {
                tr!(editing.select_object_waypoint_first)
            } else {
                tr!(editing.select_object_clone_first)
            })?;
            let record = self
                .records
                .get(&id)
                .context(tr!(editing.selected_object_no_longer_exists))?
                .moved(at)?;
            if self.tool == Tool::Move {
                object_commands::move_records(
                    doc,
                    scene,
                    &[(id, record)],
                    self.allow_overlap,
                    self.auto_walls,
                )?;
            } else {
                self.selected = Some(object_commands::copy_record(
                    doc,
                    scene,
                    record,
                    self.allow_overlap,
                    self.auto_walls,
                )?);
            }
        }
        self.commit(scene, self.tool.name_key());
        self.select(self.selected);
        if self.tool == Tool::Move {
            self.activate_tool(Tool::Select);
        }
        Ok(())
    }
}
