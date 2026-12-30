//! Focus, pagination and read-only UI contracts belong to the graph itself.
use super::*;
use egui_kittest::kittest::Queryable as _;

fn model(n: usize, pairs: &[(usize, usize)]) -> Model {
    let mut m = Model::default();
    for i in 0..n {
        m.node(
            Kind::Trigger,
            &format!("TR_{i:05}"),
            Some(format!("Node {i}")),
        );
    }
    m.incoming.resize_with(n, Vec::new);
    m.outgoing.resize_with(n, Vec::new);
    for (row, &(from, to)) in pairs.iter().enumerate() {
        m.edges.push(Edge {
            from,
            to,
            relation: Relation::Direct,
            source: GraphTarget {
                kind: Kind::Trigger,
                id: m.nodes[from].id.clone(),
                event: Some(false),
                row: Some(row),
            },
            opcode: Some(22),
        });
        m.outgoing[from].push(row);
        m.incoming[to].push(row);
    }
    m
}
fn cells(m: &Model) -> BTreeMap<usize, (usize, usize)> {
    layout(m, &m.view(None, "", Direction::Both))
}
fn unique(cells: &BTreeMap<usize, (usize, usize)>, count: usize) {
    assert_eq!(cells.len(), count);
    assert_eq!(cells.values().collect::<BTreeSet<_>>().len(), count);
}

#[test]
fn deep_dag_uses_longest_path_ranks_instead_of_five_columns() {
    let mut edges: Vec<_> = (0..39).map(|i| (i, i + 1)).collect();
    edges.extend([(0, 39), (3, 29), (1, 12)]);
    let result = cells(&model(40, &edges));
    unique(&result, 40);
    for i in 0..40 {
        assert_eq!(result[&i].0, i);
    }
}
#[test]
fn cycles_self_loops_and_disconnected_isolates_have_disjoint_cards() {
    let m = model(
        32,
        &[(0, 1), (1, 2), (2, 0), (2, 3), (4, 4), (5, 6), (6, 5)],
    );
    let result = cells(&m);
    unique(&result, 32);
    assert_eq!(result[&0].0, result[&1].0);
    assert_eq!(result[&1].0, result[&2].0);
    assert!(result[&2].0 < result[&3].0);
    for zoom in [MIN_ZOOM, 0.25, 1.0, MAX_ZOOM] {
        let rects: Vec<_> = result
            .values()
            .map(|&(x, y)| {
                egui::Rect::from_min_size(
                    egui::pos2(x as f32 * 300.0 * zoom, y as f32 * 120.0 * zoom),
                    egui::vec2(210.0, 78.0) * zoom,
                )
            })
            .collect();
        for (i, a) in rects.iter().enumerate() {
            for b in &rects[i + 1..] {
                assert!(!a.intersects(*b));
            }
        }
    }
}
#[test]
fn isolates_are_packed_in_multiple_rows_and_columns() {
    let result = cells(&model(MAX_NODES, &[]));
    unique(&result, MAX_NODES);
    let size = layout_size(&result);
    assert!(size.x < 9_000.0 && size.y < 7_000.0, "{size:?}");
}
#[test]
fn parallel_edges_and_permutations_do_not_change_layout() {
    let edges = [(0, 2), (1, 2), (2, 3), (3, 2), (3, 4), (0, 4)];
    let expected = cells(&model(7, &edges));
    let mut shuffled = edges.repeat(17);
    shuffled.reverse();
    assert_eq!(expected, cells(&model(7, &shuffled)));
    let m = model(7, &edges);
    let mut view = m.view(None, "", Direction::Both);
    view.nodes.reverse();
    view.layout_edges.reverse();
    assert_eq!(expected, layout(&m, &view));
}
#[test]
fn cycles_follow_canonical_node_order_and_ignore_off_page_edges() {
    let nodes = [90, 41, 7, 18];
    let edges = [
        (18, 7),
        (7, 90),
        (90, 7),
        (90, 41),
        (18, 41),
        (41, 99),
        (99, 18),
    ];
    let expected = BTreeMap::from([(18, (0, 0)), (90, (1, 0)), (7, (1, 1)), (41, (2, 0))]);
    assert_eq!(auto_layout::layout(&nodes, &edges), expected);
}

