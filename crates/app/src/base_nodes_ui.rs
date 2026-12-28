//! Base-plan overlay and a canvas gesture; a drag commits once on release.
use crate::i18n::tr;
use crate::{
    camera::MapCamera,
    document::{Cell, MapDocument},
    editing::{Editor, MarkerBadge, MarkerIcon, MarkerLabels},
    map::MapScene,
};
use eframe::egui::{self, Color32, Pos2, Rect, Vec2};
use ra2_map_document::{
    base_nodes::{self, Node},
    mission::{self, Kind},
};

pub(crate) struct BaseNodesUi {
    pub active: bool,
    house: String,
    building: String,
    selected: Option<usize>,
    drag: Option<Drag>,
    message: String,
    key: Option<(u64, u64)>,
    marks: Vec<(String, usize, Node)>,
    visible: Vec<VisibleNode>,
}
struct VisibleNode {
    mark: usize,
    anchor: Rect,
    badge: Option<MarkerBadge>,
    color: Color32,
}

const PLAN: Color32 = Color32::from_rgb(255, 174, 86);
const ACTIVE: Color32 = Color32::from_rgb(104, 255, 186);

struct Drag {
    key: (u64, u64),
    index: Option<usize>,
    origin: Cell,
    start: Option<Cell>,
    at: Option<Cell>,
}
fn project(doc: &MapDocument, at: Cell, rect: Rect, camera: &MapCamera) -> Pos2 {
    let level = doc.terrain(at).map_or(0, |t| t.level);
    let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], level);
    rect.center() + (egui::pos2(x + 30., y + 15.) - camera.center) * camera.zoom
}

