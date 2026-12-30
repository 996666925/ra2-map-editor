//! Deterministic structural layout; rank means reference direction, not execution.
//!
//! Iterative Kosaraju, longest-path DAG ranks, four bounded barycentric sweeps,
//! and shelf packing of weak components. O((V + E) log(V + E)) time and O(V + E)
//! space, with no recursive DFS, transitive closure, or dummy nodes on long edges.
use petgraph::{algo::kosaraju_scc, graph::DiGraph};
use std::collections::{BTreeMap, VecDeque};

/// `nodes` is in canonical key order. Edge order and multiplicity do not matter.
/// Cells are unique; the caller supplies fixed card dimensions smaller than pitch.
pub(super) fn layout(nodes: &[usize], edges: &[(usize, usize)]) -> BTreeMap<usize, (usize, usize)> {
    let n = nodes.len();
    if n == 0 {
        return BTreeMap::new();
    }
    let mut graph = DiGraph::<(), ()>::with_capacity(n, edges.len());
    let dense: BTreeMap<_, _> = nodes.iter().map(|&id| (id, graph.add_node(()))).collect();
    for &(from, to) in edges {
        if let (Some(&a), Some(&b)) = (dense.get(&from), dense.get(&to)) {
            graph.add_edge(a, b, ());
        }
    }

    // Kosaraju returns components in reverse topological order. Number them
    // source-first so one forward pass computes the longest path to each group.
    let mut component = vec![usize::MAX; n];
    let mut members = Vec::new();
    for group in kosaraju_scc(&graph).into_iter().rev() {
        let mut group: Vec<_> = group.into_iter().map(|node| node.index()).collect();
        // Graph indices follow canonical node order, independent of edge order.
        group.sort_unstable();
        for &node in &group {
            component[node] = members.len();
        }
        members.push(group);
    }
    let count = members.len();
    let mut dag = vec![Vec::new(); count];
    let mut reverse = vec![Vec::new(); count];
    for edge in graph.raw_edges() {
        let a = component[edge.source().index()];
        let b = component[edge.target().index()];
        if a != b {
            dag[a].push(b);
        }
    }
    let mut rank = vec![0; count];
    for (a, neighbors) in dag.iter_mut().enumerate() {
        neighbors.sort_unstable();
        neighbors.dedup();
        for &b in neighbors.iter() {
            reverse[b].push(a);
            rank[b] = rank[b].max(rank[a] + 1);
        }
    }
    let mut assigned = vec![false; count];
    let mut roots: Vec<_> = (0..count).collect();
    roots.sort_by_key(|&i| members[i][0]);
    let mut blocks = Vec::new();
    let mut centers = vec![0usize; count];
    for root in roots {
        if assigned[root] {
            continue;
        }
        let mut group = Vec::new();
        let mut queue = VecDeque::from([root]);
        assigned[root] = true;
        while let Some(a) = queue.pop_front() {
            group.push(a);
            for &b in dag[a].iter().chain(&reverse[a]) {
                if !assigned[b] {
                    assigned[b] = true;
                    queue.push_back(b);
                }
            }
        }
        let width = group.iter().map(|&i| rank[i] + 1).max().unwrap();
        let mut layers = vec![Vec::new(); width];
        for &i in &group {
            layers[rank[i]].push(i);
        }
        for layer in &mut layers {
            layer.sort_by_key(|&i| members[i][0]);
        }
        update_centers(&layers, &members, &mut centers);
        for pass in 0..4 {
            let forward = pass % 2 == 0;
            for step in 0..width {
                let r = if forward { step } else { width - step - 1 };
                let links = if forward { &reverse } else { &dag };
                // Precompute scores: never traverse adjacency inside a comparator.
                let scores: BTreeMap<_, _> = layers[r]
                    .iter()
                    .map(|&i| {
                        let sum: usize = links[i].iter().map(|&j| centers[j]).sum();
                        let weight = links[i].len();
                        (
                            i,
                            if weight == 0 {
                                (centers[i], 1)
                            } else {
                                (sum, weight)
                            },
                        )
                    })
                    .collect();
                layers[r].sort_by(|&a, &b| {
                    let (sa, wa) = scores[&a];
                    let (sb, wb) = scores[&b];
                    (sa * wb)
                        .cmp(&(sb * wa))
                        .then_with(|| members[a][0].cmp(&members[b][0]))
                });
                update_layer(&layers[r], &members, &mut centers);
            }
        }
        let mut positions = Vec::new();
        let mut height = 0;
        for (x, layer) in layers.iter().enumerate() {
            let mut y = 0;
            for &i in layer {
                for &node in &members[i] {
                    positions.push((nodes[node], x, y));
                    y += 1;
                }
            }
            height = height.max(y);
        }
        blocks.push((width, height, positions));
    }
    // Compact isolates instead of one very tall column; no block overlaps another.
    let area: usize = blocks.iter().map(|(w, h, _)| (w + 1) * (h + 1)).sum();
    // Account for the wide cards (300 x 120 pitch) when packing shelves.
    let target = ((area as f64 * 0.64).sqrt().ceil() as usize)
        .max(blocks.iter().map(|b| b.0).max().unwrap_or(1));
    let (mut x, mut y, mut shelf_height) = (0, 0, 0);
    let mut result = BTreeMap::new();
    for (width, height, positions) in blocks {
        if x > 0 && x + width > target {
            y += shelf_height + 1;
            x = 0;
            shelf_height = 0;
        }
        for (node, col, row) in positions {
            result.insert(node, (x + col, y + row));
        }
        x += width + 1;
        shelf_height = shelf_height.max(height);
    }
    result
}
fn update_centers(layers: &[Vec<usize>], members: &[Vec<usize>], centers: &mut [usize]) {
    for layer in layers {
        update_layer(layer, members, centers);
    }
}
fn update_layer(layer: &[usize], members: &[Vec<usize>], centers: &mut [usize]) {
    let mut y = 0;
    for &i in layer {
        centers[i] = 2 * y + members[i].len();
        y += members[i].len();
    }
}
