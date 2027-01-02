use super::*;
use crate::navigation::Tube;

fn at(x: u16, y: u16) -> Endpoint {
    Endpoint {
        cell: [x, y],
        deck: false,
    }
}

fn floor(width: u16, height: u16) -> Grid {
    let mut grid = Grid::new(width, height);
    for y in 0..height {
        for x in 0..width {
            grid.set(at(x, y), Node::default());
        }
    }
    grid
}

fn reason(grid: &mut Grid, pos: Endpoint, reason: Reason) {
    grid.set(
        pos,
        Node {
            reason,
            ..*grid.node(pos).unwrap()
        },
    );
}

fn route(grid: &Grid, a: Endpoint, b: Endpoint) -> Route {
    Search::compute(grid, a, &|| false).unwrap().route(grid, b)
}

#[test]
fn moving_target_reuses_one_deterministic_tree_with_orthogonal_and_diagonal_lengths() {
    let grid = floor(16, 16);
    let a = at(10, 10);
    let b = at(13, 14);
    let search = Search::compute(&grid, a, &|| false).unwrap();
    let path = search.route(&grid, b);
    assert_eq!(path.length, Some(5242));
    assert_eq!(path.points.first(), Some(&a));
    assert_eq!(path.points.last(), Some(&b));
    assert_eq!(path.points.len(), 5);
    assert!(
        path.points
            .windows(2)
            .all(|p| edge(&grid, p[0], p[1]) == Reason::Open)
    );
    assert_eq!(search.route(&grid, a).length, Some(0));
    assert_eq!(search.route(&grid, at(10, 6)).length, Some(4000));
    assert_eq!(path, route(&grid, a, b));
}

#[test]
fn blocked_or_missing_endpoints_never_snap_to_an_adjacent_cell() {
    let mut grid = floor(3, 1);
    let a = at(0, 0);
    let b = at(2, 0);
    reason(&mut grid, b, Reason::Tree);
    let s = Search::compute(&grid, a, &|| false).unwrap();
    assert_eq!(s.status(&grid, b), Outcome::BlockedGoal);
    assert_eq!(s.barrier(&grid, b), Some((b, Reason::Tree)));
    assert_eq!(route(&grid, b, b).outcome, Outcome::BlockedStart);
    assert!(s.route(&grid, b).points.is_empty());
    let deck = Endpoint { deck: true, ..a };
    assert_eq!(s.status(&grid, deck), Outcome::MissingLayer);
    assert_eq!(route(&grid, deck, b).outcome, Outcome::MissingLayer);
    assert_eq!(s.status(&grid, at(3, 0)), Outcome::MissingLayer);
}

#[test]
fn lower_cell_slope_gates_an_elevation_change_in_both_directions() {
    let mut grid = floor(2, 1);
    let (a, b) = (at(0, 0), at(1, 0));
    grid.set(
        b,
        Node {
            height: 1,
            slope: 1,
            ..Default::default()
        },
    );
    assert_eq!(edge(&grid, a, b), Reason::Slope);
    assert_eq!(edge(&grid, b, a), Reason::Slope);
    reason(&mut grid, a, Reason::Unknown);
    assert_eq!(route(&grid, b, a).outcome, Outcome::Indeterminate);
    grid.set(
        a,
        Node {
            slope: 2,
            ..Default::default()
        },
    );
    assert_eq!(route(&grid, a, b).length, Some(1000));
    assert_eq!(route(&grid, b, a).length, Some(1000));
    grid.set(
        b,
        Node {
            height: 2,
            ..Default::default()
        },
    );
    assert_eq!(route(&grid, a, b).outcome, Outcome::Disconnected);
}

#[test]
fn high_bridge_crosses_a_depression_without_connecting_to_the_underpass() {
    let mut grid = floor(5, 1);
    let (west, east) = (at(0, 0), at(4, 0));
    let bridge = |x| Endpoint {
        deck: true,
        ..at(x, 0)
    };
    for endpoint in [west, east] {
        grid.set(
            endpoint,
            Node {
                height: 6,
                ..Default::default()
            },
        );
    }
    for x in 1..=3 {
        grid.set(
            bridge(x),
            Node {
                height: 6,
                transition: true,
                ..Default::default()
            },
        );
    }
    let crossing = route(&grid, west, east);
    assert_eq!(
        crossing.points,
        [west, bridge(1), bridge(2), bridge(3), east]
    );
    assert_eq!(crossing.length, Some(4000));
    assert_eq!(route(&grid, at(1, 0), at(3, 0)).length, Some(2000));
    assert_eq!(
        route(&grid, at(2, 0), bridge(2)).outcome,
        Outcome::Disconnected
    );
    grid.set(
        bridge(2),
        Node {
            height: 6,
            transition: false,
            ..Default::default()
        },
    );
    assert_eq!(edge(&grid, bridge(1), bridge(2)), Reason::Bridge);
    assert_eq!(route(&grid, west, east).outcome, Outcome::Disconnected);
    let index = grid.index(bridge(2)).unwrap();
    grid.nodes[index] = None;
    assert_eq!(route(&grid, west, east).outcome, Outcome::Disconnected);
    assert_eq!(route(&grid, at(1, 0), at(3, 0)).length, Some(2000));
}