#[test]
fn every_three_node_digraph_preserves_scc_rank_and_nonoverlap() {
    // Exhaustive small oracle including loops, not an unbounded production closure.
    for mask in 0..512 {
        let pairs: Vec<_> = (0..9)
            .filter(|b| mask & (1 << b) != 0)
            .map(|b| (b / 3, b % 3))
            .collect();
        let m = model(3, &pairs);
        let result = cells(&m);
        unique(&result, 3);
        for &(a, b) in &pairs {
            let cyclic = m.reachable(b, Direction::Downstream).contains(&a);
            if cyclic {
                assert_eq!(result[&a].0, result[&b].0, "mask={mask}");
            } else {
                assert!(result[&a].0 < result[&b].0, "mask={mask}");
            }
        }
    }
}
#[test]
fn large_chain_uses_iterative_dfs_without_stack_overflow() {
    let n = 10_000;
    let ids: Vec<_> = (0..n).collect();
    let pairs: Vec<_> = (0..n - 1).map(|i| (i, i + 1)).collect();
    let result = auto_layout::layout(&ids, &pairs);
    unique(&result, n);
    assert_eq!(result[&(n - 1)].0, n - 1);
}
#[test]
fn node_pages_cover_all_nodes_and_keep_cross_page_source_rows() {
    let n = MAX_NODES * 2 + 11;
    let m = model(n, &[(0, n - 1), (n - 1, 1), (MAX_NODES, MAX_NODES + 1)]);
    let mut all = BTreeSet::new();
    for page in 0..3 {
        let view = m.paged_view(None, "", Direction::Both, page, 0);
        assert_eq!(view.node_pages, 3);
        assert!(view.nodes.len() <= MAX_NODES);
        for node in view.nodes {
            assert!(all.insert(node));
        }
    }
    assert_eq!(all.len(), n);
    let first = m.paged_view(None, "", Direction::Both, 0, 0);
    assert_eq!(first.boundary_edges, 2);
    assert_eq!(first.edges, [0, 1]);
    assert!(first.layout_edges.is_empty());
    assert_eq!(m.edges[first.edges[1]].source.row, Some(1));
    assert_eq!(
        m.paged_view(None, "", Direction::Both, usize::MAX, usize::MAX)
            .node_page,
        2
    );
}
#[test]
fn paged_multiedges_keep_exact_provenance_and_full_scc_layout() {
    let mut pairs = vec![(0, 1); MAX_EDGES + 7];
    pairs.push((1, 0)); // The cycle-closing edge is not on the first edge page.
    let m = model(2, &pairs);
    let first = m.paged_view(None, "", Direction::Both, 0, 0);
    let last = m.paged_view(None, "", Direction::Both, 0, usize::MAX);
    assert_eq!((first.edges.len(), last.edges.len()), (MAX_EDGES, 8));
    assert_eq!(last.edge_page, 1);
    assert_eq!(layout(&m, &first), layout(&m, &last));
    let result = layout(&m, &first);
    assert_eq!(result[&0].0, result[&1].0);
    let ids: Vec<_> = first.edges.iter().chain(&last.edges).copied().collect();
    assert_eq!(ids, (0..pairs.len()).collect::<Vec<_>>());
    assert_eq!(m.edges[last.edges[0]].source.row, Some(MAX_EDGES));
}
#[test]
fn focus_search_and_direction_reset_pages_without_losing_root_or_context() {
    let n = MAX_NODES + 20;
    let pairs: Vec<_> = (0..n).map(|i| (i, (i + 1) % n)).collect();
    let m = model(n, &pairs);
    let mut state = GraphState::default();
    prepare(&mut state, &m);
    state.node_page = 1;
    prepare(&mut state, &m);
    state.query = "old search".into();
    focus(&mut state, &m.nodes[n - 1]);
    let focused = prepare(&mut state, &m);
    assert_eq!(focused.view.nodes[0], n - 1);
    assert_eq!(state.query, "");
    assert_eq!(state.node_page, 0);
    state.query = "TR_00003".into();
    state.node_page = 1;
    let searched = prepare(&mut state, &m);
    assert_eq!(state.node_page, 0);
    assert_eq!(searched.view.matches, 1);
    assert_eq!(searched.view.nodes, [3, 2, 4]);
    state.direction = Direction::Upstream;
    assert_eq!(prepare(&mut state, &m).view.nodes.len(), 3);
}
#[test]
fn cache_reuses_geometry_and_edge_paging_preserves_camera() {
    let m = model(2, &vec![(0, 1); MAX_EDGES + 1]);
    let mut state = GraphState::default();
    let first = prepare(&mut state, &m);
    assert!(Arc::ptr_eq(&first, &prepare(&mut state, &m)));
    state.fit = false;
    state.reset_camera = false;
    state.zoom = 0.7;
    state.pan = egui::vec2(37.0, -43.0);
    state.edge_page = 1;
    let second = prepare(&mut state, &m);
    assert_eq!(first.cells, second.cells);
    assert!(!state.fit);
    assert!(!state.reset_camera);
    assert_eq!(state.zoom, 0.7);
    assert_eq!(state.pan, egui::vec2(37.0, -43.0));
    assert_eq!(second.view.edges.len(), 1);
}
#[test]
fn fit_contains_both_extents_and_tiny_viewports_stay_finite() {
    for size in [
        egui::vec2(76_864.0, 184.0),
        egui::vec2(364.0, 30_784.0),
        egui::vec2(3000.0, 2400.0),
    ] {
        let viewport = egui::vec2(900.0, 380.0);
        let z = fit_zoom(size, viewport);
        assert!(size.x * z <= viewport.x && size.y * z <= viewport.y);
    }
    assert!(fit_zoom(egui::vec2(100.0, 100.0), egui::Vec2::ZERO).is_finite());
}

struct Screen {
    doc: MapDocument,
    graph: GraphState,
    target: Option<GraphTarget>,
}
type Harness = egui_kittest::Harness<'static, Screen>;
fn document(n: usize) -> MapDocument {
    let mut doc = ra2_map_document::test_support::document();
    for i in 0..n {
        let id = format!("TR_{i:05}");
        doc.set_ini(
            "Triggers",
            &id,
            Some(format!("Neutral,<none>,Node {i},0,1,1,1,0").into_bytes()),
        )
        .unwrap();
        doc.set_ini("Events", &id, Some(b"0".to_vec())).unwrap();
        doc.set_ini("Actions", &id, Some(b"0".to_vec())).unwrap();
    }
    doc.commit("graph fixture");
    doc
}
fn harness(doc: MapDocument, size: [f32; 2]) -> Harness {
    harness_with_step(doc, size, 0.25)
}
fn harness_with_step(doc: MapDocument, size: [f32; 2], step_dt: f32) -> Harness {
    egui_kittest::Harness::<Screen>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_accessibility_check(false)
        .with_max_steps(120)
        .with_step_dt(step_dt)
        .with_size(size)
        .build_ui_state(
            |ui, state| {
                if let Some(target) = show(ui, &state.doc, &mut state.graph) {
                    state.target = Some(target);
                }
            },
            Screen {
                doc,
                graph: GraphState::default(),
                target: None,
            },
        )
}
fn click(h: &mut Harness, label: &str) {
    h.get_by_role_and_label(egui::accesskit::Role::Button, label)
        .click();
    h.run();
}
fn bytes(h: &Harness) -> Vec<u8> {
    h.state().doc.snapshot().bytes().unwrap()
}

