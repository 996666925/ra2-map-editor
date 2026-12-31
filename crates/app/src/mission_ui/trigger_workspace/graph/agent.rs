//! Agent navigation reads the actual GUI graph and never opens map transactions.
use super::*;
use anyhow::{Context, Result, ensure};
use ra2_map_mcp::contracts::{
    GraphDirection, GraphKind, GraphNode, GraphOperation, GraphPage, MissionGraphState,
};
use serde_json::{Value, json};

const MAX_PAGE_BYTES: usize = 4800;

/// The page identity depends on the synchronized model and the actual GUI page.
struct AgentView {
    model: Arc<Model>,
    prepared: Arc<PreparedView>,
    snapshot_id: String,
}

fn node_kind(key: &NodeKey) -> &'static str {
    if key.0 == Kind::Trigger {
        "trigger"
    } else {
        "variable"
    }
}

fn identity(node: &NodeKey) -> Value {
    json!({"kind": node_kind(node), "id": bounded(&node.1, 96)})
}

fn bounded(text: &str, max: usize) -> Value {
    let mut result = String::new();
    let mut bytes = 0;
    for c in text.chars().take(max) {
        let cost = serde_json::to_string(&c).unwrap().len() - 2;
        if bytes + cost > max * 3 {
            break;
        }
        result.push(c);
        bytes += cost;
    }
    let truncated = result.len() < text.len();
    json!({"text": result, "truncated": truncated})
}

fn node_value(node: &Node, index: usize, snapshot: &str) -> Value {
    let tags: Vec<_> = node
        .tags
        .iter()
        .take(4)
        .map(|tag| bounded(tag, 32))
        .collect();
    json!({
        "node": {"snapshot_id": snapshot, "index": index},
        "kind": node_kind(&node.key),
        "id": bounded(&node.id, 96),
        "name": bounded(&node.name, 96),
        "defined": node.defined,
        "color": node.color.map(|c| format!("{c:?}")),
        "tags": tags,
        "tags_total": node.tags.len(),
    })
}

fn edge_value(model: &Model, index: usize, snapshot: &str) -> Value {
    let edge = &model.edges[index];
    let (relation, tag) = match &edge.relation {
        Relation::Direct => ("direct", None),
        Relation::ViaTag(tag) => ("via_tag", Some(bounded(tag, 32))),
        Relation::Linked => ("linked", None),
        Relation::Read => ("read", None),
        Relation::Write => ("write", None),
    };
    let source = NodeKey::new(edge.source.kind, &edge.source.id);
    let node = model
        .lookup
        .get(&source)
        .map(|index| json!({"snapshot_id": snapshot, "index": index}));
    json!({
        "index": index,
        "from": node_value(&model.nodes[edge.from], edge.from, snapshot),
        "to": node_value(&model.nodes[edge.to], edge.to, snapshot),
        "relation": relation,
        "tag": tag,
        "source": {"node": node, "event": edge.source.event, "row": edge.source.row},
        "opcode": edge.opcode,
    })
}

fn vector(value: [f32; 2]) -> Result<egui::Vec2> {
    ensure!(
        value
            .iter()
            .all(|v| v.is_finite() && v.abs() <= 10_000_000.),
        "Graph coordinates must be finite and within +/-10000000 points"
    );
    Ok(egui::vec2(value[0], value[1]))
}
impl GraphState {
    pub(super) fn reset_view(&mut self) {
        self.query.clear();
        self.focus = None;
        self.selected = None;
        self.direction = Direction::Both;
        self.node_page = 0;
        self.edge_page = 0;
        self.prepared = None;
        self.fit_view();
    }
    pub(super) fn fit_view(&mut self) {
        self.fit = true;
        self.reset_camera = true;
    }
    pub(super) fn auto_layout(&mut self) {
        self.prepared = None;
        self.fit_view();
    }
    pub(super) fn one_to_one(&mut self) {
        self.zoom = 1.;
        self.fit = false;
        self.reset_camera = true;
    }

    fn agent_view(&mut self, doc: &MapDocument) -> AgentView {
        let model = synchronize(doc, self);
        let prepared = prepare(self, &model);
        let page_identity = json!([
            doc.id.to_string(),
            doc.edit_revision().to_string(),
            self.query,
            self.focus
                .as_ref()
                .map(|n| json!([format!("{:?}", n.0), n.1])),
            format!("{:?}", self.direction),
            self.node_page,
            self.edge_page
        ]);
        let snapshot_id =
            vera20k_core::util::sha256::sha256_hex(&serde_json::to_vec(&page_identity).unwrap());
        AgentView {
            model,
            prepared,
            snapshot_id,
        }
    }

