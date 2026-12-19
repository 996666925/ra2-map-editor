//! Object painting uses one pending document transaction for the entire drag.
use super::*;
use ra2_map_scene::placement;

pub(crate) enum BrushVisit {
    Duplicate,
    Occupied,
    Footprint(Vec<Cell>),
}

pub(crate) fn brush_segment(last: Option<Cell>, at: Cell) -> Vec<Cell> {
    cell_line(last.unwrap_or(at), at)
}

/// GUI and typed path brushes reserve anchors once, then prevent provisional
/// footprints from overlapping even when existing-object overlap is enabled.
pub(crate) fn brush_visit(
    visited: &mut BTreeSet<Cell>,
    occupied: &BTreeSet<Cell>,
    offsets: &[(i16, i16)],
    cell: Cell,
) -> Result<BrushVisit> {
    if !visited.insert(cell) {
        return Ok(BrushVisit::Duplicate);
    }
    let cells = offsets
        .iter()
        .map(|&(dx, dy)| {
            let x = i32::from(cell[0]) + i32::from(dx);
            let y = i32::from(cell[1]) + i32::from(dy);
            ensure!(
                (0..i32::from(MAX_CELL_SIDE)).contains(&x)
                    && (0..i32::from(MAX_CELL_SIDE)).contains(&y),
                tr!(editing.object_footprint_extends_beyond_grid)
            );
            Ok([x as u16, y as u16])
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(if cells.iter().any(|cell| occupied.contains(cell)) {
        BrushVisit::Occupied
    } else {
        BrushVisit::Footprint(cells)
    })
}

#[derive(Default)]
pub(super) struct ObjectBrush {
    gesture: Option<Gesture>,
    segment: Option<ObjectSegment>,
}
#[derive(Clone)]
struct Settings {
    section: String,
    type_id: String,
    owner: String,
    subcell: u8,
    overlap: bool,
    offsets: Vec<(i16, i16)>,
}
#[derive(Clone)]
struct Gesture {
    interaction_id: String,
    settings: Settings,
    occupancy: Arc<placement::Occupancy>,
    last: Option<Cell>,
    visited: BTreeSet<Cell>,
    occupied: BTreeSet<Cell>,
    created: BTreeSet<u64>,
    selected: Option<u64>,
    skipped: usize,
    error: Option<String>,
}
struct ObjectSegment {
    document: crate::document::EditCheckpoint,
    gesture: Gesture,
    feedback: BTreeSet<Cell>,
}
impl ObjectBrush {
    pub(super) fn interaction_summary(&self) -> Option<serde_json::Value> {
        let g = self.gesture.as_ref()?;
        Some(
            serde_json::json!({"id":g.interaction_id,"last":g.last,"visited":super::gesture::interaction_cells(g.visited.iter().copied()),"created":g.created.len()}),
        )
    }
    pub fn finish_segment(&mut self) {
        self.segment = None;
    }
    pub fn active(&self) -> bool {
        self.gesture.is_some()
    }
    pub fn cancel(&mut self) {
        self.gesture = None;
        self.segment = None;
    }
}

fn place(
    doc: &mut MapDocument,
    scene: &MapScene,
    settings: &Settings,
    occupancy: &placement::Occupancy,
    at: Cell,
) -> Result<u64> {
    doc.atomic(|doc| {
        // Terrain coordinates are INI keys: overlap must never replace a tree.
        ensure!(
            settings.section != "Terrain" || !occupancy.has_tree(at),
            tr!(editing.each_cell_hold_one_terrain_object)
        );
        let id = doc.add_record(&settings.section, at, &settings.owner, &settings.type_id)?;
        let mut record = doc.record(id).unwrap().clone();
        if record.section == "Infantry" {
            record = record.patched(&[(5, settings.subcell.to_string())])?;
            doc.set(Target::Record(id), Some(Value::Record(record.clone())))?;
        }
        occupancy.validate(doc, scene, &[record], settings.overlap, &BTreeMap::new())?;
        Ok(id)
    })
}

impl Editor {
    pub(super) fn object_pointer(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
    ) -> bool {
        if self.gesture.object_brush.gesture.is_none()
            && (self.tool != Tool::Place || self.gesture_active())
        {
            return false;
        }
        if press && at.is_some() && self.gesture.object_brush.gesture.is_none() {
            if !scene
                .catalog
                .object_types
                .get(&self.section)
                .is_some_and(|types| types.contains(&self.type_id))
            {
                self.status = tr!(editing.object_type_not_registered_current_rulesmd).into();
                return true;
            }
            self.gesture.feedback.clear();
            self.gesture.object_brush.segment = None;

            self.gesture.object_brush.gesture = Some(Gesture {
                interaction_id: ra2_map_mcp::identity("interaction"),
                occupancy: Arc::new(placement::Occupancy::new(
                    self.session.document.as_ref().unwrap(),
                    scene,
                    &BTreeSet::new(),
                )),
                settings: Settings {
                    section: self.section.clone(),
                    type_id: self.type_id.clone(),
                    owner: self.owner.clone(),
                    subcell: self.infantry_subcell,
                    overlap: self.allow_overlap,
                    offsets: placement::offsets(scene, &self.section, &self.type_id),
                },
                last: None,
                visited: BTreeSet::new(),
                occupied: BTreeSet::new(),
                created: BTreeSet::new(),
                selected: None,
                skipped: 0,
                error: None,
            });
        }
        if self.gesture.object_brush.gesture.is_none() {
            return true;
        }
        let mut changed = false;
        if down || press || release {
            if let Some(origin) = self.gesture.brush_direction.line_origin() {
                let segment = self.gesture.object_brush.segment.get_or_insert_with(|| {
                    let mut gesture = self.gesture.object_brush.gesture.as_ref().unwrap().clone();
                    gesture.last = Some(origin);
                    ObjectSegment {
                        document: self.session.document.as_ref().unwrap().edit_checkpoint(),
                        gesture,
                        feedback: self.gesture.feedback.clone(),
                    }
                });
                if at.is_some() && self.gesture.object_brush.gesture.as_ref().unwrap().last != at {
                    if let Err(e) = self
                        .session
                        .document
                        .as_mut()
                        .unwrap()
                        .restore_edit(&segment.document)
                    {
                        self.abort_stroke(scene, e);
                        return true;
                    }
                    self.gesture.object_brush.gesture = Some(segment.gesture.clone());
                    self.gesture.feedback = segment.feedback.clone();
                    changed = true;
                }
            } else {
                self.gesture.object_brush.segment = None;
            }
        }
        let g = self.gesture.object_brush.gesture.as_mut().unwrap();
        let symmetry = self.gesture.pending_symmetry;
        if down || press || release {
            if let Some(at) = at {
                let line = brush_segment(g.last, at);
                g.last = Some(at);
                for (cell, reflected) in line.into_iter().flat_map(|cell| {
                    let mirror = symmetry
                        .and_then(|(mode, axis, _)| Self::mirror_cell(scene, cell, mode, axis));
                    [Some((cell, false)), mirror.map(|cell| (cell, true))]
                        .into_iter()
                        .flatten()
                }) {
                    let footprint =
                        match brush_visit(&mut g.visited, &g.occupied, &g.settings.offsets, cell) {
                            Ok(BrushVisit::Duplicate | BrushVisit::Occupied) => continue,
                            Ok(BrushVisit::Footprint(cells)) => Ok(cells),
                            Err(error) => Err(error),
                        };
                    let result = footprint.and_then(|cells| {
                        let id = place(
                            self.session.document.as_mut().unwrap(),
                            scene,
                            &g.settings,
                            &g.occupancy,
                            cell,
                        )?;
                        Ok((id, cells))
                    });
                    match result {
                        Ok((id, cells)) => {
                            g.created.insert(id);
                            if !reflected || g.selected.is_none() {
                                g.selected = Some(id);
                            }
                            self.gesture.feedback.extend(cells.iter().copied());
                            g.occupied.extend(cells);
                            changed = true;
                        }
                        Err(e) => {
                            g.skipped += 1;
                            g.error = Some(format!("{e:#}"));
                        }
                    }
                }
            } else {
                // Re-entering the canvas must not paint a line across the sidebar.
                g.last = None;
            }
        }
        self.status = tr!(
            editing.painting_objects_placed_count_skipped,
            count = g.created.len(),
            skipped = g.skipped
        );
        if release || !down {
            let g = self.gesture.object_brush.gesture.take().unwrap();
            self.gesture.object_brush.segment = None;

            // A fully retracted line may leave no transaction to commit, so
            // commit() would not refresh sprites removed in the release frame.
            if changed && g.created.is_empty() {
                self.cache(scene);
            }
            if self.auto_walls && g.settings.section == "Structures" {
                let result = terrain_tools::connect_walls(
                    self.session.document.as_mut().unwrap(),
                    scene,
                    &self.gesture.feedback,
                );
                if let Err(error) = result {
                    self.abort_stroke(scene, error);
                    return true;
                }
            }
            self.gesture.pending_symmetry = None;
            self.commit(scene, crate::i18n::source!(editing.paint_objects));
            if let Some(id) = g.selected {
                self.select(Some(id));
            }
            self.status = if g.created.is_empty() {
                g.error.map_or_else(
                    || tr!(editing.no_objects_placed_stroke).into(),
                    |e| tr!(editing.no_objects_placed_stroke_error, error = e),
                )
            } else {
                tr!(
                    editing.paint_objects_placed_count_skipped_skipped,
                    count = g.created.len(),
                    skipped = g.skipped
                )
            };
        } else if changed {
            self.cache(scene);
        }
        true
    }

    /// Pending objects are visible while the published scene still represents
    /// the last committed map. Use the shared marker geometry for their sprites.
    pub(super) fn object_brush_preview(
        &mut self,
        painter: &egui::Painter,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
    ) {
        let Some(g) = self.gesture.object_brush.gesture.as_ref() else {
            return;
        };
        if !self.layers[1] {
            return;
        }
        let world = camera.world_rect(rect);
        for marker in &self.marker_cache.markers {
            if !g.created.contains(&marker.id) {
                continue;
            }
            if let (Some(image), Some(bounds)) = (&marker.image, marker.image_rect) {
                let target = egui::Rect::from_min_size(
                    rect.min + (bounds.min - world.min) * camera.zoom,
                    bounds.size() * camera.zoom,
                );
                if !target.intersects(rect) {
                    continue;
                }
                let texture = editing_ui::map_sprite_texture(
                    &mut self.ui_state.map_sprites,
                    painter.ctx(),
                    image,
                );
                painter.image(
                    texture,
                    target,
                    egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                    Color32::from_white_alpha(160),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