#[test]
fn ui_layout_fit_actual_size_and_restore_are_read_only_with_32px_buttons() {
    for size in [[1000.0, 800.0], [360.0, 700.0]] {
        let mut h = harness(document(3), size);
        h.run();
        let before = bytes(&h);
        let revision = h.state().doc.state_id;
        for label in ["自动布局", "适应视图", "恢复全图"]
            .into_iter()
            .chain(if size[0] >= 600. {
                vec![
                    "实际大小",
                    "上一页节点",
                    "下一页节点",
                    "上一页引用",
                    "下一页引用",
                ]
            } else {
                vec!["图形选项"]
            })
        {
            let rect = h
                .get_by_role_and_label(egui::accesskit::Role::Button, label)
                .rect();
            assert!(
                rect.width() >= 32.0 && rect.height() >= 32.0,
                "{label}: {rect:?}"
            );
        }
        let expected = h.state().graph.prepared.as_ref().unwrap().1.cells.clone();
        if size[0] < 600. {
            click(&mut h, "图形选项");
        }
        click(&mut h, "实际大小");
        assert_eq!(h.state().graph.zoom, 1.0);
        assert!(!h.state().graph.fit);
        click(&mut h, "适应视图");
        assert!(h.state().graph.fit);
        click(&mut h, "自动布局");
        assert_eq!(h.state().graph.prepared.as_ref().unwrap().1.cells, expected);
        click(&mut h, "恢复全图");
        assert!(h.state().graph.focus.is_none());
        assert_eq!(h.state().doc.state_id, revision);
        assert_eq!(bytes(&h), before);
        assert!(h.state().target.is_none());
    }
}
#[test]
fn ui_node_paging_search_and_focus_reset_to_first_page() {
    let mut h = harness(document(MAX_NODES + 1), [1000.0, 800.0]);
    h.run();
    let before = bytes(&h);
    click(&mut h, "下一页节点");
    assert_eq!(h.state().graph.node_page, 1);
    assert_eq!(
        h.state()
            .graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .view
            .nodes
            .len(),
        1
    );
    let label = format!(
        "聚焦节点: {}",
        h.state().graph.cache.as_ref().unwrap().2.nodes[MAX_NODES].label()
    );
    h.get_by_role_and_label(egui::accesskit::Role::Button, &label)
        .scroll_to_me();
    h.run();
    click(&mut h, &label);
    assert_eq!(h.state().graph.node_page, 0);
    assert!(h.state().graph.focus.is_some());
    click(&mut h, "恢复全图");
    h.state_mut().graph.query = "TR_00256".into();
    h.run();
    assert_eq!(
        h.state()
            .graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .view
            .nodes
            .len(),
        1
    );
    assert_eq!(bytes(&h), before);
}
#[test]
fn ui_source_navigation_keeps_exact_row_and_does_not_edit_document() {
    let mut doc = document(2);
    doc.set_ini(
        "Actions",
        "TR_00000",
        Some(
            mission::encode_list(&[
                mission::action(22, "TR_00001"),
                mission::action(22, "TR_00001"),
            ])
            .into_bytes(),
        ),
    )
    .unwrap();
    let mut h = harness(doc, [1000.0, 800.0]);
    h.run();
    let before = bytes(&h);
    let m = Arc::clone(&h.state().graph.cache.as_ref().unwrap().2);
    let edge = &m.edges[1];
    let label = format!(
        "定位来源: {} · {} → {} · {}",
        edge.source_label(),
        m.nodes[edge.from].id,
        m.nodes[edge.to].id,
        edge.relation.label()
    );
    h.get_all_by_label(&label).last().unwrap().scroll_to_me();
    h.run();
    h.get_all_by_label(&label).last().unwrap().click();
    h.run();
    assert_eq!(h.state().target, Some(edge.source.clone()));
    assert_eq!(h.state().target.as_ref().unwrap().row, Some(1));
    assert_eq!(bytes(&h), before);
}
#[test]
fn ui_model_revision_and_document_switch_invalidate_geometry_and_stale_focus() {
    let mut h = harness(document(2), [1000.0, 800.0]);
    h.run();
    let cached = Arc::clone(&h.state().graph.prepared.as_ref().unwrap().1);
    h.state_mut()
        .doc
        .set_ini(
            "Triggers",
            "TR_NEW",
            Some(b"Neutral,<none>,New,0,1,1,1,0".to_vec()),
        )
        .unwrap();
    h.run();
    assert!(!Arc::ptr_eq(
        &cached,
        &h.state().graph.prepared.as_ref().unwrap().1
    ));
    assert_eq!(
        h.state()
            .graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .view
            .nodes
            .len(),
        3
    );
    h.state_mut().graph.focus = Some(NodeKey::new(Kind::Trigger, "TR_NEW"));
    h.state_mut().graph.selected = Some(NodeKey::new(Kind::Trigger, "TR_NEW"));
    h.run();
    assert!(h.state().graph.selected.is_some());
    h.state_mut().doc.cancel();
    h.run();
    assert!(h.state().graph.focus.is_none());
    assert_eq!(
        h.state()
            .graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .view
            .nodes
            .len(),
        2
    );
    assert!(h.state().graph.selected.is_none());
    h.state_mut().graph.focus = Some(NodeKey::new(Kind::Trigger, "TR_00000"));
    h.state_mut().graph.selected = Some(NodeKey::new(Kind::Trigger, "TR_00000"));
    h.run();
    h.state_mut().doc = document(1);
    h.run();
    assert!(h.state().graph.focus.is_none());
    assert!(h.state().graph.selected.is_none());
    assert_eq!(
        h.state()
            .graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .view
            .nodes
            .len(),
        1
    );
}

