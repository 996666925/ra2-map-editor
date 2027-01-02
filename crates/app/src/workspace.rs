//! Presentation-only docking. Business state stays in MapView/Editor.
use std::collections::BTreeSet;

use eframe::{egui, egui_wgpu};
use egui_tiles::{Behavior, Container, Linear, LinearDir, Tile, TileId, Tiles, Tree};
use serde::{Deserialize, Serialize};

use crate::{i18n::tr, map_view::MapView, ui_theme as theme};

mod tabs;

const STORAGE_KEY: &str = "editor-workspaces";
const VERSION: u32 = 2;
const COMPACT_WIDTH: f32 = 1050.;
const GAP: f32 = 4.;
const TAB_HEIGHT: f32 = 26.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
enum Pane {
    Tools,
    Map,
    Inspector,
    Materials,
    Components,
    Interface,
    Properties,
    Hierarchy,
}

impl Pane {
    fn title(self) -> &'static str {
        match self {
            Self::Tools => tr!(workspace.tool_parameters),
            Self::Map => tr!(workspace.map_canvas),
            Self::Inspector => tr!(common.inspector),
            Self::Materials => tr!(workspace.terrain_tiles),
            Self::Components => tr!(layout.layers),
            Self::Interface => tr!(workspace.interface_canvas),
            Self::Properties => tr!(workspace.interface_properties),
            Self::Hierarchy => tr!(workspace.scene_hierarchy),
        }
    }

    fn is_canvas(self) -> bool {
        matches!(self, Self::Map | Self::Interface)
    }

    fn glyph(self) -> theme::Glyph {
        use theme::Glyph;
        match self {
            Self::Hierarchy | Self::Components => Glyph::Hierarchy,
            Self::Map => Glyph::Map,
            Self::Interface => Glyph::Canvas,
            Self::Tools => Glyph::Settings,
            Self::Inspector | Self::Properties => Glyph::Inspector,
            Self::Materials => Glyph::Assets,
        }
    }

    fn minimum(self) -> egui::Vec2 {
        match self {
            Self::Tools => egui::vec2(248., 80.),
            Self::Hierarchy => egui::vec2(190., 115.),
            Self::Inspector => egui::vec2(218., 80.),
            Self::Components => egui::vec2(210., 80.),
            Self::Properties => egui::vec2(220., 80.),
            Self::Materials => egui::vec2(200., 170.),
            Self::Map | Self::Interface => egui::vec2(240., 220.),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Kind {
    interface: bool,
    compact: bool,
}

impl Kind {
    fn at(index: usize) -> Self {
        Self {
            interface: index >= 2,
            compact: index % 2 == 1,
        }
    }

    fn index(self) -> usize {
        usize::from(self.interface) * 2 + usize::from(self.compact)
    }

    fn id(self) -> egui::Id {
        egui::Id::unique(("editor-workspace-v1", self.index()))
    }

    fn panes(self) -> &'static [Pane] {
        if self.interface {
            &[Pane::Components, Pane::Interface, Pane::Properties]
        } else {
            &[
                Pane::Tools,
                Pane::Map,
                Pane::Inspector,
                Pane::Materials,
                Pane::Hierarchy,
            ]
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Layout {
    tree: Tree<Pane>,
    hidden: BTreeSet<Pane>,
}

fn split(tiles: &mut Tiles<Pane>, dir: LinearDir, children: Vec<(TileId, f32)>) -> TileId {
    let mut linear = Linear::new(dir, children.iter().map(|(id, _)| *id).collect());
    for (id, share) in children {
        linear.shares[id] = share;
    }
    tiles.insert_container(Container::Linear(linear))
}

impl Layout {
    fn new(kind: Kind) -> Self {
        let mut layout = Self::base(kind);
        layout.add_hierarchy(kind);
        layout
    }

    // Start with the original docking groups so a fresh workspace and an
    // upgraded workspace use exactly the same placement rules.
    fn base(kind: Kind) -> Self {
        let mut tiles = Tiles::default();
        let [left, canvas, right] = if kind.interface {
            [Pane::Components, Pane::Interface, Pane::Properties]
        } else {
            [Pane::Tools, Pane::Map, Pane::Inspector]
        }
        .map(|pane| tiles.insert_pane(pane));
        let materials = (!kind.interface).then(|| tiles.insert_pane(Pane::Materials));
        let left = tiles.insert_tab_tile(vec![left]);
        let canvas = tiles.insert_tab_tile(vec![canvas]);
        let materials = materials.map(|id| tiles.insert_tab_tile(vec![id]));
        let root = if kind.compact {
            if let Some(Tile::Container(Container::Tabs(tabs))) = tiles.get_mut(left) {
                tabs.children.push(right);
            }
            // At the native minimum height, fixed toolbars leave too little
            // room to stack the map and materials. Keep auxiliary content on
            // the left so both the canvas and a full material row remain usable.
            let left = if let Some(materials) = materials {
                split(
                    &mut tiles,
                    LinearDir::Vertical,
                    vec![(left, 60.), (materials, 40.)],
                )
            } else {
                left
            };
            split(
                &mut tiles,
                LinearDir::Horizontal,
                vec![(left, 248.), (canvas, 648.)],
            )
        } else {
            let center = if let Some(materials) = materials {
                split(
                    &mut tiles,
                    LinearDir::Vertical,
                    vec![(canvas, 70.), (materials, 30.)],
                )
            } else {
                canvas
            };
            let right = tiles.insert_tab_tile(vec![right]);
            split(
                &mut tiles,
                LinearDir::Horizontal,
                vec![(left, 280.), (center, 720.), (right, 248.)],
            )
        };
        Self {
            tree: Tree::new(kind.id(), root, tiles),
            hidden: BTreeSet::new(),
        }
    }

    /// Preserve the existing split's ID and shares when upgrading a saved
    /// layout. Never separate tabs the user deliberately docked together.
    fn add_hierarchy(&mut self, kind: Kind) {
        if kind.interface {
            return;
        }
        let Some(tools) = self.pane_id(Pane::Tools) else {
            return;
        };
        let tiles = &mut self.tree.tiles;
        let Some(parent) = tiles.parent_of(tools) else {
            return;
        };
        let hierarchy = tiles.insert_pane(Pane::Hierarchy);
        if let Some(Tile::Container(Container::Tabs(tabs))) = tiles.get_mut(parent) {
            if kind.compact || tabs.children.len() > 1 || self.hidden.contains(&Pane::Tools) {
                tabs.children.push(hierarchy);
                return;
            }
            let upper = tiles.insert_tab_tile(vec![hierarchy]);
            let lower = tiles.insert_tab_tile(vec![tools]);
            let mut column = Linear::new(LinearDir::Vertical, vec![upper, lower]);
            column.shares[upper] = 41.;
            column.shares[lower] = 59.;
            *tiles.get_mut(parent).unwrap() = Tile::Container(Container::Linear(column));
        } else {
            // A legacy pane without a tabs container can occur mid-drag.
            let tabs = tiles.insert_tab_tile(vec![tools, hierarchy]);
            if let Some(Tile::Container(container)) = tiles.get_mut(parent) {
                let _ = container.replace_child(tools, tabs);
            }
        }
    }

    fn pane_id(&self, pane: Pane) -> Option<TileId> {
        self.tree
            .tiles
            .iter()
            .find_map(|(id, tile)| (tile == &Tile::Pane(pane)).then_some(*id))
    }

    fn reveal(&mut self, pane: Pane) {
        self.hidden.remove(&pane);
        if let Some(id) = self.pane_id(pane) {
            self.tree.set_visible(id, true);
        }
        self.tree.make_active(|_, tile| tile == &Tile::Pane(pane));
    }

    fn set_visibility(&mut self, pane: Pane, visible: bool) {
        if visible {
            self.reveal(pane);
        } else {
            self.hidden.insert(pane);
            if let Some(id) = self.pane_id(pane) {
                self.tree.set_visible(id, false);
            }
        }
    }

    fn sync_visibility(&mut self, materials: bool) {
        let ids: Vec<_> = self
            .tree
            .tiles
            .iter()
            .map(|(id, tile)| {
                let visible = match tile {
                    Tile::Pane(pane) => {
                        !self.hidden.contains(pane) && (*pane != Pane::Materials || materials)
                    }
                    Tile::Container(_) => true,
                };
                (*id, visible)
            })
            .collect();
        for (id, visible) in ids {
            self.tree.set_visible(id, visible);
        }
    }

    /// Reject malformed graphs before any recursive egui_tiles operation.
    fn valid(&self, kind: Kind) -> bool {
        self.valid_for(kind.panes())
    }

    fn valid_for(&self, expected: &[Pane]) -> bool {
        fn visit(
            layout: &Layout,
            id: TileId,
            seen: &mut BTreeSet<u64>,
            panes: &mut BTreeSet<Pane>,
        ) -> bool {
            if id.0 > 1_000_000 || !seen.insert(id.0) {
                return false;
            }
            match layout.tree.tiles.get(id) {
                Some(Tile::Pane(pane)) => panes.insert(*pane),
                Some(Tile::Container(container)) => {
                    if container.is_empty() {
                        return false;
                    }
                    if let Container::Linear(linear) = container
                        && linear
                            .shares
                            .iter()
                            .any(|(_, share)| !share.is_finite() || *share <= 0. || *share > 1e7)
                    {
                        return false;
                    }
                    if let Container::Tabs(tabs) = container
                        && tabs
                            .active
                            .is_some_and(|active| !tabs.children.contains(&active))
                    {
                        return false;
                    }
                    if matches!(container, Container::Grid(_)) {
                        return false;
                    }
                    container
                        .children()
                        .all(|child| visit(layout, *child, seen, panes))
                }
                None => false,
            }
        }
        let count = self.tree.tiles.iter().count();
        if count > 64
            || self
                .hidden
                .iter()
                .any(|p| p.is_canvas() || !expected.contains(p))
        {
            return false;
        }
        let mut seen = BTreeSet::new();
        let mut panes = BTreeSet::new();
        self.tree
            .root
            .is_some_and(|root| visit(self, root, &mut seen, &mut panes))
            && seen.len() == count
            && panes == expected.iter().copied().collect()
    }

    fn normalize(&mut self, kind: Kind) {
        // Drop serialized fixed pixel sizes, tree IDs and stale runtime rectangles.
        let mut tree = Tree::new(
            kind.id(),
            self.tree.root.unwrap(),
            std::mem::take(&mut self.tree.tiles),
        );
        tree.tiles.recompute_next_tile_id();
        tree.set_width(f32::INFINITY);
        tree.set_height(f32::INFINITY);
        self.tree = tree;
        self.sync_visibility(true);
    }

    fn constrain(&mut self, size: egui::Vec2) {
        fn minimum(tiles: &Tiles<Pane>, id: TileId) -> egui::Vec2 {
            if !tiles.is_visible_in_layout(id) {
                return egui::Vec2::ZERO;
            }
            match tiles.get(id) {
                Some(Tile::Pane(pane)) => pane.minimum(),
                Some(Tile::Container(container)) => {
                    let children: Vec<_> = container
                        .children()
                        .filter(|id| tiles.is_visible_in_layout(**id))
                        .map(|id| minimum(tiles, *id))
                        .collect();
                    match container {
                        Container::Tabs(_) => {
                            children.into_iter().fold(egui::Vec2::ZERO, |a, b| a.max(b))
                                + egui::vec2(0., TAB_HEIGHT)
                        }
                        Container::Linear(linear) => {
                            let axis = usize::from(linear.dir == LinearDir::Vertical);
                            let mut result = egui::Vec2::ZERO;
                            for child in &children {
                                result[axis] += child[axis];
                                result[1 - axis] = result[1 - axis].max(child[1 - axis]);
                            }
                            result[axis] += GAP * children.len().saturating_sub(1) as f32;
                            result
                        }
                        Container::Grid(_) => egui::Vec2::ZERO,
                    }
                }
                None => egui::Vec2::ZERO,
            }
        }
        fn apply(tiles: &mut Tiles<Pane>, id: TileId, size: egui::Vec2) {
            let Some(Tile::Container(container)) = tiles.get(id) else {
                return;
            };
            let children: Vec<_> = container
                .children()
                .copied()
                .filter(|id| tiles.is_visible_in_layout(*id))
                .collect();
            if children.is_empty() {
                return;
            }
            let axis = if let Container::Linear(linear) = container {
                Some(usize::from(linear.dir == LinearDir::Vertical))
            } else {
                None
            };
            if let Some(axis) = axis {
                let available =
                    (size[axis] - GAP * children.len().saturating_sub(1) as f32).max(1.);
                let minima: Vec<_> = children
                    .iter()
                    .map(|id| minimum(tiles, *id)[axis])
                    .collect();
                let shares = if let Some(Tile::Container(Container::Linear(linear))) = tiles.get(id)
                {
                    children
                        .iter()
                        .map(|child| linear.shares[*child])
                        .collect::<Vec<_>>()
                } else {
                    unreachable!()
                };
                let lengths = fit_lengths(&shares, &minima, available);
                if let Some(Tile::Container(Container::Linear(linear))) = tiles.get_mut(id) {
                    let total: f32 = shares.iter().sum();
                    for (child, length) in children.iter().zip(&lengths) {
                        let share = (length / available * total).max(0.001);
                        // Do not slowly mutate saved ratios through float roundoff
                        // when no minimum constraint actually changed the split.
                        if (share - linear.shares[*child]).abs() > total * 0.00001 {
                            linear.shares[*child] = share;
                        }
                    }
                }
                for (child, length) in children.into_iter().zip(lengths) {
                    let mut child_size = size;
                    child_size[axis] = length;
                    apply(tiles, child, child_size);
                }
            } else {
                for child in children {
                    apply(
                        tiles,
                        child,
                        (size - egui::vec2(0., TAB_HEIGHT)).max(egui::Vec2::ZERO),
                    );
                }
            }
        }
        if let Some(root) = self.tree.root {
            apply(&mut self.tree.tiles, root, size);
        }
    }
}

/// Water-fill while respecting different pane minima; degrade proportionally
/// only when the viewport cannot physically fit their sum.
fn fit_lengths(shares: &[f32], minima: &[f32], available: f32) -> Vec<f32> {
    let total_min: f32 = minima.iter().sum();
    if total_min >= available {
        return minima
            .iter()
            .map(|m| available * m / total_min.max(1.))
            .collect();
    }
    let mut result = vec![0.; shares.len()];
    let mut pending: Vec<_> = (0..shares.len()).collect();
    let mut remaining = available;
    loop {
        let total: f32 = pending.iter().map(|i| shares[*i]).sum();
        let fixed: Vec<_> = pending
            .iter()
            .copied()
            .filter(|i| remaining * shares[*i] / total < minima[*i])
            .collect();
        if fixed.is_empty() {
            for i in pending {
                result[i] = remaining * shares[i] / total;
            }
            break;
        }
        for i in fixed {
            result[i] = minima[i];
            remaining -= minima[i];
            pending.retain(|j| *j != i);
        }
    }
    result
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    layouts: [Layout; 4],
}

#[derive(Clone)]
pub(crate) struct Workspace {
    layouts: [Layout; 4],
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            layouts: std::array::from_fn(|i| Layout::new(Kind::at(i))),
        }
    }
}

impl Workspace {
    pub(crate) fn restore(storage: Option<&dyn eframe::Storage>) -> Self {
        let Some(saved) = storage.and_then(|s| eframe::get_value::<Saved>(s, STORAGE_KEY)) else {
            return Self::default();
        };
        if !matches!(saved.version, 1 | VERSION) {
            return Self::default();
        }
        let mut workspace = Self {
            layouts: saved.layouts,
        };
        for (i, layout) in workspace.layouts.iter_mut().enumerate() {
            let kind = Kind::at(i);
            if saved.version == 1 && !kind.interface {
                let legacy = [Pane::Tools, Pane::Map, Pane::Inspector, Pane::Materials];
                if layout.valid_for(&legacy) {
                    layout.tree.tiles.recompute_next_tile_id();
                    layout.add_hierarchy(kind);
                }
            }
            if layout.valid(kind) {
                layout.normalize(kind);
            } else {
                *layout = Layout::new(kind);
            }
        }
        workspace
    }

    pub(crate) fn save(&self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(
            storage,
            STORAGE_KEY,
            &Saved {
                version: VERSION,
                layouts: self.layouts.clone(),
            },
        );
    }

    fn kind(view: &MapView, width: f32) -> Kind {
        Kind {
            interface: view.layout_workspace_active(),
            compact: width < COMPACT_WIDTH,
        }
    }

    pub(crate) fn menu(&mut self, ui: &mut egui::Ui, view: &MapView) {
        let kind = Self::kind(view, ui.ctx().content_rect().width());
        ui.add_enabled_ui(!view.workspace_locked(), |ui| {
            ui.menu_button(tr!(workspace.workspace), |ui| {
                let layout = &mut self.layouts[kind.index()];
                for &pane in kind.panes() {
                    if pane.is_canvas() {
                        if ui
                            .button(if pane == Pane::Map {
                                tr!(workspace.return_map_canvas)
                            } else {
                                tr!(workspace.return_interface_canvas)
                            })
                            .clicked()
                        {
                            layout.reveal(pane);
                            ui.close();
                        }
                    } else {
                        let mut visible = !layout.hidden.contains(&pane);
                        if crate::ui_theme::check(ui, &mut visible, pane.title()).changed() {
                            layout.set_visibility(pane, visible);
                        }
                    }
                }
                ui.separator();
                if ui.button(tr!(workspace.reset_workspace_layout)).clicked() {
                    self.layouts[kind.index()] = Layout::new(kind);
                    ui.close();
                }
                ui.small(tr!(workspace.drag_tabs_dock_panels_drag_separators));
            });
        });
    }

    #[cfg(test)]
    pub(crate) fn panel_rects(&self, view: &MapView, width: f32) -> [egui::Rect; 4] {
        let layout = &self.layouts[Self::kind(view, width).index()];
        let rect = |pane| {
            let Some(id) = layout.pane_id(pane) else {
                return egui::Rect::NOTHING;
            };
            if !layout.tree.is_visible(id) {
                return egui::Rect::NOTHING;
            }
            let parent = layout
                .tree
                .tiles
                .iter()
                .find_map(|(parent, tile)| {
                    if let Tile::Container(Container::Tabs(tabs)) = tile {
                        tabs.children.contains(&id).then_some(*parent)
                    } else {
                        None
                    }
                })
                .unwrap_or(id);
            layout
                .tree
                .tiles
                .rect(parent)
                .unwrap_or(egui::Rect::NOTHING)
        };
        if view.layout_workspace_active() {
            [
                rect(Pane::Components),
                rect(Pane::Properties),
                egui::Rect::NOTHING,
                rect(Pane::Interface),
            ]
        } else {
            [
                rect(Pane::Tools),
                rect(Pane::Inspector),
                rect(Pane::Materials),
                rect(Pane::Map),
            ]
        }
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut egui::Ui,
        view: &mut MapView,
        gpu: Option<&egui_wgpu::RenderState>,
    ) {
        view.clear_workspace_rects();
        // Match the header menu even when the central panel has inner margins.
        let kind = Self::kind(view, ui.ctx().content_rect().width());
        // Preview uses the full work area. Leave the user's dock tree untouched.
        if kind.interface && crate::map_ui_layout::view::Configuration::read(ui.ctx()).preview_only
        {
            view.layout_workspace(ui);
            view.finish_workspace_frame();
            return;
        }
        let materials_available = !kind.interface && view.terrain_materials_available();
        let (had_analysis, was_measuring) = view.analysis_mode();
        let layout = &mut self.layouts[kind.index()];
        layout.sync_visibility(materials_available);
        let rect = ui.available_rect_before_wrap();
        layout.constrain(rect.size());
        let mut behavior = WorkspaceBehavior {
            view,
            gpu,
            dragging: layout.tree.dragged_id(ui.ctx()).is_some(),
            locked: false,
            located: false,
            hidden: &mut layout.hidden,
        };
        behavior.locked = behavior.view.workspace_locked();
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            layout.tree.ui(&mut behavior, ui)
        });
        behavior.view.finish_workspace_frame();
        let (analysis_open, measuring) = behavior.view.analysis_mode();
        if !kind.interface && ((!had_analysis && analysis_open) || (!was_measuring && measuring)) {
            layout.reveal(Pane::Tools);
            layout.reveal(Pane::Map);
            ui.ctx().request_repaint();
        } else if behavior.located {
            // In a compact layout the inspector shares the hierarchy's tab strip.
            // Respect explicitly hidden panels and keep the map visible if the
            // user has docked the inspector together with it.
            if !layout.hidden.contains(&Pane::Inspector) {
                layout.reveal(Pane::Inspector);
            }
            layout.reveal(Pane::Map);
            ui.ctx().request_repaint();
        }
    }
}