impl Default for BaseNodesUi {
    fn default() -> Self {
        Self {
            active: false,
            house: String::new(),
            building: "GAPOWR".into(),
            selected: None,
            drag: None,
            message: String::new(),
            key: None,
            marks: Vec::new(),
            visible: Vec::new(),
        }
    }
}
impl BaseNodesUi {
    pub fn start(&mut self, house: String) {
        self.active = true;
        self.house = house;
        self.selected = None;
        self.drag = None;
        self.message.clear();
    }
    pub fn stop(&mut self) {
        self.active = false;
        self.drag = None;
    }
    pub fn cancel_drag(&mut self) -> bool {
        let cancelled = self.drag.take().is_some();
        if cancelled {
            self.message = tr!(workspace.node_drag_canceled).into();
        }
        cancelled
    }
    fn finish(
        &mut self,
        result: anyhow::Result<()>,
        _editor: &mut Editor,
        _scene: &MapScene,
        name: &str,
    ) {
        match result {
            Ok(()) => {
                self.message = tr!(workspace.name_undone, name = name);
            }
            Err(e) => self.message = format!("{e:#}"),
        }
    }
    pub fn panel(&mut self, ctx: &egui::Context, editor: &mut Editor, scene: &MapScene) {
        crate::ui_theme::window(
            ctx,
            tr!(workspace.base_node_editor),
            "base-nodes-canvas",
            egui::vec2(450., 520.),
        )
        .default_pos(ctx.content_rect().min + egui::vec2(16., 80.))
        .show(ctx, |ui| {
            let Some(doc) = editor.document() else {
                self.stop();
                return;
            };
            if !mission::ids(doc, Kind::House).contains(&self.house) {
                self.stop();
                return;
            }
            ui.label(tr!(workspace.house, arg0 = self.house));
            ui.label(tr!(workspace.click_empty_cell_create_node_drag));
            egui::ComboBox::from_id_salt("base-building")
                .selected_text(scene.catalog.object_label(&self.building))
                .show_ui(ui, |ui| {
                    if let Some(types) = scene.catalog.object_types.get("Structures") {
                        for id in types {
                            ui.selectable_value(
                                &mut self.building,
                                id.clone(),
                                scene.catalog.object_label(id),
                            );
                        }
                    }
                });
            let nodes = match base_nodes::read(doc, &self.house) {
                Ok(nodes) => nodes,
                Err(e) => {
                    ui.colored_label(crate::ui_theme::WARNING, format!("{e:#}"));
                    if ui.button(tr!(workspace.return_mission_panel)).clicked() {
                        self.stop();
                    }
                    return;
                }
            };
            if self.selected.is_some_and(|i| i >= nodes.len()) {
                self.selected = None;
            }
            ui.add_enabled_ui(self.drag.is_none(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.button(tr!(common.undo)).clicked() {
                        editor.history(false, scene);
                        self.selected = None;
                    }
                    if ui.button(tr!(common.redo)).clicked() {
                        editor.history(true, scene);
                        self.selected = None;
                    }
                    if ui
                        .button(tr!(workspace.add_missing_nodes_house_buildings))
                        .clicked()
                    {
                        let result = editor.edit_document(
                            scene,
                            crate::i18n::source!(workspace.add_missing_base_nodes),
                            |doc| base_nodes::import_structures(doc, &self.house).map(|_| ()),
                        );
                        self.finish(result, editor, scene, tr!(workspace.add_missing_base_nodes));
                    }
                });
                let mut percent = editor
                    .document()
                    .unwrap()
                    .ini_text(&self.house, "PercentBuilt")
                    .parse::<i32>()
                    .unwrap_or(0);
                ui.horizontal(|ui| {
                    ui.label(crate::labels::field("PercentBuilt"))
                        .on_hover_text("PercentBuilt");
                    if crate::form_edit::number(
                        ui,
                        egui::DragValue::new(&mut percent)
                            .range(0..=100)
                            .suffix(" %"),
                        tr!(workspace.initially_built_percentage),
                    )
                    .changed()
                    {
                        let result = editor.edit_document(
                            scene,
                            crate::i18n::source!(workspace.change_initially_built_percentage),
                            |doc| {
                                doc.set_ini(
                                    &self.house,
                                    "PercentBuilt",
                                    Some(percent.to_string().into_bytes()),
                                )
                            },
                        );
                        self.finish(
                            result,
                            editor,
                            scene,
                            tr!(workspace.change_initially_built_percentage),
                        );
                    }
                });
                ui.small(tr!(workspace.nodes_plan_ai_building_locations));
                egui::ScrollArea::vertical()
                    .id_salt("base-plan-list")
                    .max_height(190.)
                    .show(ui, |ui| {
                        for (i, node) in nodes.iter().enumerate() {
                            if ui
                                .selectable_label(
                                    self.selected == Some(i),
                                    format!(
                                        "{i:03} · {} · {},{}",
                                        scene.catalog.object_label(&node.building),
                                        node.cell[0],
                                        node.cell[1]
                                    ),
                                )
                                .clicked()
                            {
                                self.selected = Some(i);
                            }
                            if !node.control()
                                && !scene.catalog.object_types.get("Structures").is_some_and(
                                    |ids| {
                                        ids.iter().any(|id| id.eq_ignore_ascii_case(&node.building))
                                    },
                                )
                            {
                                ui.colored_label(
                                    crate::ui_theme::ERROR,
                                    tr!(workspace.building_type_not_registered_current_rules),
                                );
                            }
                        }
                    });
                if let Some(i) = self.selected.filter(|&i| i < nodes.len()) {
                    ui.horizontal(|ui| {
                        for (label, to, enabled) in [
                            (tr!(workspace.move_up), i.saturating_sub(1), i > 0),
                            (tr!(workspace.move_down), i + 1, i + 1 < nodes.len()),
                        ] {
                            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                                let result = editor.edit_document(
                                    scene,
                                    crate::i18n::source!(workspace.reorder_base_nodes),
                                    |doc| base_nodes::reorder(doc, &self.house, i, to),
                                );
                                if result.is_ok() {
                                    self.selected = Some(to);
                                }
                                self.finish(
                                    result,
                                    editor,
                                    scene,
                                    tr!(workspace.reorder_base_nodes),
                                );
                            }
                        }
                        if ui.button(tr!(workspace.delete_node)).clicked() {
                            let result = editor.edit_document(
                                scene,
                                crate::i18n::source!(workspace.delete_base_node),
                                |doc| base_nodes::remove(doc, &self.house, i),
                            );
                            if result.is_ok() {
                                self.selected = None;
                            }
                            self.finish(result, editor, scene, tr!(workspace.delete_base_node));
                        }
                    });
                    let doc = editor.document().unwrap();
                    let ids = base_nodes::matching_structures(doc, &self.house, &nodes[i]);
                    if ids.len() == 1 {
                        let mut rebuild = doc.records()[&ids[0]]
                            .fields()
                            .get(8)
                            .is_some_and(|v| v == "1");
                        if crate::ui_theme::check(
                            ui,
                            &mut rebuild,
                            tr!(workspace.matching_building_ai_rebuilding),
                        )
                        .on_hover_text(tr!(workspace.saves_building_record_flag_rebuilding_also))
                        .changed()
                        {
                            let result = editor.edit_document(
                                scene,
                                crate::i18n::source!(workspace.change_building_ai_rebuilding),
                                |doc| base_nodes::set_rebuild(doc, &self.house, i, rebuild),
                            );
                            self.finish(
                                result,
                                editor,
                                scene,
                                tr!(workspace.change_building_ai_rebuilding),
                            );
                        }
                    } else {
                        ui.small(tr!(workspace.no_unique_existing_building_matches_node));
                    }
                }
            });
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
            if ui.button(tr!(workspace.return_mission_panel)).clicked() {
                self.stop();
            }
        });
    }

    /// Reserve fixed cell anchors before any layer starts placing text.
    pub fn prepare(&mut self, editor: &Editor, labels: &mut MarkerLabels, camera: &MapCamera) {
        self.visible.clear();
        if !editor.base_nodes_visible && !self.active {
            return;
        }
        let Some(doc) = editor.document() else {
            self.stop();
            return;
        };
        let key = (doc.id, doc.state_id);
        if self.key != Some(key) {
            if self.key.is_some_and(|old| old.0 != key.0) {
                self.stop();
            }
            self.marks.clear();
            for house in mission::ids(doc, Kind::House) {
                if let Ok(nodes) = base_nodes::read(doc, &house) {
                    self.marks.extend(
                        nodes
                            .into_iter()
                            .enumerate()
                            .map(|(i, n)| (house.clone(), i, n)),
                    );
                }
            }
            self.key = Some(key);
        }
        let rect = labels.viewport;
        for (mark, (house, _, node)) in self.marks.iter().enumerate() {
            if self.active && *house != self.house || node.cell == [0, 0] {
                continue;
            }
            let at = project(doc, node.cell, rect, camera);
            if rect.contains(at) {
                let anchor = Rect::from_center_size(at, Vec2::splat(17.));
                labels.reserve(anchor);
                self.visible.push(VisibleNode {
                    mark,
                    anchor,
                    badge: None,
                    color: PLAN,
                });
            }
        }
    }

    pub fn badge_description(&self, pointer: Pos2) -> Option<String> {
        let visible = self
            .visible
            .iter()
            .rev()
            .find(|v| v.badge.as_ref().is_some_and(|b| b.rect.contains(pointer)))?;
        let (house, i, node) = &self.marks[visible.mark];
        Some(format!(
            "{house} · {i:03} · {}  ({}, {})",
            node.building, node.cell[0], node.cell[1]
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn canvas(
        &mut self,
        painter: &egui::Painter,
        editor: &mut Editor,
        scene: &MapScene,
        labels: &mut MarkerLabels,
        camera: &MapCamera,
        pointer: Option<egui::Pos2>,
        cell: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
        enabled: bool,
    ) {
        let Some(doc) = editor.document() else {
            self.stop();
            return;
        };
        let key = (doc.id, doc.state_id);
        let nearest = pointer.and_then(|p| {
            self.visible
                .iter()
                .enumerate()
                .map(|(n, v)| (n, p.distance_sq(v.anchor.center())))
                .filter(|&(_, d)| d < 14. * 14.)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(n, _)| n)
        });
        let mut hovered = nearest;
        for (n, visible) in self.visible.iter_mut().enumerate() {
            let (_, i, node) = &self.marks[visible.mark];
            let chosen = self.active && self.selected == Some(*i);
            if chosen {
                visible.color = ACTIVE;
            }
            let required = chosen || nearest == Some(n);
            if self.active || camera.zoom >= 0.35 || required {
                visible.badge = MarkerBadge::place(
                    painter,
                    labels,
                    visible.anchor,
                    None,
                    Some(&format!("{i:03}")),
                    &node.building,
                    required,
                );
                if let Some(badge) = &visible.badge
                    && pointer.is_some_and(|p| badge.rect.contains(p))
                {
                    hovered = Some(n);
                }
            }
        }
        let hit = hovered.map(|n| {
            let v = &mut self.visible[n];
            if self.drag.is_none() {
                v.color = Color32::WHITE;
            }
            let (_, i, node) = &self.marks[v.mark];
            (*i, node.cell)
        });
        for v in &self.visible {
            if let Some(badge) = &v.badge {
                badge.connect(painter, labels, v.anchor.center(), 7., v.color);
            }
            MarkerBadge::frame(painter, v.anchor, v.color);
        }
        for v in &self.visible {
            if let Some(badge) = &v.badge {
                badge.paint(painter, MarkerIcon::Building, v.color);
            }
        }
        if !self.active {
            return;
        }
        if painter.ctx().input(|i| i.key_pressed(egui::Key::Escape))
            && !crate::form_edit::popup_open(painter.ctx())
            && !painter.ctx().text_edit_focused()
        {
            if !self.cancel_drag() {
                self.stop();
            }
            return;
        }
        if self.drag.as_ref().is_some_and(|d| d.key != key) {
            self.drag = None;
            self.message = tr!(workspace.document_changed_node_drag_canceled).into();
            return;
        }
        if enabled
            && press
            && let Some(origin) = hit.map(|(_, at)| at).or(cell)
        {
            self.selected = hit.map(|(i, _)| i);
            self.drag = Some(Drag {
                key,
                index: self.selected,
                origin,
                start: cell,
                at: Some(origin),
            });
        }
        if let Some(drag) = &mut self.drag {
            if enabled && (down || release) {
                // An off-map badge has no pickup cell. Use zero offset so
                // dragging onto terrain places the node under the pointer.
                let start = drag.start.unwrap_or(drag.origin);
                drag.at = cell.and_then(|at| {
                    let x = i32::from(drag.origin[0]) + i32::from(at[0]) - i32::from(start[0]);
                    let y = i32::from(drag.origin[1]) + i32::from(at[1]) - i32::from(start[1]);
                    let moved = [u16::try_from(x).ok()?, u16::try_from(y).ok()?];
                    doc.terrain(moved).map(|_| moved)
                });
            }
            if let Some(at) = drag.at
                && (drag.index.is_none() || at != drag.origin)
            {
                let rect = labels.viewport;
                let target = project(doc, at, rect, camera);
                if drag.index.is_some() {
                    labels.leader(
                        painter,
                        project(doc, drag.origin, rect, camera),
                        target,
                        ACTIVE,
                    );
                }
                MarkerBadge::frame(
                    painter,
                    Rect::from_center_size(target, Vec2::splat(21.)),
                    ACTIVE,
                );
            }
        }
        if (release || !down)
            && let Some(drag) = self.drag.take()
        {
            let Some(at) = drag.at.filter(|_| enabled) else {
                // Pressing and releasing an off-map badge only selects it.
                if !enabled || drag.start.is_some() {
                    self.message = tr!(workspace.released_outside_valid_map_cells_node).into();
                }
                return;
            };
            if drag.index.is_some() && drag.origin == at {
                return;
            }
            let result = if let Some(i) = drag.index {
                editor.edit_document(
                    scene,
                    crate::i18n::source!(workspace.edit_base_nodes),
                    |doc| base_nodes::move_node(doc, &self.house, i, at),
                )
            } else if scene
                .catalog
                .object_types
                .get("Structures")
                .is_some_and(|ids| ids.contains(&self.building))
            {
                editor
                    .edit_document(
                        scene,
                        crate::i18n::source!(workspace.edit_base_nodes),
                        |doc| base_nodes::append(doc, &self.house, &self.building, at),
                    )
                    .map(|i| self.selected = Some(i))
            } else {
                Err(anyhow::anyhow!(tr!(
                    workspace.choose_registered_building_type
                )))
            };
            self.finish(result, editor, scene, tr!(workspace.edit_base_nodes));
        }
    }
}

#[cfg(test)]
mod tests;
