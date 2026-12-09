use super::*;
use ra2_map_document::region::OBJECT_SECTIONS;
use ra2_map_scene::placement;

#[derive(Clone, Copy)]
pub(super) struct EraseLayers {
    pub overlays: bool,
    pub terrain: bool,
    pub height: bool,
    pub objects: bool,
}

impl Default for EraseLayers {
    fn default() -> Self {
        Self {
            overlays: true,
            terrain: false,
            height: false,
            objects: false,
        }
    }
}

impl EraseLayers {
    pub(super) fn any(self) -> bool {
        self.overlays || self.terrain || self.height || self.objects
    }

    pub(super) fn finish(
        self,
        doc: &mut MapDocument,
        scene: &MapScene,
        cells: &BTreeSet<Cell>,
        overlay_cells: &BTreeSet<Cell>,
        auto_walls: bool,
    ) -> Result<Vec<Cell>> {
        // Bridgehead removal during the drag needs its original template and
        // heights. Reset only the brushed cells after all bridge repairs.
        if self.terrain || self.height {
            let clear = terrain_tools::clear_terrain(scene);
            for &cell in cells {
                let current = doc.terrain(cell).unwrap_or(clear);
                let mut terrain = if self.terrain { clear } else { current };
                terrain.level = if self.height { 0 } else { current.level };
                if terrain != current {
                    doc.set(Target::Terrain(cell), Some(Value::Terrain(terrain)))?;
                }
            }
        }

        let mut wall_cells = BTreeSet::new();
        if self.objects && !cells.is_empty() {
            let mut removed = Vec::new();
            for (id, record) in doc.record_iter() {
                if !OBJECT_SECTIONS.contains(&record.section.as_str()) {
                    continue;
                }
                let footprint = placement::footprint(scene, record)
                    .unwrap_or_else(|_| record.cell().into_iter().collect());
                if footprint.iter().any(|cell| cells.contains(cell)) {
                    removed.push(id);
                    if auto_walls && record.section == "Structures" {
                        wall_cells.extend(footprint);
                    }
                }
            }
            for id in removed {
                doc.set(Target::Record(id), None)?;
            }
        }

        if auto_walls && self.overlays {
            wall_cells.extend(overlay_cells);
        }
        if wall_cells.is_empty() {
            Ok(Vec::new())
        } else {
            terrain_tools::connect_walls(doc, scene, &wall_cells)
        }
    }
}