    pub(in crate::mission_ui) fn agent_snapshot(&mut self, doc: &MapDocument) -> Value {
        let AgentView {
            model,
            prepared,
            snapshot_id,
        } = self.agent_view(doc);
        let view = &prepared.view;
        let query: String = self.query.chars().take(128).collect();
        let direction = match self.direction {
            Direction::Upstream => "upstream",
            Direction::Downstream => "downstream",
            Direction::Both => "both",
        };
        json!({
            "document_id": doc.id.to_string(),
            "revision": doc.edit_revision().to_string(),
            "snapshot_id": snapshot_id,
            "query": query,
            "query_truncated": query.len() < self.query.len(),
            "query_utf8_bytes": self.query.len(),
            "query_digest": vera20k_core::util::sha256::sha256_hex(self.query.as_bytes()),
            "focus_index": self.focus.as_ref().and_then(|n| model.lookup.get(n)),
            "selected_index": self.selected.as_ref().and_then(|n| model.lookup.get(n)),
            "focus": self.focus.as_ref().map(identity),
            "selected": self.selected.as_ref().map(identity),
            "direction": direction,
            "camera": {
                "zoom": self.zoom, "pan_points": [self.pan.x, self.pan.y],
                "fit": self.fit, "reset_pending": self.reset_camera,
            },
            "gui_page": {
                "node_page": view.node_page, "node_pages": view.node_pages,
                "edge_page": view.edge_page, "edge_pages": view.edge_pages,
                "nodes": view.nodes.len(), "edges": view.edges.len(),
            },
            "counts": {
                "all_nodes": model.nodes.len(), "all_edges": model.edges.len(),
                "candidates": view.candidate_count, "matches": view.matches,
                "available_edges": view.edge_count, "boundary_edges": view.boundary_edges,
                "invalid_lists": model.invalid_lists, "unresolved_tags": model.unresolved_tags,
            },
            "semantics": "read_only_references_not_execution_order_or_boolean_logic",
        })
    }