#[test]
fn registry_insertion_order_does_not_change_keyed_positions() {
    let pairs = [(0, 2), (1, 2), (2, 3), (3, 1), (4, 5)];
    let a = model(7, &pairs);
    let mut b = Model::default();
    for node in a.nodes.iter().rev() {
        b.node(node.key.0, &node.id, Some(node.name.clone()));
    }
    b.incoming.resize_with(7, Vec::new);
    b.outgoing.resize_with(7, Vec::new);
    for edge in a.edges.iter().rev() {
        let from = b.lookup[&a.nodes[edge.from].key];
        let to = b.lookup[&a.nodes[edge.to].key];
        let index = b.edges.len();
        b.edges.push(Edge {
            from,
            to,
            relation: edge.relation.clone(),
            source: edge.source.clone(),
            opcode: edge.opcode,
        });
        b.outgoing[from].push(index);
        b.incoming[to].push(index);
    }
    let keyed = |m: &Model| {
        cells(m)
            .into_iter()
            .map(|(i, cell)| (m.nodes[i].key.clone(), cell))
            .collect::<BTreeMap<_, _>>()
    };
    assert_eq!(keyed(&a), keyed(&b));
}
#[test]
fn dense_page_keeps_bounded_draw_work_and_unique_positions() {
    let n = MAX_NODES;
    let pairs: Vec<_> = (0..n).flat_map(|a| (0..n).map(move |b| (a, b))).collect();
    let m = model(n, &pairs);
    let start = std::time::Instant::now();
    let first = m.view(None, "", Direction::Both);
    assert_eq!(first.edges.len(), MAX_EDGES);
    assert_eq!(first.edge_count, n * n);
    assert_eq!(first.layout_edges.len(), n * n);
    let result = layout(&m, &first);
    unique(&result, n);
    eprintln!(
        "dense 256-node / 65,536-edge projection + layout: {:?}",
        start.elapsed()
    );
}

#[test]
fn ui_edge_page_reaches_late_source_rows_without_moving_nodes_or_camera() {
    let mut doc = document(40);
    for i in 0..40 {
        doc.set_ini(
            "Actions",
            &format!("TR_{i:05}"),
            Some(mission::encode_list(&vec![mission::action(22, "TR_00000"); 15]).into_bytes()),
        )
        .unwrap();
    }
    let mut h = harness(doc, [1000.0, 800.0]);
    h.run();
    let before = bytes(&h);
    let positions = h.state().graph.prepared.as_ref().unwrap().1.cells.clone();
    click(&mut h, "实际大小");
    click(&mut h, "下一页引用");
    assert_eq!(h.state().graph.edge_page, 1);
    assert_eq!(h.state().graph.zoom, 1.0);
    assert!(!h.state().graph.fit);
    let prepared = Arc::clone(&h.state().graph.prepared.as_ref().unwrap().1);
    assert_eq!(prepared.cells, positions);
    assert_eq!(prepared.view.edges.len(), 88);
    let m = Arc::clone(&h.state().graph.cache.as_ref().unwrap().2);
    let edge = &m.edges[prepared.view.edges[0]];
    let label = format!(
        "定位来源: {} · {} → {} · {}",
        edge.source_label(),
        m.nodes[edge.from].id,
        m.nodes[edge.to].id,
        edge.relation.label()
    );
    h.get_all_by_label(&label).last().unwrap().scroll_to_me();
    h.run();
    let rect = h.get_all_by_label(&label).last().unwrap().rect();
    assert!(rect.width() >= 32.0 && rect.height() >= 32.0);
    h.get_all_by_label(&label).last().unwrap().click();
    h.run();
    assert_eq!(h.state().target, Some(edge.source.clone()));
    assert_eq!(bytes(&h), before);
}
#[test]
fn ui_cross_page_source_and_endpoint_remain_navigable() {
    let mut doc = document(MAX_NODES + 1);
    let target_id = format!("TR_{MAX_NODES:05}");
    doc.set_ini(
        "Actions",
        "TR_00000",
        Some(mission::encode_list(&[mission::action(22, &target_id)]).into_bytes()),
    )
    .unwrap();
    let mut h = harness(doc, [1000.0, 800.0]);
    h.run();
    let before = bytes(&h);
    let prepared = &h.state().graph.prepared.as_ref().unwrap().1;
    assert_eq!(prepared.view.boundary_edges, 1);
    assert_eq!(prepared.view.edges.len(), 1);
    assert!(prepared.view.layout_edges.is_empty());
    let label = format!("聚焦节点: {target_id}");
    h.get_by_role_and_label(egui::accesskit::Role::Button, &label)
        .scroll_to_me();
    h.run();
    click(&mut h, &label);
    assert_eq!(
        h.state().graph.focus,
        Some(NodeKey::new(Kind::Trigger, &target_id))
    );
    assert_eq!(
        h.state()
            .graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .view
            .nodes
            .len(),
        2
    );
    assert_eq!(bytes(&h), before);
}

