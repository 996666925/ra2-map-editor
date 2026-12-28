//! A searchable view over the editor's cached map markers. The tree stores
//! indices, never a second document or references into a replaced scene.
use super::*;
use crate::editing::{Editor, Marker};
use crate::i18n::{Language, selected_language};
use egui::{Color32, class::HasClasses as _, vec2};
use std::collections::BTreeSet;

const HEIGHT: f32 = 21.;

struct Group {
    label: &'static str,
    color: Color32,
    icon: Icon,
    markers: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Hierarchy {
    filter: String,
    revision: Option<(u64, u64, usize, Language)>,
    groups: Vec<Group>,
    collapsed: BTreeSet<usize>,
    search_collapsed: BTreeSet<usize>,
    selection: Option<u64>,
}

impl Hierarchy {
    fn rebuild(&mut self, editor: &Editor) {
        let categories = [
            (
                "Structures",
                tr!(common.buildings),
                theme::BLUE,
                Icon::Building,
            ),
            ("Units", tr!(editing.vehicles), theme::MINT, Icon::Vehicle),
            (
                "Infantry",
                tr!(editing.infantry),
                theme::GREEN,
                Icon::Infantry,
            ),
            (
                "Aircraft",
                tr!(editing.aircraft),
                theme::PINK,
                Icon::Aircraft,
            ),
            (
                "Terrain",
                tr!(editing.trees_terrain_objects),
                theme::GREEN,
                Icon::Tree,
            ),
            ("Smudge", tr!(editing.smudges), theme::WARNING, Icon::Ore),
            (
                "Waypoints",
                tr!(common.waypoints),
                theme::WARNING,
                Icon::Flag,
            ),
        ];
        let needle = self.filter.trim().to_lowercase();
        self.groups = categories
            .iter()
            .map(|&(_, label, color, icon)| Group {
                label,
                color,
                icon,
                markers: Vec::new(),
            })
            .collect();
        let markers = editor.marker_geometry();
        for (index, marker) in markers.iter().enumerate() {
            let Some(record) = editor.records().get(&marker.id) else {
                continue;
            };
            let Some(group) = categories.iter().position(|g| g.0 == record.section) else {
                continue;
            };
            if needle.is_empty()
                || marker.label.to_lowercase().contains(&needle)
                || record.type_id().to_lowercase().contains(&needle)
                || self.groups[group].label.to_lowercase().contains(&needle)
                || format!("{},{}", marker.cell[0], marker.cell[1]).contains(&needle)
            {
                self.groups[group].markers.push(index);
            }
        }
        // Depth order is right for painting. In the tree use object IDs and
        // numeric waypoint order so the list doesn't jump as objects move.
        for group in &mut self.groups {
            group.markers.sort_unstable_by_key(|&index| {
                let marker = &markers[index];
                let number = if marker.waypoint {
                    editor.records()[&marker.id]
                        .key
                        .parse::<u32>()
                        .unwrap_or_default()
                } else {
                    0
                };
                (number, marker.id)
            });
        }
    }

    fn search(&mut self, ui: &mut egui::Ui) -> bool {
        ui.horizontal(|ui| {
            let clear = !self.filter.is_empty();
            let reserve = 23.
                + ui.spacing().item_spacing.x
                + if clear {
                    21. + ui.spacing().item_spacing.x
                } else {
                    0.
                };
            let search = ui
                .add_sized(
                    [(ui.available_width() - reserve).max(0.), 21.],
                    theme::search(&mut self.filter, tr!(workspace.search_scene)),
                )
                .accessible_name(tr!(workspace.search_scene));
            if clear
                && ui
                    .add_sized([21., 21.], egui::Button::new("×").frame(false))
                    .accessible_name(tr!(common.clear_search))
                    .on_hover_text(tr!(common.clear_search))
                    .clicked()
            {
                self.filter.clear();
                search.request_focus();
                return true;
            }
            let collapsed = if self.filter.trim().is_empty() {
                &mut self.collapsed
            } else {
                &mut self.search_collapsed
            };
            let expand = self
                .groups
                .iter()
                .enumerate()
                .all(|(i, g)| g.markers.is_empty() || collapsed.contains(&i));
            let (symbol, label) = if expand {
                (theme::Glyph::Expand, tr!(workspace.expand_all))
            } else {
                (theme::Glyph::Collapse, tr!(workspace.collapse_all))
            };
            ui.spacing_mut().button_padding = vec2(2., 2.);
            if ui
                .add(egui::Button::new(symbol.atom(theme::TEXT)).frame(false))
                .accessible_name(label)
                .on_hover_text(label)
                .clicked()
            {
                if expand {
                    collapsed.clear()
                } else {
                    collapsed.extend(0..self.groups.len())
                }
            }
            search.changed()
        })
        .inner
    }

