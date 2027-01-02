//! Read-only, unit-specific map navigation. All coordinates refer to the
//! logical map, including when the editor projects the map without elevation.
use std::collections::HashMap;

mod build;
#[cfg(test)]
mod fixture_tests;
mod search;

pub use build::{World, build, prepare};
pub use search::{Search, edge};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Profile {
    Infantry,
    #[default]
    Track,
    Wheel,
    Naval,
    Amphibious,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Options {
    pub profile: Profile,
    pub unit: Option<String>,
    pub full_map: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub id: String,
    pub profile: Profile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Endpoint {
    pub cell: [u16; 2],
    pub deck: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Reason {
    #[default]
    Open,
    Outside,
    Water,
    Land,
    Terrain,
    Tree,
    Building,
    Wall,
    Overlay,
    Conditional,
    Unknown,
    Slope,
    Bridge,
    Corner,
    Tunnel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Node {
    pub height: i16,
    pub slope: u8,
    pub transition: bool,
    pub reason: Reason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tube {
    pub exit: Endpoint,
    /// Length in thousandths of a cell, zero if not known.
    pub length: u32,
    pub direction: u8,
}

#[derive(Debug)]
pub struct Grid {
    pub width: u16,
    pub height: u16,
    nodes: Vec<Option<Node>>,
    pub tubes: HashMap<Endpoint, Tube>,
    pub sources: HashMap<Endpoint, String>,
    pub units: Vec<Unit>,
    pub unit_id: Option<String>,
    pub profile: Profile,
    /// Missing information could affect connections outside a known area.
    pub incomplete: bool,
}

impl Grid {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            width,
            height,
            nodes: vec![None; usize::from(width) * usize::from(height) * 2],
            tubes: HashMap::new(),
            sources: HashMap::new(),
            units: Vec::new(),
            unit_id: None,
            profile: Profile::default(),
            incomplete: false,
        }
    }

    pub fn index(&self, at: Endpoint) -> Option<usize> {
        let [x, y] = at.cell;
        if x >= self.width || y >= self.height {
            return None;
        }
        let row = usize::from(y) + usize::from(at.deck) * usize::from(self.height);
        Some(row * usize::from(self.width) + usize::from(x))
    }

    fn endpoint(&self, index: usize) -> Endpoint {
        let w = usize::from(self.width);
        let h = usize::from(self.height);
        Endpoint {
            cell: [(index % w) as u16, (index / w % h) as u16],
            deck: index >= w * h,
        }
    }

    pub fn node(&self, at: Endpoint) -> Option<&Node> {
        self.nodes[self.index(at)?].as_ref()
    }

    fn set(&mut self, at: Endpoint, node: Node) {
        if let Some(index) = self.index(at) {
            self.nodes[index] = Some(node);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (Endpoint, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| node.as_ref().map(|n| (self.endpoint(index), n)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Reached,
    BlockedStart,
    BlockedGoal,
    MissingLayer,
    Disconnected,
    Indeterminate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub outcome: Outcome,
    pub points: Vec<Endpoint>,
    pub length: Option<u64>,
}