#[test]
fn trigger_colors_use_shared_palette_and_do_not_color_variables_or_orphans() {
    use mission::markers::{self, MarkerColor};
    let mut doc = document(MarkerColor::ALL.len());
    for (i, color) in MarkerColor::ALL.into_iter().enumerate() {
        markers::set_color(&mut doc, &format!("TR_{i:05}"), Some(color)).unwrap();
    }
    doc.set_ini("VariableNames", "7", Some(b"Ready,0".to_vec()))
        .unwrap();
    doc.set_ini("EditorTriggerInfo", "7", Some(b"Red".to_vec()))
        .unwrap();
    doc.set_ini("EditorTriggerInfo", "TR_MISSING", Some(b"Red".to_vec()))
        .unwrap();
    doc.set_ini(
        "Actions",
        "TR_00000",
        Some(mission::encode_list(&[mission::action(22, "TR_MISSING")]).into_bytes()),
    )
    .unwrap();
    let before = doc.snapshot().bytes().unwrap();
    let m = Model::build(&doc);
    for (i, color) in MarkerColor::ALL.into_iter().enumerate() {
        let node = &m.nodes[m.lookup[&NodeKey::new(Kind::Trigger, &format!("TR_{i:05}"))]];
        assert_eq!(node.color, Some(color));
        assert!(
            node.hover_text()
                .contains(crate::i18n::text(super::super::markers::color_label(color)))
        );
    }
    let variable = &m.nodes[m.lookup[&NodeKey::new(Kind::Variable, "7")]];
    assert!(variable.color.is_none());
    let missing = &m.nodes[m.lookup[&NodeKey::new(Kind::Trigger, "TR_MISSING")]];
    assert!(!missing.defined);
    assert!(missing.color.is_none());
    assert!(missing.hover_text().contains("未定义"));
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
}
#[test]
fn marker_strips_stay_inside_cards_and_clear_of_selection_outline() {
    for zoom in [MIN_ZOOM, 0.25, 1.0, MAX_ZOOM] {
        let card =
            egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(210.0, 78.0) * zoom);
        let strip = marker_strip(card, zoom);
        assert!(card.contains_rect(strip));
        assert!(strip.width() > 0.0 && strip.height() > 0.0);
        assert!(strip.left() > card.left());
        assert!(strip.right() < card.right());
        assert!(strip.top() > card.top());
        assert!(strip.bottom() < card.bottom());
    }
}
fn painted_rects(shape: &egui::Shape, result: &mut Vec<egui::epaint::RectShape>) {
    match shape {
        egui::Shape::Rect(rect) => result.push(rect.clone()),
        egui::Shape::Vec(shapes) => {
            for child in shapes {
                painted_rects(child, result);
            }
        }
        _ => {}
    }
}
#[test]
fn ui_marker_strip_preserves_selected_outline_and_named_color_through_pending_edits() {
    use mission::markers::{self, MarkerColor};
    let mut doc = document(1);
    markers::set_color(&mut doc, "TR_00000", Some(MarkerColor::Purple)).unwrap();
    doc.commit("purple marker");
    let mut h = harness(doc, [1000.0, 800.0]);
    h.state_mut().graph.focus = Some(NodeKey::new(Kind::Trigger, "TR_00000"));
    h.state_mut().graph.selected = Some(NodeKey::new(Kind::Trigger, "TR_00000"));
    h.run();
    let before = bytes(&h);
    h.get_by_label("当前颜色：紫色");
    let mut rects = Vec::new();
    for shape in &h.output().shapes {
        painted_rects(&shape.shape, &mut rects);
    }
    let marker_color = super::super::markers::color32(MarkerColor::Purple);
    let strip = rects
        .iter()
        .find(|r| r.fill == marker_color)
        .expect("actual node marker strip is painted");
    let card = rects
        .iter()
        .find(|r| r.fill == egui::Color32::from_rgb(38, 59, 88) && r.rect.contains_rect(strip.rect))
        .unwrap();
    assert!(rects.iter().any(|r| r.rect == card.rect
        && r.stroke.width == 2.5
        && r.stroke.color != egui::Color32::GRAY));
    assert!(h.state().graph.focus.is_some());
    assert_eq!(bytes(&h), before);
    let previous_layout = h.state().graph.prepared.as_ref().unwrap().1.cells.clone();
    // Same state_id: the graph must still observe pending marker edits/cancellation.
    let revision = h.state().doc.state_id;
    markers::set_color(&mut h.state_mut().doc, "TR_00000", Some(MarkerColor::Red)).unwrap();
    h.run();
    h.get_by_label("当前颜色：红色");
    assert_eq!(h.state().doc.state_id, revision);
    assert_eq!(
        h.state().graph.prepared.as_ref().unwrap().1.cells,
        previous_layout
    );
    h.state_mut().doc.cancel();
    h.run();
    h.get_by_label("当前颜色：紫色");
    assert_eq!(bytes(&h), before);
}