#[test]
fn tunnel_is_directed_has_its_own_length_and_respects_both_mouth_facings() {
    let mut grid = floor(9, 1);
    let (a, b) = (at(1, 0), at(7, 0));
    reason(&mut grid, at(4, 0), Reason::Terrain);
    grid.tubes.insert(
        a,
        Tube {
            exit: b,
            length: 7656,
            direction: 2,
        },
    );
    assert_eq!(edge(&grid, at(0, 0), a), Reason::Open);
    assert_eq!(edge(&grid, at(2, 0), a), Reason::Tunnel);
    assert_eq!(edge(&grid, a, at(2, 0)), Reason::Tunnel);
    assert_eq!(route(&grid, at(0, 0), at(8, 0)).length, Some(9656));
    assert_eq!(route(&grid, b, a).outcome, Outcome::Disconnected);
    grid.tubes.insert(
        b,
        Tube {
            exit: a,
            length: 0,
            direction: 6,
        },
    );
    let reverse = route(&grid, at(8, 0), at(0, 0));
    assert_eq!(reverse.outcome, Outcome::Reached);
    assert_eq!(reverse.length, None);
    assert_eq!(reverse.points, [at(8, 0), b, a, at(0, 0)]);
    reason(&mut grid, b, Reason::Tree);
    assert_eq!(
        route(&grid, at(0, 0), at(8, 0)).outcome,
        Outcome::Disconnected
    );
}

#[test]
fn unknown_shortcuts_never_replace_known_paths_or_hide_independent_cuts() {
    let mut grid = floor(5, 2);
    let (a, b) = (at(0, 0), at(4, 0));
    reason(&mut grid, at(2, 0), Reason::Unknown);
    assert_eq!(route(&grid, a, b).length, Some(4828));
    reason(&mut grid, at(2, 1), Reason::Wall);
    let s = Search::compute(&grid, a, &|| false).unwrap();
    assert_eq!(s.status(&grid, b), Outcome::Indeterminate);
    assert_eq!(s.barrier(&grid, b), Some((at(2, 0), Reason::Unknown)));
    assert!(s.route(&grid, b).points.is_empty());
    reason(&mut grid, at(2, 0), Reason::Conditional);
    assert_eq!(route(&grid, a, b).outcome, Outcome::Indeterminate);
    reason(&mut grid, at(3, 0), Reason::Water);
    reason(&mut grid, at(3, 1), Reason::Water);
    assert_eq!(route(&grid, a, b).outcome, Outcome::Disconnected);
    grid.incomplete = true;
    assert_eq!(route(&grid, a, b).outcome, Outcome::Indeterminate);
}

#[test]
fn nearest_obstruction_is_only_selected_after_closing_the_search_frontier() {
    let mut grid = floor(9, 5);
    for y in 0..5 {
        reason(&mut grid, at(3, y), Reason::Building);
    }
    let a = at(0, 2);
    let b = at(8, 2);
    let s = Search::compute(&grid, a, &|| false).unwrap();
    assert_eq!(s.barrier(&grid, b), Some((at(3, 2), Reason::Building)));
    reason(&mut grid, at(3, 2), Reason::Open);
    let s = Search::compute(&grid, a, &|| false).unwrap();
    assert_eq!(s.barrier(&grid, b), None);
    assert_eq!(s.route(&grid, b).length, Some(8000));
}

#[test]
fn cancelled_or_oversized_queries_never_publish_a_partial_tree() {
    let grid = floor(40, 40);
    let polls = std::cell::Cell::new(0);
    let result = Search::compute(&grid, at(0, 0), &|| {
        polls.set(polls.get() + 1);
        polls.get() > 1
    });
    assert!(result.is_err());
    assert_eq!(polls.get(), 2);
    assert!(Search::compute(&Grid::new(MAX_CELL_SIDE + 1, 1), at(0, 0), &|| false).is_err());
}

#[test]
fn all_small_boards_match_known_and_possible_reachability_in_both_directions() {
    // Independent transitive closures over the public edge decisions, including
    // a non-adjacent one-way connection. Exercise all 3^6 assignments of cells.
    let mut grid = floor(3, 2);
    let cells = [at(0, 0), at(1, 0), at(2, 0), at(0, 1), at(1, 1), at(2, 1)];
    grid.tubes.insert(
        cells[0],
        Tube {
            exit: cells[5],
            length: 4414,
            direction: 0,
        },
    );
    for board in 0..3usize.pow(6) {
        let mut digits = board;
        for pos in cells {
            reason(
                &mut grid,
                pos,
                [Reason::Open, Reason::Unknown, Reason::Wall][digits % 3],
            );
            digits /= 3;
        }
        let mut known = [[false; 6]; 6];
        let mut possible = known;
        for (i, &a) in cells.iter().enumerate() {
            for (j, &b) in cells.iter().enumerate() {
                let r = if i == j {
                    grid.node(a).unwrap().reason
                } else {
                    edge(&grid, a, b)
                };
                known[i][j] = r == Reason::Open;
                possible[i][j] = known[i][j] || r == Reason::Unknown;
            }
        }
        for matrix in [&mut known, &mut possible] {
            for k in 0..6 {
                for i in 0..6 {
                    for j in 0..6 {
                        matrix[i][j] |= matrix[i][k] && matrix[k][j];
                    }
                }
            }
        }
        for (i, &a) in cells.iter().enumerate() {
            let tree = Search::compute(&grid, a, &|| false).unwrap();
            for (j, &b) in cells.iter().enumerate() {
                let expected = if !possible[i][i] {
                    Outcome::BlockedStart
                } else if !possible[j][j] {
                    Outcome::BlockedGoal
                } else if known[i][j] {
                    Outcome::Reached
                } else if possible[i][j] {
                    Outcome::Indeterminate
                } else {
                    Outcome::Disconnected
                };
                assert_eq!(tree.status(&grid, b), expected, "board {board}, {i} -> {j}");
            }
        }
    }
}
