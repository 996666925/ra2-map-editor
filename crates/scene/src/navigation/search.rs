//! One immutable shortest-path tree per origin. A hover target never participates
//! in the search, so moving it cannot cancel a long-running map traversal.
use super::{Endpoint, Grid, Node, Outcome, Profile, Reason, Route};
use crate::work::checkpoint;
use anyhow::{Result, ensure};
use std::{cmp::Reverse, collections::BinaryHeap};
use vera20k_core::{
    map::{
        bridge_facts::{BRIDGE_FLAG_STRUCTURAL, BRIDGE_FLAG_TRANSITION},
        cell_index::{MAX_CELL_SIDE, NativeCellIdentity as Cell},
    },
    sim::movement::infantry_entry::{PreludeCells, adjust_height_and_list},
    util::direction::DIRECTION_DELTAS,
};

// The same search also computes two reachability closures. The order is
// critical: every measurable path beats an unmeasured but known connection,
// which beats a path relying on unresolved data. Neither sentinel is added to.
const UNSEEN: u64 = u64::MAX;
const UNCERTAIN: u64 = UNSEEN - 1;
const UNMEASURED: u64 = UNCERTAIN - 1;

fn uncertain(reason: Reason) -> bool {
    matches!(reason, Reason::Conditional | Reason::Unknown)
}

fn blocked(reason: Reason) -> bool {
    reason != Reason::Open && !uncertain(reason)
}

/// Adapt the two public navigation planes to VERA's Foot height gate.
/// Engine cell identities always point at the terrain plane; the supplied
/// path height, not an extra coordinate offset, identifies a unit on a span.
struct Heights<'a>(&'a Grid);

impl Heights<'_> {
    fn ground(&self, cell: Cell) -> Option<Node> {
        let Cell::Real(i) = cell else { return None };
        self.0.nodes[i]
    }

    fn deck(&self, cell: Cell) -> Option<Node> {
        let Cell::Real(i) = cell else { return None };
        self.0.nodes[self.0.nodes.len() / 2 + i]
    }
}

impl PreludeCells for Heights<'_> {
    fn coord(&self, cell: Cell) -> (i16, i16) {
        let Cell::Real(i) = cell else { return (-1, -1) };
        let [x, y] = self.0.endpoint(i).cell;
        (x as i16, y as i16)
    }

    fn lookup(&self, (x, y): (i16, i16)) -> Cell {
        self.0
            .index(Endpoint {
                cell: [x as u16, y as u16],
                deck: false,
            })
            .map_or(Cell::Dummy, Cell::Real)
    }

    fn level_slope(&self, cell: Cell) -> (i32, u8) {
        self.ground(cell)
            .map_or((0, 0), |n| (n.height.into(), n.slope))
    }

    fn flags(&self, cell: Cell) -> u32 {
        let Some(deck) = self.deck(cell) else {
            return 0;
        };
        BRIDGE_FLAG_STRUCTURAL
            | if deck.transition {
                BRIDGE_FLAG_TRANSITION
            } else {
                0
            }
    }

    fn corrected_deck(&self, cell: Cell) -> Option<i32> {
        self.deck(cell).map(|n| n.height.into())
    }
}

fn missing(at: Endpoint) -> Reason {
    if at.deck {
        Reason::Bridge
    } else {
        Reason::Outside
    }
}

/// Evaluate one ordinary compass step. The engine checks the height/slope of
/// the actual pair, including diagonals, not the two orthogonal side cells.
fn compass(grid: &Grid, from: Endpoint, to: Endpoint, direction: u8) -> Reason {
    let Some(source) = grid.node(from) else {
        return missing(from);
    };
    let Some(target) = grid.node(to) else {
        return missing(to);
    };
    if blocked(source.reason) {
        return source.reason;
    }
    if blocked(target.reason) {
        return target.reason;
    }
    if !grid.tubes.is_empty() {
        // Unit/Infantry entry rejects the back of a portal, both when
        // entering it and when departing towards a neighbouring surface.
        for (at, facing) in [(to, direction), (from, (direction + 4) & 7)] {
            if let Some(tube) = grid.tubes.get(&at) {
                if tube.direction >= 8 {
                    return Reason::Unknown;
                }
                if (3..=5).contains(&facing.abs_diff(tube.direction)) {
                    return Reason::Tunnel;
                }
            }
        }
    }
    // An unresolved tile can carry placeholder slope information. Its
    // apparent lack of a ramp cannot prove that an elevation cuts the map.
    if source.reason == Reason::Unknown || target.reason == Reason::Unknown {
        return Reason::Unknown;
    }
    if from.deck || to.deck || source.height != target.height {
        let cells = Heights(grid);
        let index = |at: Endpoint| Cell::Real(grid.index(Endpoint { deck: false, ..at }).unwrap());
        let a = index(from);
        let b = index(to);
        let Some(lower) = cells.ground(b) else {
            return Reason::Unknown;
        };
        let mut height = i32::from(source.height);
        let mut bridge = cells.deck(b).is_some() && source.height.abs_diff(lower.height) > 1;
        let admitted = adjust_height_and_list(
            &cells,
            b,
            i32::from(direction),
            Some(a),
            &mut height,
            &mut bridge,
        );
        if !admitted || bridge != to.deck {
            // Infantry's exceptional downward entry can bypass the normal
            // height gate. It requires live state, so don't prove a cut here.
            if grid.profile == Profile::Infantry
                && cells.deck(b).is_none()
                && height - i32::from(lower.height) > 4
            {
                return Reason::Unknown;
            }
            return if from.deck || to.deck {
                Reason::Bridge
            } else {
                Reason::Slope
            };
        }
    }
    if uncertain(source.reason) {
        source.reason
    } else {
        target.reason
    }
}