#[test]
#[cfg(feature = "ui-test-video")]
fn rendered_branching_graph_keeps_cycles_and_colors_read_only() {
    let mut doc = document(26);
    for i in 0..20 {
        let targets: Vec<_> = [2 * i + 1, 2 * i + 2]
            .into_iter()
            .filter(|&n| n < 20)
            .map(|n| mission::action(22, &format!("TR_{n:05}")))
            .collect();
        doc.set_ini(
            "Actions",
            &format!("TR_{i:05}"),
            Some(mission::encode_list(&targets).into_bytes()),
        )
        .unwrap();
    }
    for i in 20..26 {
        doc.set_ini(
            "Actions",
            &format!("TR_{i:05}"),
            Some(
                mission::encode_list(&[mission::action(
                    22,
                    &format!("TR_{:05}", 20 + (i - 19) % 6),
                )])
                .into_bytes(),
            ),
        )
        .unwrap();
    }
    for i in 0..26 {
        mission::markers::set_color(
            &mut doc,
            &format!("TR_{i:05}"),
            Some(mission::markers::MarkerColor::PICKER[i % 8]),
        )
        .unwrap();
    }
    let mut h = harness(doc, [1280., 900.]);
    h.run();
    let before = bytes(&h);
    click(&mut h, "适应视图");
    h.render()
        .unwrap()
        .save(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/trigger-workspace/phase3-auto-layout.png"),
        )
        .unwrap();
    assert_eq!(bytes(&h), before);
}

fn camera_node(h: &Harness) -> (usize, egui::Pos2) {
    let graph = &h.state().graph;
    let cells = &graph.prepared.as_ref().unwrap().1.cells;
    cells
        .iter()
        .find_map(|(&index, &(column, row))| {
            let center = graph.viewport.min
                + graph.pan
                + egui::vec2(137.0 + column as f32 * 300.0, 71.0 + row as f32 * 120.0) * graph.zoom;
            graph
                .viewport
                .shrink(20.0)
                .contains(center)
                .then_some((index, center))
        })
        .expect("a node must be visible for the camera interaction test")
}

fn camera_wheel(h: &mut Harness, at: egui::Pos2, delta: f32, modifiers: egui::Modifiers) {
    h.hover_at(at);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, delta),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers,
    });
    h.run();
}

fn camera_pointer(h: &mut Harness, at: egui::Pos2, button: egui::PointerButton, pressed: bool) {
    h.event(egui::Event::PointerMoved(at));
    h.event(egui::Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
}

#[test]
fn ui_camera_wheel_zooms_at_node_without_scrolling_or_writing_map() {
    let mut h = harness(document(24), [1000.0, 900.0]);
    h.run();
    let before = bytes(&h);
    let revision = h.state().doc.state_id;
    let (_, at) = camera_node(&h);
    let graph = &h.state().graph;
    let viewport = graph.viewport;
    let zoom = graph.zoom;
    let world = (at - viewport.min - graph.pan) / zoom;
    camera_wheel(&mut h, at, 120.0, egui::Modifiers::NONE);
    let graph = &h.state().graph;
    assert!(graph.zoom > zoom);
    assert!(!graph.fit);
    assert_eq!(
        graph.viewport, viewport,
        "wheel must not scroll the outer page"
    );
    assert!(((at - viewport.min - graph.pan) / graph.zoom - world).length() < 0.01);
    let enlarged = graph.zoom;
    #[cfg(feature = "ui-test-video")]
    {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/trigger-workspace/graph-navigation");
        std::fs::create_dir_all(&root).unwrap();
        h.render()
            .unwrap()
            .save(root.join("wheel-zoom.png"))
            .unwrap();
    }
    camera_wheel(&mut h, at, -120.0, egui::Modifiers::NONE);
    assert!(h.state().graph.zoom < enlarged);
    assert!(
        ((at - viewport.min - h.state().graph.pan) / h.state().graph.zoom - world).length() < 0.01
    );
    assert_eq!(h.state().doc.state_id, revision);
    assert_eq!(bytes(&h), before);
    assert!(h.state().target.is_none());
}

#[test]
fn ui_camera_right_and_middle_drag_work_over_nodes_and_past_canvas_edges() {
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        for over_node in [true, false] {
            let mut h = harness(document(24), [1000.0, 900.0]);
            h.run();
            let before = bytes(&h);
            let revision = h.state().doc.state_id;
            let viewport = h.state().graph.viewport;
            let start = if over_node {
                camera_node(&h).1
            } else {
                viewport.left_top() + egui::vec2(10.0, 10.0)
            };
            let pan = h.state().graph.pan;
            h.hover_at(start);
            h.run();
            camera_pointer(&mut h, start, button, true);
            let moved = start + egui::vec2(42.0, 31.0);
            h.event(egui::Event::PointerMoved(moved));
            h.step();
            assert!(
                (h.state().graph.pan - pan - (moved - start)).length() < 0.01,
                "{button:?}, node={over_node}, viewport={viewport:?}, start={start:?}, pan_before={pan:?}, pan_after={:?}, dragging={:?}",
                h.state().graph.pan,
                h.ctx.dragged_id()
            );
            let outside = viewport.right_bottom() + egui::vec2(25.0, 35.0);
            h.event(egui::Event::PointerMoved(outside));
            h.step();
            assert!((h.state().graph.pan - pan - (outside - start)).length() < 0.01);
            camera_pointer(&mut h, outside, button, false);
            h.run();
            assert_eq!(h.state().graph.viewport, viewport);
            assert!(!h.state().graph.fit);
            assert!(h.state().target.is_none(), "dragging must not navigate");
            let stopped = h.state().graph.pan;
            h.hover_at(start);
            h.run();
            assert_eq!(h.state().graph.pan, stopped);
            assert_eq!(h.state().doc.state_id, revision);
            assert_eq!(bytes(&h), before);
            click(&mut h, "适应视图");
            assert!(h.state().graph.fit);
            assert!(h.state().graph.pan.length() < 500.0);
        }
    }
}

