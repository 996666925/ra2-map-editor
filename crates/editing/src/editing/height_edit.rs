//! Raise/lower previews use the same validated plan as release, including LAT.
use super::*;
use crate::i18n::tr;
use ra2_map_scene::cliff_tools::PlateauPlan;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Settings {
    pub(crate) mode: TerrainMode,
    pub(crate) change: terrain_tools::HeightChange,
    pub(crate) smooth: bool,
    pub(crate) lat: bool,
    pub(crate) origin: Option<Cell>,
    pub(crate) connected: bool,
    pub(crate) steep: bool,
    pub(crate) vertices: bool,
    pub(crate) force: bool,
}
impl From<StrokeSettings> for Settings {
    fn from(s: StrokeSettings) -> Self {
        Self {
            mode: s.mode,
            change: s.height_change,
            smooth: s.smooth,
            lat: s.lat,
            origin: s.height_origin,
            connected: s.height_connected,
            steep: s.height_steep,
            vertices: s.height_vertices,
            force: s.height_force,
        }
    }
}
#[derive(PartialEq)]
struct Key {
    language: crate::i18n::Language,
    document: u64,
    revision: u64,
    palette: usize,
    cells: BTreeSet<Cell>,
    settings: Settings,
}
struct Preview {
    key: Key,
    result: std::result::Result<Arc<PlateauPlan>, String>,
}
#[derive(Default)]
pub(crate) struct HeightEdit {
    preview: Option<Preview>,
}
impl HeightEdit {
    pub fn cancel(&mut self) {
        self.preview = None;
    }
    pub fn plan(
        &mut self,
        doc: &MapDocument,
        scene: &MapScene,
        cells: &BTreeSet<Cell>,
        settings: Settings,
    ) -> std::result::Result<Arc<PlateauPlan>, String> {
        let key = Key {
            language: crate::i18n::selected_language(),
            document: doc.id,
            revision: doc.edit_revision(),
            palette: Arc::as_ptr(&scene.palette) as usize,
            cells: cells.clone(),
            settings,
        };
        if self.preview.as_ref().is_none_or(|p| p.key != key) {
            let result = (|| -> Result<Arc<PlateauPlan>> {
                let mut copy = doc.fork();
                let cliff_cells = settings
                    .origin
                    .filter(|_| !settings.vertices && !settings.force)
                    .map(|at| {
                        ra2_map_scene::height_tools::cliff_selection(
                            doc,
                            scene,
                            at,
                            settings.connected,
                        )
                    })
                    .transpose()?
                    .flatten();
                let options = ra2_map_scene::flatten_tools::Options {
                    steep: settings.steep && !settings.force,
                    vertices: settings.vertices,
                    force: settings.force,
                    paved_roads: true,
                };
                // Ground strokes stay on the starting side of existing cliffs,
                // including raw edits and contours whose interior is still low.
                let ground_cells = if settings.mode == TerrainMode::Raise
                    && cliff_cells.is_none()
                    && !settings.force
                    && let Some(origin) = settings.origin
                {
                    if settings.vertices {
                        ra2_map_scene::flatten_tools::vertex_selection(
                            doc, scene, cells, origin, options,
                        )?
                    } else {
                        ra2_map_scene::height_tools::ground_selection(doc, scene, cells, origin)?
                    }
                } else {
                    cells.clone()
                };
                let excluded: BTreeSet<_> = cells.difference(&ground_cells).copied().collect();
                let mut vertex_cells = ground_cells.clone();
                vertex_cells.extend(settings.origin);
                let vertex_heights = if settings.vertices {
                    ra2_map_scene::flatten_tools::vertex_heights_with_options(
                        doc,
                        scene,
                        &vertex_cells,
                        options,
                    )?
                } else {
                    BTreeMap::new()
                };
                let old_height = |at| {
                    if settings.vertices {
                        vertex_heights.get(&at).copied().unwrap_or(0)
                    } else {
                        terrain_tools::value(doc, scene, at).level
                    }
                };
                let source = settings.origin.map(old_height);
                let editable = if settings.smooth && cliff_cells.is_none() {
                    if settings.vertices {
                        ground_cells
                            .intersection(&vertex_heights.keys().copied().collect())
                            .copied()
                            .collect()
                    } else {
                        ra2_map_scene::flatten_tools::editable_cells_with_options(
                            doc,
                            scene,
                            &ground_cells,
                            options,
                        )?
                    }
                } else {
                    ground_cells
                };
                let ground: BTreeSet<_> = editable
                    .iter()
                    .copied()
                    .filter(|&at| match settings.change {
                        terrain_tools::HeightChange::Step(_) => source.is_none_or(|level| {
                            if settings.vertices {
                                if settings.mode == TerrainMode::Raise {
                                    old_height(at) <= level
                                } else {
                                    old_height(at) >= level
                                }
                            } else {
                                old_height(at) == level
                            }
                        }),
                        terrain_tools::HeightChange::To(level) => {
                            let old = old_height(at);
                            if settings.mode == TerrainMode::Raise {
                                old < level
                            } else {
                                old > level
                            }
                        }
                    })
                    .collect();
                let selected = cliff_cells.as_ref().unwrap_or(&ground);
                let smooth_ground = settings.smooth && cliff_cells.is_none();
                let mut road_slopes = Vec::new();
                let mut changed: BTreeSet<_> = if smooth_ground {
                    let target = match settings.change {
                        terrain_tools::HeightChange::To(level) => level,
                        _ => settings.change.target(settings.mode, source.unwrap_or(0)),
                    };
                    // Only cliff reachability exclusions become barriers. Cells
                    // skipped by the source-height filter still accept slopes.
                    let plan = ra2_map_scene::flatten_tools::plan_height_stroke(
                        doc, scene, selected, &excluded, target, options,
                    )?;
                    let changed = plan.apply(&mut copy)?;
                    road_slopes = plan.cliffs;
                    changed
                } else {
                    terrain_tools::height_with_change(
                        &mut copy,
                        scene,
                        selected,
                        settings.mode,
                        0,
                        smooth_ground,
                        settings.change,
                    )?
                }
                .into_iter()
                .collect();
                if settings.lat && !changed.is_empty() {
                    changed.extend(terrain_tools::recalculate(&mut copy, scene, &changed)?);
                }
                if smooth_ground && matches!(settings.change, terrain_tools::HeightChange::To(_)) {
                    let next_vertices = if settings.vertices {
                        ra2_map_scene::flatten_tools::vertex_heights_with_options(
                            &copy, scene, &editable, options,
                        )?
                    } else {
                        BTreeMap::new()
                    };
                    for &at in &editable {
                        let expected = settings.change.target(settings.mode, old_height(at));
                        let actual = if settings.vertices {
                            next_vertices.get(&at).copied().unwrap_or(0)
                        } else {
                            terrain_tools::value(&copy, scene, at).level
                        };
                        anyhow::ensure!(
                            actual == expected,
                            tr!(
                                terrain.target_height_x_y_conflicts_neighboring,
                                x = at[0],
                                y = at[1]
                            )
                        );
                    }
                }
                let edits = changed
                    .into_iter()
                    .filter_map(|at| {
                        let v = terrain_tools::value(&copy, scene, at);
                        (v != terrain_tools::value(doc, scene, at)).then_some((at, v))
                    })
                    .collect();
                Ok(Arc::new(PlateauPlan {
                    edits,
                    overlays: BTreeMap::new(),
                    cliffs: road_slopes,
                    interior: cells.clone(),
                    base: 0,
                }))
            })()
            .map_err(|e| format!("{e:#}"));
            self.preview = Some(Preview { key, result });
        }
        self.preview.as_ref().unwrap().result.clone()
    }
}
impl Editor {
    pub fn nudge_flatten_height(&mut self, scene: &MapScene, at: Cell, raise: bool) {
        if self.gesture_active()
            || self.session.document.is_none()
            || self.tool != Tool::Terrain
            || self.terrain_mode != TerrainMode::Flatten
        {
            return;
        }
        let doc = self.session.document.as_ref().unwrap();
        let mut cells = BTreeSet::new();
        for dx in 0..self.radius {
            for dy in 0..self.radius {
                let x = i32::from(at[0]) + i32::from(dx) - i32::from(self.radius / 2);
                let y = i32::from(at[1]) + i32::from(dy) - i32::from(self.radius / 2);
                if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
                    && doc.check_cell([x, y]).is_ok()
                {
                    cells.insert([x, y]);
                }
            }
        }
        let mode = if raise {
            TerrainMode::Raise
        } else {
            TerrainMode::Lower
        };
        let settings = Settings {
            mode,
            change: terrain_tools::HeightChange::Step(1),
            smooth: self.smooth_heights,
            lat: self.auto_lat,
            origin: Some(at),
            connected: false,
            steep: self.gesture.brush_shift,
            vertices: self.height_vertices && self.smooth_heights,
            force: false,
        };
        match self.gesture.height_edit.plan(doc, scene, &cells, settings) {
            Ok(plan) => match plan.apply(self.session.document.as_mut().unwrap()) {
                Ok(cells) => {
                    self.gesture.feedback = cells.into_iter().collect();
                    self.commit(scene, mode.name());
                    self.status = tr!(
                        common.cells,
                        arg0 = crate::i18n::text(mode.name()),
                        arg1 = self.gesture.feedback.len()
                    );
                }
                Err(error) => self.abort_stroke(scene, error),
            },
            Err(error) => self.abort_stroke(scene, anyhow::Error::msg(error)),
        }
    }