    fn show(&mut self, ui: &mut egui::Ui, editor: &Editor, generation: u64) -> Option<u64> {
        let markers = editor.marker_geometry();
        let revision = (
            generation,
            editor.visual_revision(),
            markers.len(),
            selected_language(),
        );
        let first = self.revision.is_none();
        let changed = self.search(ui);
        if changed {
            self.search_collapsed.clear();
        }
        if changed || self.revision != Some(revision) {
            self.rebuild(editor);
            self.revision = Some(revision);
        }
        // Keep every category within reach on dense maps. The last nonempty
        // group can use the remaining rows without pushing another one away.
        if first && let Some(last) = self.groups.iter().rposition(|g| !g.markers.is_empty()) {
            let mut space = (ui.available_height() / (HEIGHT + 1.)).floor() as usize;
            space =
                space.saturating_sub(self.groups.iter().filter(|g| !g.markers.is_empty()).count());
            for (index, group) in self.groups[..last].iter().enumerate() {
                if group.markers.len() > space {
                    self.collapsed.insert(index);
                } else {
                    space -= group.markers.len();
                }
            }
        }
        let collapsed = if self.filter.trim().is_empty() {
            &mut self.collapsed
        } else {
            &mut self.search_collapsed
        };
        if self.groups.iter().all(|g| g.markers.is_empty()) {
            ui.weak(if markers.is_empty() {
                tr!(workspace.empty_scene)
            } else {
                tr!(workspace.no_scene_matches)
            });
            return None;
        }
        let selected = editor.selected;
        let reveal = selected != self.selection;
        self.selection = selected;
        let mut count = 0;
        let mut target = None;
        for (index, group) in self.groups.iter().enumerate() {
            if group.markers.is_empty() {
                continue;
            }
            count += 1;
            if reveal
                && let Some(id) = selected
                && let Some(offset) = group.markers.iter().position(|&i| markers[i].id == id)
            {
                collapsed.remove(&index);
                target = Some(count + offset);
            }
            if !collapsed.contains(&index) {
                count += group.markers.len();
            }
        }
        ui.spacing_mut().item_spacing = vec2(4., 1.);
        ui.spacing_mut().interact_size.y = HEIGHT;
        ui.spacing_mut().button_padding = vec2(4., 2.);
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("scene-tree")
            .auto_shrink([false, false]);
        if let Some(row) = target {
            scroll = scroll.vertical_scroll_offset(
                (row as f32 * (HEIGHT + 1.) - ui.available_height() * 0.5).max(0.),
            );
        } else if first || changed {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        let mut clicked = None;
        let mut toggle = None;
        scroll.show_rows(ui, HEIGHT, count, |ui, visible| {
            let mut row = 0;
            for (index, group) in self.groups.iter().enumerate() {
                if group.markers.is_empty() {
                    continue;
                }
                let expanded = !collapsed.contains(&index);
                if visible.contains(&row) && group.header(ui, expanded) {
                    toggle = Some(index);
                }
                row += 1;
                if !expanded {
                    continue;
                }
                let end = row + group.markers.len();
                for item in visible.start.max(row)..visible.end.min(end) {
                    let marker = &markers[group.markers[item - row]];
                    if group.item(ui, marker, Some(marker.id) == selected) {
                        clicked = Some(marker.id);
                    }
                }
                row = end;
            }
        });
        if let Some(index) = toggle {
            if !collapsed.remove(&index) {
                collapsed.insert(index);
            }
            ui.ctx().request_repaint();
        }
        clicked
    }
}

impl Group {
    fn header(&self, ui: &mut egui::Ui, expanded: bool) -> bool {
        let arrow = if expanded { "▾" } else { "▸" };
        let count = RichText::new(self.markers.len().to_string())
            .size(11.)
            .color(theme::MUTED);
        let button = egui::Button::selectable(
            false,
            (
                arrow,
                theme::Glyph::Folder.atom(theme::WARNING),
                self.label,
                egui::Atom::grow(),
                count,
            ),
        )
        .with_class("editor-row")
        .truncate();
        ui.add_sized([ui.available_width(), HEIGHT], button)
            .accessible_name(format!("{} ({})", self.label, self.markers.len()))
            .clicked()
    }

    fn item(&self, ui: &mut egui::Ui, marker: &Marker, selected: bool) -> bool {
        let [x, y] = marker.cell;
        let at = format!("{x},{y}");
        let label = format!("{} · {at}", marker.label);
        let (icon, color) = (self.icon, self.color);
        let symbol = egui::Atom::paint(vec2(16., 16.), move |ui, args| {
            theme::icon(&ui.painter_at(args.rect), args.rect, icon, color);
        });
        let atoms = (
            egui::Atom::paint(vec2(14., HEIGHT - 4.), |ui, args| {
                ui.painter().vline(
                    args.rect.center().x,
                    args.rect.y_range().expand(3.),
                    egui::Stroke::new(1., theme::BORDER),
                );
            }),
            symbol,
            marker.label.as_str(),
            egui::Atom::grow(),
            RichText::new(at).monospace().size(11.).color(if selected {
                Color32::WHITE
            } else {
                theme::MUTED
            }),
        );
        ui.push_id(marker.id, |ui| {
            ui.add_sized(
                [ui.available_width(), HEIGHT],
                egui::Button::selectable(selected, atoms)
                    .with_class("editor-row")
                    .truncate(),
            )
            .accessible_name(&label)
            .on_hover_text(format!("{label}\n{}", tr!(workspace.locate_object)))
            .clicked()
        })
        .inner
    }
}

impl MapView {
    pub(crate) fn hierarchy(&mut self, ui: &mut egui::Ui) -> bool {
        let Some(scene) = &self.scene else {
            return false;
        };
        let enabled = !self.editing_blocked()
            && !self.workspace_locked()
            && !self.loading
            && !self.editor.sketch.active;
        let Some(id) = ui
            .add_enabled_ui(enabled, |ui| {
                self.workbench
                    .hierarchy
                    .show(ui, &self.editor, self.generation)
            })
            .inner
        else {
            return false;
        };
        let Some(at) = self.editor.records().get(&id).and_then(|r| r.cell()) else {
            return false;
        };
        if !self.editor.select_from_canvas(Some(id)) {
            return false;
        }
        self.editor.activate_tool(Tool::Select);
        self.selected = None;
        if let Some(center) = ra2_map_scene::radar::current_cell_position(
            scene,
            self.editor.document(),
            at,
            self.editor.flat_view,
        ) {
            self.fit = false;
            self.center = center;
        }
        self.workbench.inspector.show_selection();
        true
    }
}