#[test]
fn ui_camera_wheel_outside_canvas_preserves_zoom_and_only_double_click_navigates() {
    let mut h = harness_with_step(document(24), [1000.0, 900.0], 1.0 / 60.0);
    h.run();
    let before = bytes(&h);
    let zoom = h.state().graph.zoom;
    let at = h.get_by_label("搜索关系节点").rect().center();
    camera_wheel(&mut h, at, -120.0, egui::Modifiers::NONE);
    assert_eq!(h.state().graph.zoom, zoom);
    click(&mut h, "适应视图");
    let (index, node) = camera_node(&h);
    let expected = h.state().graph.cache.as_ref().unwrap().2.nodes[index].target();
    let camera = (
        h.state().graph.zoom,
        h.state().graph.pan,
        h.state().graph.viewport,
    );
    let cells = h.state().graph.prepared.as_ref().unwrap().1.cells.clone();
    h.hover_at(node);
    h.run();
    // Separate this gesture from the preceding toolbar click; egui also counts triples.
    h.run_steps(24);
    camera_pointer(&mut h, node, egui::PointerButton::Primary, true);
    camera_pointer(&mut h, node, egui::PointerButton::Primary, false);
    h.run();
    assert!(
        h.state().target.is_none(),
        "a single click must stay in the graph"
    );
    assert_eq!(
        h.state().graph.selected,
        Some(NodeKey::new(expected.kind, &expected.id))
    );
    assert!(
        h.state().graph.focus.is_none(),
        "selection is not a graph filter"
    );
    assert_eq!(
        (
            h.state().graph.zoom,
            h.state().graph.pan,
            h.state().graph.viewport
        ),
        camera
    );
    assert_eq!(h.state().graph.prepared.as_ref().unwrap().1.cells, cells);
    let previous_time = h.ctx.input(|i| i.time);
    camera_pointer(&mut h, node, egui::PointerButton::Primary, true);
    camera_pointer(&mut h, node, egui::PointerButton::Primary, false);
    h.run();
    assert_eq!(
        h.state().target,
        Some(expected),
        "double click at {node:?}; previous time={previous_time}; now={}; selected={:?}",
        h.ctx.input(|i| i.time),
        h.state().graph.selected
    );
    assert_eq!(bytes(&h), before);
}

#[test]
fn ui_camera_control_wheel_and_canvas_edge_navigation_remain_read_only() {
    let mut doc = document(2);
    doc.set_ini(
        "Actions",
        "TR_00000",
        Some(
            mission::encode_list(&[
                mission::action(22, "TR_00001"),
                mission::action(22, "TR_00001"),
            ])
            .into_bytes(),
        ),
    )
    .unwrap();
    let mut h = harness(doc, [1000.0, 900.0]);
    h.run();
    let before = bytes(&h);
    let (_, at) = camera_node(&h);
    let previous = h.state().graph.zoom;
    camera_wheel(&mut h, at, 120.0, egui::Modifiers::CTRL);
    assert!(h.state().graph.zoom > previous);
    assert!(h.state().graph.zoom <= MAX_ZOOM);
    click(&mut h, "适应视图");
    let model = Arc::clone(&h.state().graph.cache.as_ref().unwrap().2);
    let edge = &model.edges[1];
    let label = format!(
        "定位来源: {} · {} → {} · {}",
        edge.source_label(),
        model.nodes[edge.from].id,
        model.nodes[edge.to].id,
        edge.relation.label()
    );
    let canvas_edge = h
        .get_all_by_label(&label)
        .next()
        .expect("canvas edge label");
    assert!(h.state().graph.viewport.contains_rect(canvas_edge.rect()));
    canvas_edge.click();
    h.run();
    assert_eq!(h.state().target, Some(edge.source.clone()));
    assert_eq!(h.state().target.as_ref().unwrap().row, Some(1));
    assert_eq!(bytes(&h), before);
}

#[test]
fn ui_zoom_percentage_displays_and_edits_percent_not_internal_scale() {
    let mut h = egui_kittest::Harness::<GraphState>::builder()
        .with_context_setup(|ctx| {
            crate::ui_theme::install(ctx);
            ctx.add_font_provider(Arc::new(
                egui_system_font_provider::SystemFontProvider::new(),
            ));
        })
        .with_size([600.0, 200.0])
        .with_accessibility_check(false)
        .build_ui_state(zoom_control, GraphState::default());
    h.run();
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "缩放")
            .value()
            .as_deref(),
        Some("100%")
    );
    let slider = h.get_by_role_and_label(egui::accesskit::Role::Slider, "缩放");
    slider.set_value_accesskit(75.0);
    h.run();
    assert_eq!(h.state().zoom, 0.75);
    assert!(!h.state().fit);
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "缩放")
            .value()
            .as_deref(),
        Some("75%")
    );
    #[cfg(feature = "ui-test-video")]
    {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/trigger-workspace/graph-navigation");
        std::fs::create_dir_all(&path).unwrap();
        h.render()
            .unwrap()
            .save(path.join("zoom-percent.png"))
            .unwrap();
    }
    // Exercise the actual text editor too, not only AccessKit SetValue.
    h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "缩放")
        .click();
    h.run();
    h.event(egui::Event::Text("37.5".to_owned()));
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().zoom, 0.375);
    assert!(!h.state().fit);
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "缩放")
            .value()
            .as_deref(),
        Some("37.5%")
    );
    h.state_mut().zoom = 0.372829;
    h.run();
    assert_eq!(
        h.state().zoom,
        0.372829,
        "display formatting must not round the actual camera scale"
    );
    h.state_mut().zoom = MIN_ZOOM;
    h.run();
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "缩放")
            .value()
            .as_deref(),
        Some("0.1%")
    );
    h.state_mut().zoom = MAX_ZOOM;
    h.run();
    assert_eq!(
        h.get_by_role_and_label(egui::accesskit::Role::SpinButton, "缩放")
            .value()
            .as_deref(),
        Some("200%")
    );
}