    pub(super) fn raise_lower_preview_active(&self) -> bool {
        self.gesture
            .stroke
            .as_ref()
            .filter(|_| self.gesture_active())
            .is_some_and(|stroke| {
                let s = stroke.settings();
                s.tool == Tool::Terrain && matches!(s.mode, TerrainMode::Raise | TerrainMode::Lower)
            })
            || self.tool == Tool::Terrain
                && matches!(self.terrain_mode, TerrainMode::Raise | TerrainMode::Lower)
    }

    pub(super) fn raise_lower_plan(
        &mut self,
        scene: &MapScene,
        at: Option<Cell>,
    ) -> std::result::Result<Arc<PlateauPlan>, String> {
        let doc = self
            .session
            .document
            .as_ref()
            .ok_or_else(|| tr!(terrain.open_map_first).to_owned())?;
        let (settings, cells) = if let Some(stroke) = self
            .gesture
            .stroke
            .as_ref()
            .filter(|_| self.gesture_active())
        {
            (Settings::from(stroke.settings()), stroke.cells().clone())
        } else {
            let mut cells = BTreeSet::new();
            if let Some(center) = at {
                for dx in 0..self.radius {
                    for dy in 0..self.radius {
                        let x = i32::from(center[0]) + i32::from(dx) - i32::from(self.radius / 2);
                        let y = i32::from(center[1]) + i32::from(dy) - i32::from(self.radius / 2);
                        if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y)) {
                            let at = [x, y];
                            if doc.check_cell(at).is_ok() {
                                cells.insert(at);
                            }
                        }
                    }
                }
            }
            (
                Settings {
                    mode: self.terrain_mode,
                    change: self.height_change(),
                    smooth: self.smooth_heights,
                    lat: self.auto_lat,
                    origin: at,
                    connected: self.gesture.brush_ctrl,
                    steep: self.gesture.brush_shift,
                    vertices: self.height_vertices && self.smooth_heights,
                    force: self.gesture.brush_ctrl
                        && self.gesture.brush_shift
                        && self.smooth_heights,
                },
                cells,
            )
        };
        self.gesture.height_edit.plan(doc, scene, &cells, settings)
    }

    pub(super) fn raise_lower_preview(
        &mut self,
        painter: &egui::Painter,
        scene: &MapScene,
        rect: egui::Rect,
        camera: &crate::camera::MapCamera,
        at: Option<Cell>,
    ) {
        if !self.gesture_active() && at.is_none() {
            return;
        }
        let result = self.raise_lower_plan(scene, at);
        let (message, color) = match result {
            Ok(plan) => {
                let world = camera.world_rect(rect);
                if !self.flat_view {
                    let mut road_cells = Vec::new();
                    for stamp in &plan.cliffs {
                        let template = &scene.palette.templates[&(stamp.tile, 0)];
                        for (sub, _) in template.cells.iter().enumerate() {
                            let sub = sub as u16;
                            let at = [
                                stamp.origin[0] + sub % template.width,
                                stamp.origin[1] + sub / template.width,
                            ];
                            let key = vera20k_core::map::theater::TileKey {
                                tile_id: stamp.tile,
                                sub_tile: sub as u8,
                                variant: 0,
                            };
                            road_cells.push((at, key, stamp.base));
                        }
                    }
                    road_cells
                        .sort_by_key(|(at, _, _)| (u32::from(at[0]) + u32::from(at[1]), at[0]));
                    for (at, key, level) in road_cells {
                        let Some(image) = scene.palette.images.get(&key) else {
                            continue;
                        };
                        let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
                        let origin = egui::pos2(
                            x + image.info.offset[0] as f32,
                            y + image.info.offset[1] as f32,
                        );
                        let target = egui::Rect::from_min_size(
                            rect.min + (origin - world.min) * camera.zoom,
                            egui::vec2(image.info.width as f32, image.info.height as f32)
                                * camera.zoom,
                        );
                        if target.intersects(rect)
                            && let Some(texture) = super::terrain_ui::subtile_texture(
                                &mut self.ui_state,
                                painter.ctx(),
                                scene,
                                key,
                            )
                        {
                            painter.image(
                                texture.id(),
                                target,
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                                Color32::from_white_alpha(225),
                            );
                        }
                    }
                }
                for (&at, v) in &plan.edits {
                    let (x, y) = vera20k_core::map::terrain::iso_to_screen(
                        at[0],
                        at[1],
                        if self.flat_view { 0 } else { v.level },
                    );
                    let center =
                        rect.min + (egui::pos2(x + 30., y + 15.) - world.min) * camera.zoom;
                    if !rect.expand(60. * camera.zoom).contains(center) {
                        continue;
                    }
                    let points = [[0., -15.], [30., 0.], [0., 15.], [-30., 0.]]
                        .map(|[x, y]| center + egui::vec2(x, y) * camera.zoom);
                    painter.add(egui::Shape::convex_polygon(
                        points.to_vec(),
                        Color32::from_rgba_unmultiplied(80, 220, 170, 25),
                        egui::Stroke::new(1., Color32::LIGHT_GREEN),
                    ));
                    if self.flat_view && camera.zoom >= 0.65 {
                        painter.text(
                            center,
                            egui::Align2::CENTER_CENTER,
                            v.level.to_string(),
                            egui::FontId::monospace(11.),
                            Color32::LIGHT_GREEN,
                        );
                    }
                }
                let mode = self
                    .gesture
                    .stroke
                    .as_ref()
                    .filter(|_| self.gesture_active())
                    .map_or(self.terrain_mode, |stroke| stroke.settings().mode);
                (
                    tr!(
                        common.cells,
                        arg0 = crate::i18n::text(mode.name()),
                        arg1 = plan.edits.len()
                    ),
                    Color32::LIGHT_GREEN,
                )
            }
            Err(error) => (error, Color32::LIGHT_RED),
        };
        painter.text(
            rect.left_top() + egui::vec2(12., 12.),
            egui::Align2::LEFT_TOP,
            message,
            egui::FontId::proportional(13.),
            color,
        );
    }
}

#[cfg(test)]
mod tests;