struct WorkspaceBehavior<'a> {
    view: &'a mut MapView,
    gpu: Option<&'a egui_wgpu::RenderState>,
    dragging: bool,
    locked: bool,
    located: bool,
    hidden: &'a mut BTreeSet<Pane>,
}

impl Behavior<Pane> for WorkspaceBehavior<'_> {
    fn pane_ui(
        &mut self,
        ui: &mut egui::Ui,
        _id: TileId,
        pane: &mut Pane,
    ) -> egui_tiles::UiResponse {
        // Absolute content IDs survive docking into another parent container.
        let mut content = egui::Ui::new(
            ui.ctx().clone(),
            egui::Id::unique(("workspace-pane", *pane)),
            egui::UiBuilder::new()
                .layer_id(ui.layer_id())
                .accessibility_parent(ui.unique_id())
                .max_rect(ui.max_rect()),
        );
        content.set_clip_rect(ui.clip_rect().intersect(ui.max_rect()));
        if !ui.is_enabled() {
            content.disable();
        }
        if pane.is_canvas() {
            content.add_enabled_ui(!self.dragging, |ui| match pane {
                Pane::Map => self.view.workspace_canvas(ui, self.gpu),
                Pane::Interface => self.view.layout_workspace(ui),
                _ => unreachable!(),
            });
        } else {
            theme::panel_frame().show(&mut content, |ui| {
                ui.set_min_size(ui.available_size());
                match pane {
                    Pane::Tools => self.view.toolbox(ui),
                    Pane::Hierarchy => self.located = self.view.hierarchy(ui),
                    Pane::Inspector => self.view.inspector(ui),
                    Pane::Materials => self.view.terrain_materials(ui),
                    Pane::Components => self.view.layout_components(ui),
                    Pane::Properties => {
                        egui::ScrollArea::vertical()
                            .id_salt("map-interface-properties-scroll")
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.view.layout_properties(ui));
                    }
                    _ => unreachable!(),
                }
            });
        }
        egui_tiles::UiResponse::None
    }

    fn tab_ui(
        &mut self,
        tiles: &mut Tiles<Pane>,
        ui: &mut egui::Ui,
        id: egui::Id,
        tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Response {
        tabs::tab_ui(self, tiles, ui, id, tile_id, state)
    }
    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> egui::Color32 {
        theme::TAB_BAR
    }
    fn resize_stroke(
        &self,
        ui: &egui::Ui,
        id: egui::Id,
        state: egui::HighlightState,
    ) -> egui::Stroke {
        ui.resize_line_stroke(id, state, egui::Stroke::new(GAP, theme::BACKGROUND))
    }
    fn tab_bar_hline_stroke(&self, _visuals: &egui::Visuals) -> egui::Stroke {
        egui::Stroke::NONE
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        pane.title().into()
    }
    fn gap_width(&self, _style: &egui::Style) -> f32 {
        GAP
    }
    fn tab_bar_height(&self, _style: &egui::Style) -> f32 {
        TAB_HEIGHT
    }
    fn preview_dragged_panes(&self) -> bool {
        false
    }
    fn min_size(&self) -> f32 {
        80.
    }
    fn is_tab_closable(&self, tiles: &Tiles<Pane>, id: TileId) -> bool {
        !self.locked && tiles.get_pane(&id).is_some_and(|p| !p.is_canvas())
    }
    fn on_tab_close(&mut self, tiles: &mut Tiles<Pane>, id: TileId) -> bool {
        if let Some(Tile::Pane(pane)) = tiles.get(id) {
            self.hidden.insert(*pane);
        }
        false // Hide next frame, never destroy a pane or its edit state.
    }
    fn is_tile_draggable(&self, tiles: &Tiles<Pane>, id: TileId) -> bool {
        !self.locked && tiles.get_pane(&id).is_some_and(|p| !p.is_canvas())
    }
    fn is_container_resizable(&self, _tiles: &Tiles<Pane>, _id: TileId) -> bool {
        !self.locked
    }
    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests;