#[test]
fn ui_selection_highlights_direct_relations_and_open_definition_still_navigates() {
    let mut doc = document(4);
    for (from, to) in [(0, 1), (1, 2)] {
        doc.set_ini(
            "Actions",
            &format!("TR_{from:05}"),
            Some(mission::encode_list(&[mission::action(22, &format!("TR_{to:05}"))]).into_bytes()),
        )
        .unwrap();
    }
    let mut h = harness(doc, [1000.0, 900.0]);
    h.run();
    let before = bytes(&h);
    h.state_mut().graph.selected = Some(NodeKey::new(Kind::Trigger, "TR_00001"));
    h.run();
    let mut rects = Vec::new();
    for shape in &h.output().shapes {
        painted_rects(&shape.shape, &mut rects);
    }
    let fill = egui::Color32::from_rgb(38, 59, 88);
    assert_eq!(
        rects.iter().filter(|r| r.fill == fill).count(),
        3,
        "selected node and both direct neighbors stay highlighted"
    );
    assert_eq!(
        rects
            .iter()
            .filter(|r| r.fill == fill.gamma_multiply(0.4))
            .count(),
        1,
        "unrelated node is dimmed"
    );
    assert!(h.state().target.is_none());
    #[cfg(feature = "ui-test-video")]
    {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/trigger-workspace/graph-navigation");
        std::fs::create_dir_all(&path).unwrap();
        h.render()
            .unwrap()
            .save(path.join("selected-node.png"))
            .unwrap();
    }
    let expected = h
        .state()
        .graph
        .cache
        .as_ref()
        .unwrap()
        .2
        .nodes
        .iter()
        .find(|n| n.id == "TR_00001")
        .unwrap()
        .target();
    let label = "打开定义: 触发器 · Node 1 [TR_00001]";
    h.get_by_label(label).scroll_to_me();
    h.run();
    click(&mut h, label);
    assert_eq!(h.state().target, Some(expected));
    assert_eq!(bytes(&h), before);
    click(&mut h, "恢复全图");
    assert!(h.state().graph.selected.is_none());
}

#[test]
fn ui_rapid_node_switch_then_double_click_opens_only_the_second_node() {
    // At 1%, separate nodes also fall within egui's multi-click distance.
    // Their first clicks must still only select, not navigate.
    for tiny_zoom in [false, true] {
        let mut h = harness_with_step(document(2), [1000.0, 900.0], 1.0 / 60.0);
        h.run();
        if tiny_zoom {
            h.state_mut().graph.fit = false;
            h.state_mut().graph.zoom = 0.01;
            h.state_mut().graph.pan = egui::vec2(30.0, 30.0);
            h.run();
        }
        h.run_steps(24);
        let before = bytes(&h);
        let graph = &h.state().graph;
        let nodes: Vec<_> = graph
            .prepared
            .as_ref()
            .unwrap()
            .1
            .cells
            .iter()
            .map(|(&index, &(x, y))| {
                let at = graph.viewport.min
                    + graph.pan
                    + egui::vec2(137.0 + x as f32 * 300.0, 71.0 + y as f32 * 120.0) * graph.zoom;
                (at, graph.cache.as_ref().unwrap().2.nodes[index].target())
            })
            .collect();
        for (at, target) in &nodes {
            camera_pointer(&mut h, *at, egui::PointerButton::Primary, true);
            camera_pointer(&mut h, *at, egui::PointerButton::Primary, false);
            h.run();
            assert!(
                h.state().target.is_none(),
                "switching nodes must not open a definition (tiny={tiny_zoom})"
            );
            assert_eq!(
                h.state().graph.selected,
                Some(NodeKey::new(target.kind, &target.id))
            );
        }
        camera_pointer(&mut h, nodes[1].0, egui::PointerButton::Primary, true);
        camera_pointer(&mut h, nodes[1].0, egui::PointerButton::Primary, false);
        h.run();
        assert_eq!(
            h.state().target,
            Some(nodes[1].1.clone()),
            "the second click on the same node must open it even after a rapid selection elsewhere (tiny={tiny_zoom})"
        );
        assert_eq!(bytes(&h), before);
    }
}

#[test]
fn ui_right_or_middle_click_then_single_left_click_does_not_navigate() {
    for button in [egui::PointerButton::Secondary, egui::PointerButton::Middle] {
        let mut h = harness_with_step(document(2), [1000.0, 900.0], 1.0 / 60.0);
        h.run();
        let (_, at) = camera_node(&h);
        camera_pointer(&mut h, at, egui::PointerButton::Primary, true);
        camera_pointer(&mut h, at, egui::PointerButton::Primary, false);
        h.run();
        h.run_steps(24);
        assert!(h.state().graph.selected.is_some());
        camera_pointer(&mut h, at, button, true);
        camera_pointer(&mut h, at, button, false);
        h.run();
        camera_pointer(&mut h, at, egui::PointerButton::Primary, true);
        camera_pointer(&mut h, at, egui::PointerButton::Primary, false);
        h.run();
        assert!(
            h.state().target.is_none(),
            "{button:?} followed by one left click is not a double left click"
        );
    }
}