fn tube_step(grid: &Grid, from: Endpoint, to: Endpoint) -> Reason {
    let Some(source) = grid.node(from) else {
        return missing(from);
    };
    let Some(target) = grid.node(to) else {
        return missing(to);
    };
    if blocked(source.reason) {
        return source.reason;
    }
    if blocked(target.reason) {
        return target.reason;
    }
    if grid.tubes[&from].direction >= 8 {
        return Reason::Unknown;
    }
    if uncertain(source.reason) {
        source.reason
    } else {
        target.reason
    }
}

/// The same decision used by a single-source search, including the directed
/// jump if the endpoints happen to be the two mouths of a tunnel.
pub fn edge(grid: &Grid, from: Endpoint, to: Endpoint) -> Reason {
    let delta = (
        i32::from(to.cell[0]) - i32::from(from.cell[0]),
        i32::from(to.cell[1]) - i32::from(from.cell[1]),
    );
    let ordinary = DIRECTION_DELTAS
        .iter()
        .position(|&d| d == delta)
        .map(|dir| compass(grid, from, to, dir as u8));
    if ordinary != Some(Reason::Open) && grid.tubes.get(&from).is_some_and(|tube| tube.exit == to) {
        return tube_step(grid, from, to);
    }
    ordinary.unwrap_or(if from.cell == to.cell {
        Reason::Bridge
    } else {
        Reason::Tunnel
    })
}

#[derive(Debug)]
pub struct Search {
    pub start: Endpoint,
    distance: Vec<u64>,
    previous: Vec<u32>,
    frontier: Vec<(Endpoint, Reason)>,
}

impl Search {
    /// Visit each (cell, layer) at most once. Equal distances keep the first
    /// predecessor, with a stable heap tie-break independent of hash order.
    pub fn compute(grid: &Grid, start: Endpoint, cancelled: &dyn Fn() -> bool) -> Result<Self> {
        checkpoint(cancelled)?;
        ensure!(
            grid.width <= MAX_CELL_SIDE && grid.height <= MAX_CELL_SIDE,
            "navigation grid exceeds the engine cell limits"
        );
        let mut tree = Self {
            start,
            distance: Vec::new(),
            previous: Vec::new(),
            frontier: Vec::new(),
        };
        let Some(source) = grid.node(start) else {
            return Ok(tree);
        };
        if blocked(source.reason) {
            return Ok(tree);
        }
        let count = grid.nodes.len();
        let start_index = grid.index(start).unwrap();
        tree.distance = vec![UNSEEN; count];
        tree.previous = vec![u32::MAX; count];
        let mut boundary = vec![false; count];
        let initial = if uncertain(source.reason) {
            UNCERTAIN
        } else {
            0
        };
        tree.distance[start_index] = initial;
        let mut pending = BinaryHeap::from([Reverse((initial, start_index))]);
        let mut visits = 0usize;
        while let Some(Reverse((cost, i))) = pending.pop() {
            visits += 1;
            if visits.is_multiple_of(512) {
                checkpoint(cancelled)?;
            }
            if cost != tree.distance[i] {
                continue;
            }
            let from = grid.endpoint(i);
            let mut relax = |to: Endpoint, j: usize, direction: Option<u8>, length: u32| {
                if tree.distance[j] <= cost {
                    return;
                }
                let decision = match direction {
                    Some(dir) => compass(grid, from, to, dir),
                    None => tube_step(grid, from, to),
                };
                if blocked(decision) {
                    if cost < UNCERTAIN && decision != Reason::Outside && !boundary[j] {
                        boundary[j] = true;
                        tree.frontier.push((to, decision));
                    }
                    return;
                }
                let next = if cost == UNCERTAIN || uncertain(decision) {
                    UNCERTAIN
                } else if length == 0 || cost == UNMEASURED {
                    UNMEASURED
                } else {
                    // The engine dimension cap and u32 edge lengths bound
                    // every simple path well below the reserved sentinels.
                    cost + u64::from(length)
                };
                if next < tree.distance[j] {
                    tree.distance[j] = next;
                    tree.previous[j] = i as u32;
                    pending.push(Reverse((next, j)));
                }
            };
            for (dir, (dx, dy)) in DIRECTION_DELTAS.into_iter().enumerate() {
                let cell = [
                    (i32::from(from.cell[0]) + dx) as u16,
                    (i32::from(from.cell[1]) + dy) as u16,
                ];
                let mut to = Endpoint { cell, deck: false };
                let Some(ground) = grid.index(to) else {
                    continue;
                };
                for j in [ground, ground + count / 2] {
                    if grid.nodes[j].is_none() {
                        continue;
                    }
                    to.deck = j != ground;
                    relax(
                        to,
                        j,
                        Some(dir as u8),
                        if dir % 2 == 0 { 1000 } else { 1414 },
                    );
                }
            }
            if let Some(tube) = grid.tubes.get(&from)
                && let Some(j) = grid.index(tube.exit)
                && grid.nodes[j].is_some()
            {
                relax(tube.exit, j, None, tube.length);
            }
        }
        checkpoint(cancelled)?;
        // The same cell might be disallowed from one side and reached
        // later from another. Only keep actual edges of the visited area.
        tree.frontier
            .retain(|(at, _)| tree.distance[grid.index(*at).unwrap()] == UNSEEN);
        Ok(tree)
    }