    pub(in crate::mission_ui) fn agent_pages(
        &mut self,
        doc: &MapDocument,
        request: &MissionGraphState,
    ) -> Result<Value> {
        let AgentView {
            model,
            prepared,
            snapshot_id,
        } = self.agent_view(doc);
        let mut result = json!({});
        let mut used_bytes = 2;
        for (name, page, edges) in [
            ("nodes_page", &request.nodes, false),
            ("edges_page", &request.edges, true),
        ] {
            let Some(page) = page else { continue };
            ensure!(
                page.snapshot_id == snapshot_id,
                "Graph changed; read editor_mission_graph_state before paging"
            );
            let indexes = if edges {
                &prepared.view.edges
            } else {
                &prepared.view.nodes
            };
            let (offset, end) = page_bounds(page, indexes.len())?;
            let mut items = Vec::new();
            for &index in &indexes[offset..end] {
                let item = if edges {
                    edge_value(&model, index, &snapshot_id)
                } else {
                    let mut value = node_value(&model.nodes[index], index, &snapshot_id);
                    value["index"] = json!(index);
                    value["layout_cell"] = json!(prepared.cells.get(&index));
                    value
                };
                let size = serde_json::to_vec(&item)?.len() + 1;
                ensure!(size <= MAX_PAGE_BYTES, "Graph item exceeds response budget");
                if used_bytes + size > MAX_PAGE_BYTES {
                    break;
                }
                used_bytes += size;
                items.push(item);
            }
            let delivered = offset + items.len();
            result[name] = json!({
                "snapshot_id": snapshot_id,
                "offset": offset,
                "total": indexes.len(),
                "next_offset": (delivered < indexes.len()).then_some(delivered),
                "max_page_item_bytes": MAX_PAGE_BYTES,
            });
            result[name]["items"] = Value::Array(items);
        }
        Ok(result)
    }
    pub(in crate::mission_ui) fn agent_target(
        &self,
        doc: &MapDocument,
        operation: &GraphOperation,
    ) -> Result<GraphTarget> {
        let AgentView {
            model, snapshot_id, ..
        } = self.clone().agent_view(doc);
        let target = match operation {
            GraphOperation::OpenDefinition { node } => {
                model.nodes[resolve_node(&model, &snapshot_id, node)?].target()
            }
            GraphOperation::LocateSource { edge } => {
                ensure!(
                    snapshot_id == edge.snapshot_id,
                    "Graph edge snapshot changed; read edges again"
                );
                model
                    .edges
                    .get(edge.index as usize)
                    .context("Unknown graph edge index")?
                    .source
                    .clone()
            }
            _ => anyhow::bail!("Operation has no graph target"),
        };
        let local = mission::ids(doc, target.kind)
            .into_iter()
            .find(|id| mission::same_id(target.kind, id, &target.id));
        Ok(GraphTarget {
            id: local.context("Graph node has no local definition to open")?,
            ..target
        })
    }
    pub(in crate::mission_ui) fn agent_command(
        &mut self,
        doc: &MapDocument,
        operation: &GraphOperation,
    ) -> Result<()> {
        let mut next = self.clone();
        let AgentView {
            model,
            prepared,
            snapshot_id,
        } = next.agent_view(doc);
        match operation {
            GraphOperation::Search { query } => {
                ensure!(query.len() <= 1024, "Graph search exceeds UTF8 budget");
                next.query = query.clone();
                next.node_page = 0;
                next.edge_page = 0;
            }
            GraphOperation::Direction { direction } => {
                next.direction = match direction {
                    GraphDirection::Upstream => Direction::Upstream,
                    GraphDirection::Downstream => Direction::Downstream,
                    GraphDirection::Both => Direction::Both,
                };
                next.node_page = 0;
                next.edge_page = 0;
            }
            GraphOperation::Focus { node } | GraphOperation::Select { node } => {
                let selected = node
                    .as_ref()
                    .map(|node| resolve_node(&model, &snapshot_id, node))
                    .transpose()?;
                if matches!(operation, GraphOperation::Focus { .. }) {
                    if let Some(index) = selected {
                        focus(&mut next, &model.nodes[index]);
                    } else {
                        next.focus = None;
                        next.node_page = 0;
                        next.edge_page = 0;
                    }
                } else {
                    next.selected = selected.map(|i| model.nodes[i].key.clone());
                    next.last_node_click = None;
                }
            }
            GraphOperation::Page {
                node_page,
                edge_page,
            } => {
                ensure!(
                    (*node_page as usize) < prepared.view.node_pages,
                    "Graph node page outside range"
                );
                let changing_node = next.node_page != *node_page as usize;
                ensure!(
                    !changing_node || *edge_page == 0,
                    "Changing node page requires edge_page=0"
                );
                let view = model.paged_view(
                    next.focus.as_ref(),
                    &next.query,
                    next.direction,
                    *node_page as usize,
                    *edge_page as usize,
                );
                ensure!(
                    (*edge_page as usize) < view.edge_pages,
                    "Graph edge page outside range"
                );
                next.node_page = *node_page as usize;
                next.edge_page = *edge_page as usize;
            }
            GraphOperation::Reset => next.reset_view(),
            GraphOperation::AutoLayout => next.auto_layout(),
            GraphOperation::Fit => next.fit_view(),
            GraphOperation::OneToOne => next.one_to_one(),
            GraphOperation::CameraSet { zoom, pan_points } => {
                ensure!(
                    zoom.is_finite() && (MIN_ZOOM..=MAX_ZOOM).contains(zoom),
                    "Graph zoom outside 0.001..2"
                );
                next.zoom = *zoom;
                next.pan = vector(*pan_points)?;
                next.fit = false;
                next.reset_camera = false;
            }
            GraphOperation::Pan { delta_points } => {
                let pan = next.pan + vector(*delta_points)?;
                vector([pan.x, pan.y])?;
                next.pan = pan;
                next.fit = false;
                next.reset_camera = false;
            }
            GraphOperation::Zoom {
                factor,
                anchor_points,
            } => {
                ensure!(
                    factor.is_finite() && (0.001..=1000.).contains(factor),
                    "Graph zoom factor outside 0.001..1000"
                );
                let anchor = vector(*anchor_points)?;
                navigation::zoom_at(&mut next, anchor, *factor);
                vector([next.pan.x, next.pan.y])?;
                next.reset_camera = false;
            }
            GraphOperation::Show => {}
            GraphOperation::Hide
            | GraphOperation::OpenDefinition { .. }
            | GraphOperation::LocateSource { .. }
            | GraphOperation::Back => {
                anyhow::bail!("Use the mission workspace navigation entry point")
            }
        }
        prepare(&mut next, &model);
        *self = next;
        Ok(())
    }
}
fn resolve_node(model: &Model, snapshot_id: &str, node: &GraphNode) -> Result<usize> {
    match node {
        GraphNode::Identity(node) => {
            let key = NodeKey::new(
                match node.kind {
                    GraphKind::Trigger => Kind::Trigger,
                    GraphKind::Variable => Kind::Variable,
                },
                &node.id,
            );
            model
                .lookup
                .get(&key)
                .copied()
                .context("Unknown graph node; inspect actual nodes")
        }
        GraphNode::Index(node) => {
            ensure!(
                snapshot_id == node.snapshot_id,
                "Graph node snapshot changed; read graph nodes again"
            );
            ensure!(
                (node.index as usize) < model.nodes.len(),
                "Unknown graph node index"
            );
            Ok(node.index as usize)
        }
    }
}
fn page_bounds(page: &GraphPage, total: usize) -> Result<(usize, usize)> {
    ensure!(
        (1..=10).contains(&page.limit),
        "Graph page limit must be 1..10"
    );
    let offset = page.offset as usize;
    ensure!(offset <= total, "Graph offset outside range");
    Ok((offset, (offset + usize::from(page.limit)).min(total)))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trigger(doc: &mut MapDocument, id: &str, linked: &str, name: &str) {
        doc.set_ini(
            "Triggers",
            id,
            Some(format!("Neutral,{linked},{name},0,1,1,1,0").into_bytes()),
        )
        .unwrap();
    }
    fn request(snapshot: &Value, offset: u32, edges: bool) -> MissionGraphState {
        let page = Some(GraphPage {
            snapshot_id: snapshot["snapshot_id"].as_str().unwrap().into(),
            offset,
            limit: 10,
        });
        if edges {
            MissionGraphState {
                nodes: None,
                edges: page,
            }
        } else {
            MissionGraphState {
                nodes: page,
                edges: None,
            }
        }
    }
    #[test]
    fn graph_pages_cover_actual_gui_pages_and_keep_long_nodes_addressable() {
        let mut source = ra2_map_document::test_support::fixture();
        source.extend_from_slice(b"\r\n[Triggers]\r\n");
        for i in 0..(MAX_NODES + 11) {
            let id = format!("TR_{i:04}_{}", "a".repeat(110));
            let linked = if i == 0 {
                "<none>".into()
            } else {
                format!("TR_{:04}_{}", i - 1, "a".repeat(110))
            };
            source.extend_from_slice(
                format!(
                    "{id}=Neutral,{linked},{},0,1,1,1,0\r\n",
                    "长名称".repeat(20)
                )
                .as_bytes(),
            );
        }
        let map = vera20k_core::map::map_file::load_from_bytes(source.clone()).unwrap();
        let doc = MapDocument::new(
            ra2_map_document::document::Baseline::parse(Arc::from(source), &map).unwrap(),
        );
        let bytes = doc.snapshot().bytes().unwrap();
        let revision = doc.edit_revision();
        let mut state = GraphState::default();
        let snapshot = state.agent_snapshot(&doc);
        assert_eq!(snapshot["counts"]["all_nodes"], MAX_NODES + 11);
        assert_eq!(snapshot["gui_page"]["node_pages"], 2);
        let mut observed = BTreeSet::new();
        let mut first = None;
        for gui_page in 0..2 {
            state
                .agent_command(
                    &doc,
                    &GraphOperation::Page {
                        node_page: gui_page,
                        edge_page: 0,
                    },
                )
                .unwrap();
            let snapshot = state.agent_snapshot(&doc);
            let mut offset = 0;
            loop {
                let pages = state
                    .agent_pages(&doc, &request(&snapshot, offset, false))
                    .unwrap();
                let response =
                    json!({"state":snapshot,"graph_context_id":"x".repeat(64),"pages":pages});
                assert!(serde_json::to_vec(&response).unwrap().len() < 7168);
                let page = &pages["nodes_page"];
                let items = page["items"].as_array().unwrap();
                assert!(!items.is_empty());
                for item in items {
                    assert!(observed.insert(item["index"].as_u64().unwrap()));
                    assert_eq!(item["id"]["truncated"], true);
                    if first.is_none() {
                        first = Some(item["node"].clone());
                    }
                }
                match page["next_offset"].as_u64() {
                    Some(next) => {
                        assert!(next > offset as u64);
                        offset = next as u32
                    }
                    None => break,
                }
            }
        }
        assert_eq!(observed.len(), MAX_NODES + 11);
        let before = state.agent_snapshot(&doc);
        let stale: GraphNode = serde_json::from_value(first.unwrap()).unwrap();
        assert!(
            state
                .agent_command(&doc, &GraphOperation::Focus { node: Some(stale) })
                .is_err()
        );
        assert_eq!(state.agent_snapshot(&doc), before);
        let page = state
            .agent_pages(&doc, &request(&before, 0, false))
            .unwrap();
        let node: GraphNode =
            serde_json::from_value(page["nodes_page"]["items"][0]["node"].clone()).unwrap();
        state
            .agent_command(&doc, &GraphOperation::Focus { node: Some(node) })
            .unwrap();
        assert!(!state.agent_snapshot(&doc)["focus_index"].is_null());
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
        assert_eq!(doc.edit_revision(), revision);
    }
    #[test]
    fn graph_edge_byte_pages_never_drop_items_or_source_rows() {
        let mut doc = ra2_map_document::test_support::document();
        for i in 0..12 {
            trigger(
                &mut doc,
                &format!("T{i:02}"),
                "<none>",
                &"中文名称".repeat(32),
            );
        }
        let actions = mission::encode_list(
            &(0..12)
                .map(|i| mission::action(22, &format!("T{i:02}")))
                .collect::<Vec<_>>(),
        );
        for i in 0..12 {
            doc.set_ini(
                "Actions",
                &format!("T{i:02}"),
                Some(actions.as_bytes().to_vec()),
            )
            .unwrap();
        }
        let mut state = GraphState::default();
        let snapshot = state.agent_snapshot(&doc);
        let mut offset = 0;
        let mut seen = BTreeSet::new();
        let mut pages_count = 0;
        loop {
            let pages = state
                .agent_pages(&doc, &request(&snapshot, offset, true))
                .unwrap();
            assert!(
                serde_json::to_vec(&json!({"state":snapshot,"pages":pages}))
                    .unwrap()
                    .len()
                    < 7168
            );
            let page = &pages["edges_page"];
            pages_count += 1;
            for item in page["items"].as_array().unwrap() {
                assert!(seen.insert(item["index"].as_u64().unwrap()));
                assert!(item["source"]["node"]["index"].is_number());
                assert!(item["source"]["row"].is_number());
            }
            match page["next_offset"].as_u64() {
                Some(next) => {
                    assert!(next > offset as u64);
                    offset = next as u32
                }
                None => break,
            }
        }
        assert_eq!(seen.len(), 144);
        assert!(pages_count > 15);
        let both = MissionGraphState {
            nodes: request(&snapshot, 0, false).nodes,
            edges: request(&snapshot, 0, true).edges,
        };
        let pages = state.agent_pages(&doc, &both).unwrap();
        assert!(
            serde_json::to_vec(&json!({"state":snapshot,"pages":pages}))
                .unwrap()
                .len()
                < 7168
        );
        assert!(pages["edges_page"]["next_offset"].is_number());
    }
    #[test]
    fn graph_gui_edge_pages_keep_camera_and_cover_every_reference() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "TARGET", "<none>", "Target");
        let rows = (0..6)
            .map(|_| mission::action(22, "TARGET"))
            .collect::<Vec<_>>();
        for index in 0..90 {
            let id = format!("SOURCE{index:03}");
            trigger(&mut doc, &id, "<none>", "Source");
            doc.set_ini(
                "Actions",
                &id,
                Some(mission::encode_list(&rows).into_bytes()),
            )
            .unwrap();
        }
        let mut state = GraphState::default();
        let initial = state.agent_snapshot(&doc);
        assert_eq!(initial["counts"]["all_edges"], 540);
        assert_eq!(initial["gui_page"]["edge_pages"], 2);
        state
            .agent_command(
                &doc,
                &GraphOperation::CameraSet {
                    zoom: 0.25,
                    pan_points: [17., 29.],
                },
            )
            .unwrap();
        let mut seen = BTreeSet::new();
        for page in 0..2 {
            state
                .agent_command(
                    &doc,
                    &GraphOperation::Page {
                        node_page: 0,
                        edge_page: page,
                    },
                )
                .unwrap();
            let snapshot = state.agent_snapshot(&doc);
            assert_eq!(snapshot["camera"]["zoom"], 0.25);
            assert_eq!(snapshot["camera"]["pan_points"], json!([17., 29.]));
            let mut offset = 0;
            loop {
                let response = state
                    .agent_pages(&doc, &request(&snapshot, offset, true))
                    .unwrap();
                for item in response["edges_page"]["items"].as_array().unwrap() {
                    assert!(seen.insert(item["index"].as_u64().unwrap()));
                }
                match response["edges_page"]["next_offset"].as_u64() {
                    Some(next) => {
                        assert!(next > offset as u64);
                        offset = next as u32
                    }
                    None => break,
                }
            }
        }
        assert_eq!(seen.len(), 540);
    }
    #[test]
    fn graph_target_missing_definition_and_stale_or_invalid_edge_never_change_view() {
        use ra2_map_mcp::contracts::{GraphIdentity, GraphIndex};
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "SOURCE", "MISSING", "Source");
        let mut state = GraphState::default();
        let snapshot = state.agent_snapshot(&doc);
        for operation in [
            GraphOperation::OpenDefinition {
                node: GraphNode::Identity(GraphIdentity {
                    kind: GraphKind::Trigger,
                    id: "MISSING".into(),
                }),
            },
            GraphOperation::LocateSource {
                edge: GraphIndex {
                    snapshot_id: snapshot["snapshot_id"].as_str().unwrap().into(),
                    index: 100,
                },
            },
            GraphOperation::LocateSource {
                edge: GraphIndex {
                    snapshot_id: "old".into(),
                    index: 0,
                },
            },
        ] {
            assert!(state.agent_target(&doc, &operation).is_err());
            assert_eq!(state.agent_snapshot(&doc), snapshot);
        }
        let target = state
            .agent_target(
                &doc,
                &GraphOperation::LocateSource {
                    edge: GraphIndex {
                        snapshot_id: snapshot["snapshot_id"].as_str().unwrap().into(),
                        index: 0,
                    },
                },
            )
            .unwrap();
        assert_eq!(target.id, "SOURCE");
        assert_eq!(target.event, None);
    }
    #[test]
    fn graph_commands_validate_atomically_and_share_camera_anchor_semantics() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "T0", "T1", "First");
        trigger(&mut doc, "T1", "<none>", "Second");
        let mut state = GraphState::default();
        let snapshot = state.agent_snapshot(&doc);
        let bytes = doc.snapshot().bytes().unwrap();
        for operation in [
            GraphOperation::Pan {
                delta_points: [f32::NAN, 0.],
            },
            GraphOperation::CameraSet {
                zoom: 3.,
                pan_points: [0., 0.],
            },
            GraphOperation::Page {
                node_page: 99,
                edge_page: 0,
            },
            GraphOperation::Search {
                query: "x".repeat(1025),
            },
        ] {
            assert!(state.agent_command(&doc, &operation).is_err());
            assert_eq!(state.agent_snapshot(&doc), snapshot);
        }
        state
            .agent_command(
                &doc,
                &GraphOperation::CameraSet {
                    zoom: 0.5,
                    pan_points: [20., 30.],
                },
            )
            .unwrap();
        let anchor = egui::vec2(180., 120.);
        let world = (anchor - state.pan) / state.zoom;
        state
            .agent_command(
                &doc,
                &GraphOperation::Zoom {
                    factor: 2.,
                    anchor_points: [180., 120.],
                },
            )
            .unwrap();
        assert!(((anchor - state.pan) / state.zoom - world).length() < 0.001);
        state
            .agent_command(
                &doc,
                &GraphOperation::Search {
                    query: "nothing".into(),
                },
            )
            .unwrap();
        assert!(
            state
                .agent_pages(&doc, &request(&snapshot, 0, false))
                .is_err()
        );
        state.agent_command(&doc, &GraphOperation::Reset).unwrap();
        let restored = state.agent_snapshot(&doc);
        assert_eq!(restored["snapshot_id"], snapshot["snapshot_id"]);
        assert_eq!(restored["camera"]["fit"], true);
        assert_eq!(restored["camera"]["reset_pending"], true);
        assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    }
}
