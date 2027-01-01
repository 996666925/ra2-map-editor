//! Sketch strokes stay independent until an agent supplies generated terrain materials.
use super::*;
use ra2_map_scene::{bridge_tools::BridgeKind, cliff_tools};
use serde::{Deserialize, Serialize};

mod draw;
mod files;
mod palette;
mod slopes;
mod snapshot;
use palette::{GroundPalette, PaletteEditor};
pub use snapshot::SketchGround;
#[cfg(test)]
mod tests;
mod ui;

#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord, Serialize, Deserialize)]
enum Layer {
    Ground,
    Roads,
    Deposits,
    Notes,
}
impl Layer {
    const ALL: [Self; 4] = [Self::Ground, Self::Roads, Self::Deposits, Self::Notes];
    fn label(self) -> &'static str {
        match self {
            Self::Ground => tr!(terrain.sketch_ground),
            Self::Roads => tr!(terrain.roads_bridges),
            Self::Deposits => tr!(terrain.sketch_deposits),
            Self::Notes => tr!(terrain.sketch_notes),
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash,
)]
pub enum SketchKind {
    #[default]
    Water,
    Land,
    Plateau,
    Height(u8),
    Paved,
    Dirt,
    Ore,
    Gems,
    Base,
    Forbidden,
    Custom(u32),
    Bridge(BridgeKind),
}
use SketchKind as Kind;
impl Kind {
    fn layer(self) -> Layer {
        match self {
            Self::Paved | Self::Dirt | Self::Bridge(_) => Layer::Roads,
            Self::Ore | Self::Gems => Layer::Deposits,
            Self::Base | Self::Forbidden => Layer::Notes,
            _ => Layer::Ground,
        }
    }
    fn choices(level: u8) -> [Self; 14] {
        [
            Self::Water,
            Self::Land,
            Self::Plateau,
            Self::Height(level),
            Self::Paved,
            Self::Dirt,
            Self::Bridge(BridgeKind::LowConcrete),
            Self::Bridge(BridgeKind::LowWood),
            Self::Bridge(BridgeKind::HighConcrete),
            Self::Bridge(BridgeKind::HighWood),
            Self::Ore,
            Self::Gems,
            Self::Base,
            Self::Forbidden,
        ]
    }
    fn label(self) -> &'static str {
        match self {
            Self::Custom(_) => tr!(terrain.sketch_custom_region),
            Self::Water => tr!(terrain.sketch_water),
            Self::Land => tr!(terrain.sketch_land),
            Self::Plateau => tr!(terrain.sketch_plateau),
            Self::Height(_) => tr!(terrain.sketch_height),
            Self::Bridge(kind) => crate::i18n::text(kind.name()),
            Self::Paved => tr!(terrain.sketch_paved),
            Self::Dirt => tr!(terrain.sketch_dirt),
            Self::Ore => tr!(common.ore),
            Self::Gems => tr!(common.gems),
            Self::Base => tr!(terrain.sketch_base),
            Self::Forbidden => tr!(terrain.sketch_forbidden),
        }
    }
    fn color(self) -> Color32 {
        let [r, g, b] = match self {
            Self::Custom(_) => [105, 156, 170],
            Self::Water => [52, 151, 222],
            Self::Land => [125, 193, 120],
            Self::Plateau => [223, 137, 73],
            Self::Height(h) => [143 + h.min(28) * 4, 198 - h.min(28) * 3, 112],
            Self::Bridge(BridgeKind::LowConcrete) => [241, 242, 252],
            Self::Bridge(BridgeKind::LowWood) => [231, 167, 92],
            Self::Bridge(BridgeKind::HighConcrete) => [159, 215, 247],
            Self::Bridge(BridgeKind::HighWood) => [196, 117, 53],
            Self::Paved => [255, 212, 100],
            Self::Dirt => [196, 145, 106],
            Self::Ore => [249, 185, 46],
            Self::Gems => [202, 131, 255],
            Self::Base => [74, 232, 206],
            Self::Forbidden => [255, 100, 112],
        };
        Color32::from_rgb(r, g, b)
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Pen {
    #[default]
    Brush,
    Line,
    Rect,
    Outline,
    Fill,
    Erase,
    Sample,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Road {
    start: Cell,
    end: Cell,
    kind: Kind,
}

#[derive(Default)]
struct Draft {
    palette: GroundPalette,
    paint: BTreeMap<(Layer, Cell), Kind>,
    roads: Vec<Road>,
}

struct Stroke {
    interaction_id: String,
    start: Cell,
    last: Cell,
    cells: BTreeSet<Cell>,
    path: Vec<Cell>,
}

// Deltas keep small brush edits cheap even after a full-map import.
type PaintDelta = ((Layer, Cell), Option<Kind>, Option<Kind>);

struct Change {
    before_id: u64,
    after_id: u64,
    palette: Option<Box<(GroundPalette, GroundPalette)>>,
    paint: Vec<PaintDelta>,
    roads: Option<(Vec<Road>, Vec<Road>)>,
}
impl Change {
    fn cost(&self) -> usize {
        self.paint.len() + self.roads.as_ref().map_or(0, |(a, b)| a.len() + b.len())
    }
}
pub struct SketchState {
    pub active: bool,
    kind: Kind,
    pen: Pen,
    last_area_pen: Pen,
    bridge: BridgeKind,
    reference_tab: bool,
    palette_editor: Option<PaletteEditor>,
    current_id: u64,
    saved_id: u64,
    file: Option<(PathBuf, Stamp)>,
    next_id: u64,
    level: u8,
    radius: u16,
    round: bool,
    visible: [bool; 4],
    opacity: f32,
    pub grid: bool,
    pub heights: bool,
    slopes: Option<slopes::Preview>,
    pub boundaries: bool,
    pub terrain: bool,
    reference: Option<files::Reference>,
    texture: Option<([bool; 4], egui::TextureHandle)>,
    draft: Draft,
    counts: [usize; 4],
    stroke: Option<Stroke>,
    undo: VecDeque<Change>,
    redo: Vec<Change>,
    message: String,
    error: bool,
}
impl Default for SketchState {
    fn default() -> Self {
        Self {
            active: false,
            kind: Kind::Water,
            pen: Pen::Brush,
            last_area_pen: Pen::Brush,
            bridge: BridgeKind::LowConcrete,
            reference_tab: false,
            palette_editor: None,
            current_id: 0,
            saved_id: 0,
            file: None,
            next_id: 1,
            level: 4,
            radius: 2,
            round: true,
            visible: [true; 4],
            opacity: 0.84,
            grid: true,
            heights: false,
            slopes: None,
            boundaries: true,
            terrain: true,
            reference: None,
            texture: None,
            draft: Draft::default(),
            counts: [0; 4],
            stroke: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            message: String::new(),
            error: false,
        }
    }
}

impl SketchState {
    pub fn customizing(&self) -> bool {
        self.active && self.palette_editor.is_some()
    }
    pub fn dirty(&self) -> bool {
        self.current_id != self.saved_id
    }
    pub fn error_message(&self) -> Option<&str> {
        (self.error && !self.message.is_empty()).then_some(&self.message)
    }
    pub fn has_visible_marks(&self) -> bool {
        self.visible
            .iter()
            .zip(self.counts)
            .any(|(&shown, n)| shown && n > 0)
    }
    fn uses_radius(&self) -> bool {
        self.pen == Pen::Erase
            || (self.kind.layer() != Layer::Roads && matches!(self.pen, Pen::Brush | Pen::Line))
    }
    pub fn drawing(&self) -> bool {
        self.stroke.is_some()
    }
    pub(super) fn interaction_summary(&self) -> Option<serde_json::Value> {
        let stroke = self.stroke.as_ref()?;
        // Outlines can retrace the same cells in a different order.
        let content = stroke.cells.iter().chain(&stroke.path).copied();
        Some(serde_json::json!({
            "id": stroke.interaction_id,
            "start": stroke.start, "last": stroke.last,
            "cells": stroke.cells.len(),
            "content_id": super::gesture::interaction_cells(content),
        }))
    }
    pub fn is_empty(&self) -> bool {
        self.draft.paint.is_empty() && self.draft.roads.is_empty()
    }
    pub fn cancel(&mut self) -> bool {
        self.stroke.take().is_some()
    }
    pub fn at(&self, at: Cell) -> Option<Kind> {
        for layer in Layer::ALL
            .into_iter()
            .rev()
            .filter(|&l| self.visible[l as usize])
        {
            if layer == Layer::Roads {
                if let Some(road) = self.draft.roads.iter().rev().find(|r| {
                    (0..2).all(|i| {
                        (r.start[i].min(r.end[i])..=r.start[i].max(r.end[i])).contains(&at[i])
                    }) && cell_line(r.start, r.end).contains(&at)
                }) {
                    return Some(road.kind);
                }
            } else if let Some(&kind) = self.draft.paint.get(&(layer, at)) {
                return Some(kind);
            }
        }
        None
    }
    fn select(&mut self, kind: Kind) {
        let was_road = self.kind.layer() == Layer::Roads;
        if !was_road && !matches!(self.pen, Pen::Erase | Pen::Sample) {
            self.last_area_pen = self.pen;
        }
        self.kind = kind;
        if let Kind::Bridge(bridge) = kind {
            self.bridge = bridge;
        }
        self.visible[kind.layer() as usize] = true;
        if let Kind::Height(level) = kind {
            self.level = level;
        }
        if kind.layer() == Layer::Roads {
            self.pen = Pen::Line;
        } else if was_road || matches!(self.pen, Pen::Sample | Pen::Erase) {
            self.pen = self.last_area_pen;
        }
    }
    fn update(&mut self, change: &Change, forward: bool) {
        for &(key, before, after) in &change.paint {
            let count = &mut self.counts[key.0 as usize];
            if self.draft.paint.remove(&key).is_some() {
                *count -= 1;
            }
            if let Some(kind) = if forward { after } else { before } {
                self.draft.paint.insert(key, kind);
                *count += 1;
            }
        }
        if let Some((old, new)) = &change.roads {
            self.draft.roads.clone_from(if forward { new } else { old });
            self.counts[Layer::Roads as usize] = self.draft.roads.len();
        }
        if let Some(pair) = &change.palette {
            self.draft
                .palette
                .clone_from(if forward { &pair.1 } else { &pair.0 });
            if !self.draft.palette.contains(self.kind) {
                self.kind = Kind::Water;
            }
            if let Some(image) = &mut self.reference {
                for (_, kind) in &mut image.colors {
                    if kind.is_some_and(|k| !self.draft.palette.contains(k)) {
                        *kind = None;
                    }
                }
            }
        }
        self.current_id = if forward {
            change.after_id
        } else {
            change.before_id
        };
        self.texture = None;
        self.message.clear();
    }
    fn record(
        &mut self,
        paint: impl IntoIterator<Item = ((Layer, Cell), Option<Kind>)>,
        roads: Option<Vec<Road>>,
    ) {
        self.record_with_palette(paint, roads, None);
    }
    fn record_with_palette(
        &mut self,
        paint: impl IntoIterator<Item = ((Layer, Cell), Option<Kind>)>,
        roads: Option<Vec<Road>>,
        palette: Option<GroundPalette>,
    ) {
        let paint: Vec<_> = paint
            .into_iter()
            .filter_map(|(key, next)| {
                let prev = self.draft.paint.get(&key).copied();
                (prev != next).then_some((key, prev, next))
            })
            .collect();
        let roads = roads
            .filter(|v| *v != self.draft.roads)
            .map(|v| (self.draft.roads.clone(), v));
        let palette = palette
            .filter(|p| *p != self.draft.palette)
            .map(|p| Box::new((self.draft.palette.clone(), p)));
        if paint.is_empty() && roads.is_none() && palette.is_none() {
            return;
        }
        let change = Change {
            before_id: self.current_id,
            after_id: self.next_id,
            palette,
            paint,
            roads,
        };
        self.next_id += 1;
        self.update(&change, true);
        self.redo.clear();
        self.undo.push_back(change);
        let mut cost: usize = self.undo.iter().map(Change::cost).sum();
        while self.undo.len() > 100 || (cost > 1_000_000 && self.undo.len() > 1) {
            cost -= self.undo.pop_front().unwrap().cost();
        }
    }
    fn replace(&mut self, mut draft: Draft) {
        let mut paint = Vec::new();
        for &key in self.draft.paint.keys() {
            paint.push((key, draft.paint.remove(&key)));
        }
        paint.extend(draft.paint.into_iter().map(|(k, v)| (k, Some(v))));
        self.record_with_palette(paint, Some(draft.roads), Some(draft.palette));
    }
    fn history(&mut self, redo: bool) {
        if self.cancel() {
            return;
        }
        if redo {
            if let Some(c) = self.redo.pop() {
                self.update(&c, true);
                self.undo.push_back(c);
            }
        } else if let Some(c) = self.undo.pop_back() {
            self.update(&c, false);
            self.redo.push(c);
        }
    }
    fn dab(&self, doc: &MapDocument, center: Cell, cells: &mut BTreeSet<Cell>) {
        let r = i32::from(self.radius);
        for x in -r..=r {
            for y in -r..=r {
                if self.round && x * x + y * y > r * r + r {
                    continue;
                }
                let [x, y] = [i32::from(center[0]) + x, i32::from(center[1]) + y];
                if x >= 0 && y >= 0 {
                    let at = [x as u16, y as u16];
                    if doc.contains_cell(at) {
                        cells.insert(at);
                    }
                }
            }
        }
    }
    fn fill(&self, doc: &MapDocument, start: Cell, cells: &mut BTreeSet<Cell>) {
        let layer = self.kind.layer();
        let source = self.draft.paint.get(&(layer, start));
        if source == Some(&self.kind) {
            return;
        }
        let mut queue = vec![start];
        while let Some(at) = queue.pop() {
            if doc.contains_cell(at)
                && self.draft.paint.get(&(layer, at)) == source
                && cells.insert(at)
            {
                queue.extend(terrain_tools::neighbors(at));
            }
        }
    }
    fn extend(&self, doc: &MapDocument, s: &mut Stroke, mut at: Cell) {
        // The native bridge tool uses the longer logical axis. Show the snapped
        // centerline immediately and never store a diagonal or off-map endpoint.
        if matches!(self.kind, Kind::Bridge(_)) && self.pen == Pen::Line {
            let cross = usize::from(s.start[0].abs_diff(at[0]) >= s.start[1].abs_diff(at[1]));
            at[cross] = s.start[cross];
            if !doc.contains_cell(at) {
                return;
            }
        }
        match self.pen {
            Pen::Fill => {
                if s.cells.is_empty() {
                    self.fill(doc, s.start, &mut s.cells);
                }
            }
            Pen::Outline => {
                if s.path.last() != Some(&at) {
                    s.path.push(at);
                }
                s.cells.extend(
                    cell_line(s.last, at)
                        .into_iter()
                        .filter(|&c| doc.contains_cell(c)),
                );
            }
            Pen::Rect => {
                s.cells = cliff_tools::rectangle(s.start, at);
                s.cells.retain(|&c| doc.contains_cell(c));
            }
            Pen::Line | Pen::Brush | Pen::Erase => {
                let from = if self.pen == Pen::Line {
                    s.cells.clear();
                    s.start
                } else {
                    s.last
                };
                for c in cell_line(from, at) {
                    if self.kind.layer() == Layer::Roads && self.pen == Pen::Line {
                        s.cells.insert(c);
                    } else {
                        self.dab(doc, c, &mut s.cells);
                    }
                }
            }
            Pen::Sample => {}
        }
        s.last = at;
    }
    fn finish(&mut self, s: Stroke) {
        let layer = self.kind.layer();
        if layer == Layer::Roads {
            let mut roads = self.draft.roads.clone();
            if self.pen == Pen::Erase {
                roads.retain(|r| {
                    matches!(r.kind, Kind::Bridge(_)) != matches!(self.kind, Kind::Bridge(_))
                        || !cell_line(r.start, r.end)
                            .iter()
                            .any(|at| s.cells.contains(at))
                });
            } else if s.start != s.last {
                let road = Road {
                    start: s.start,
                    end: s.last,
                    kind: self.kind,
                };
                if matches!(self.kind, Kind::Bridge(_)) {
                    roads.retain(|r| {
                        !matches!(r.kind, Kind::Bridge(_))
                            || !((r.start == road.start && r.end == road.end)
                                || (r.start == road.end && r.end == road.start))
                    });
                }
                if !roads.contains(&road) {
                    roads.push(road);
                }
            }
            self.record([], Some(roads));
        } else {
            let value = (self.pen != Pen::Erase).then_some(self.kind);
            self.record(s.cells.into_iter().map(|at| ((layer, at), value)), None);
        }
    }
    fn pointer(
        &mut self,
        doc: &MapDocument,
        at: Option<Cell>,
        press: bool,
        down: bool,
        release: bool,
    ) {
        let at = at.filter(|&at| doc.contains_cell(at));
        if press && let Some(start) = at {
            if self.pen == Pen::Sample {
                if let Some(kind) = self.at(start) {
                    self.select(kind);
                }
                return;
            }
            if !self.visible[self.kind.layer() as usize] {
                return;
            }
            self.stroke = Some(Stroke {
                interaction_id: ra2_map_mcp::identity("interaction"),
                start,
                last: start,
                cells: BTreeSet::new(),
                path: Vec::new(),
            });
        }
        let Some(mut s) = self.stroke.take() else {
            return;
        };
        if let Some(at) = at
            && (press || at != s.last)
        {
            self.extend(doc, &mut s, at);
        }
        if release {
            if self.pen == Pen::Outline {
                match cliff_tools::enclose(&s.path) {
                    Ok(mut area) => {
                        area.retain(|&c| doc.contains_cell(c));
                        s.cells = area;
                    }
                    Err(error) => {
                        self.report(Err(error), "");
                        return;
                    }
                }
            }
            self.finish(s);
        } else if down {
            self.stroke = Some(s);
        }
    }
}

impl Editor {
    pub fn sketch_pointer(&mut self, at: Option<Cell>, press: bool, down: bool, release: bool) {
        if self.sketch.active
            && let Some(doc) = &self.session.document
        {
            self.sketch.pointer(doc, at, press, down, release);
        }
    }
}