    pub fn status(&self, grid: &Grid, goal: Endpoint) -> Outcome {
        let Some(a) = grid.node(self.start) else {
            return Outcome::MissingLayer;
        };
        if blocked(a.reason) {
            return Outcome::BlockedStart;
        }
        let Some(b) = grid.node(goal) else {
            return Outcome::MissingLayer;
        };
        if blocked(b.reason) {
            return Outcome::BlockedGoal;
        }
        let Some(&value) = self.distance.get(grid.index(goal).unwrap()) else {
            return Outcome::Indeterminate;
        };
        match value {
            UNSEEN if !grid.incomplete => Outcome::Disconnected,
            UNSEEN | UNCERTAIN => Outcome::Indeterminate,
            _ => Outcome::Reached,
        }
    }

    pub fn route(&self, grid: &Grid, goal: Endpoint) -> Route {
        let outcome = self.status(grid, goal);
        let mut points = Vec::new();
        let mut length = None;
        if outcome == Outcome::Reached {
            let mut i = grid.index(goal).unwrap();
            length = (self.distance[i] < UNMEASURED).then_some(self.distance[i]);
            loop {
                points.push(grid.endpoint(i));
                let previous = self.previous[i];
                if previous == u32::MAX {
                    break;
                }
                i = previous as usize;
            }
            points.reverse();
        }
        Route {
            outcome,
            points,
            length,
        }
    }

    /// Evidence to inspect, not a claim that removing one object fixes the
    /// entire route. Never display an uncertain chain as a usable route.
    pub fn barrier(&self, grid: &Grid, goal: Endpoint) -> Option<(Endpoint, Reason)> {
        match self.status(grid, goal) {
            Outcome::Reached => None,
            Outcome::MissingLayer => {
                let at = if grid.node(self.start).is_some() {
                    goal
                } else {
                    self.start
                };
                Some((at, missing(at)))
            }
            Outcome::BlockedStart => Some((self.start, grid.node(self.start)?.reason)),
            Outcome::BlockedGoal => Some((goal, grid.node(goal)?.reason)),
            Outcome::Indeterminate => {
                let mut i = grid.index(goal)?;
                if *self.distance.get(i)? != UNCERTAIN {
                    return None;
                }
                while self.previous[i] != u32::MAX {
                    let parent = self.previous[i] as usize;
                    if self.distance[parent] != UNCERTAIN {
                        let at = grid.endpoint(i);
                        return Some((at, edge(grid, grid.endpoint(parent), at)));
                    }
                    i = parent;
                }
                Some((self.start, grid.node(self.start)?.reason))
            }
            Outcome::Disconnected => self.frontier.iter().copied().min_by_key(|(at, _)| {
                let dx = i32::from(at.cell[0]) - i32::from(goal.cell[0]);
                let dy = i32::from(at.cell[1]) - i32::from(goal.cell[1]);
                (dx * dx + dy * dy, at.deck != goal.deck)
            }),
        }
    }
}

#[cfg(test)]
mod tests;
