//! Read-only references: arrows do not imply execution order or boolean logic.
use super::*;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

mod agent;
mod auto_layout;
#[cfg(test)]
mod layout_tests;
mod navigation;

// Bound widget work and the induced simple graph (at most 256 squared pairs).
const MAX_NODES: usize = 256;
const MAX_EDGES: usize = 512;
const MIN_ZOOM: f32 = 0.001;
const MAX_ZOOM: f32 = 2.0;

#[derive(Clone)]
pub(super) struct GraphState {
    pub query: String,
    focus: Option<NodeKey>,
    selected: Option<NodeKey>,
    last_node_click: Option<(NodeKey, f64)>,
    pub zoom: f32,
    direction: Direction,
    cache: Option<(u64, u64, Arc<Model>)>,
    node_page: usize,
    edge_page: usize,
    prepared: Option<(ViewRequest, Arc<PreparedView>)>,
    fit: bool,
    reset_camera: bool,
    pan: egui::Vec2,
    #[cfg(test)]
    pub(super) viewport: egui::Rect,
}
impl Default for GraphState {
    fn default() -> Self {
        Self {
            query: String::new(),
            focus: None,
            selected: None,
            last_node_click: None,
            zoom: 1.0,
            direction: Direction::Both,
            cache: None,
            node_page: 0,
            edge_page: 0,
            prepared: None,
            fit: true,
            reset_camera: true,
            pan: egui::Vec2::ZERO,
            #[cfg(test)]
            viewport: egui::Rect::NOTHING,
        }
    }
}
/// Rows are zero-based, matching decode_list. Definitions/headers have no row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct GraphTarget {
    pub kind: Kind,
    pub id: String,
    pub event: Option<bool>,
    pub row: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct NodeKey(Kind, String);
impl NodeKey {
    fn new(kind: Kind, id: &str) -> Self {
        Self(
            kind,
            if kind == Kind::Trigger {
                id.trim().to_ascii_lowercase()
            } else {
                id.trim().to_owned()
            },
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Upstream,
    Downstream,
    Both,
}
struct Node {
    key: NodeKey,
    id: String,
    name: String,
    defined: bool,
    color: Option<mission::markers::MarkerColor>,
    tags: Vec<String>,
}
impl Node {
    fn target(&self) -> GraphTarget {
        GraphTarget {
            kind: self.key.0,
            id: self.id.clone(),
            event: None,
            row: None,
        }
    }
    fn label(&self) -> String {
        format!(
            "{} · {} [{}]",
            crate::i18n::text(self.key.0.label()),
            self.name,
            self.id
        )
    }
    fn color_label(&self) -> Option<String> {
        self.color.map(|color| {
            tr!(
                triggers.current_color_color,
                color = crate::i18n::text(super::markers::color_label(color))
            )
        })
    }
    fn status_text(&self) -> String {
        // Status comes first: a marker must never hide a missing definition.
        let mut parts = Vec::new();
        if !self.defined {
            parts.push(tr!(triggers.undefined).to_owned());
        }
        if !self.tags.is_empty() {
            parts.push(tr!(triggers.tags_tags, tags = self.tags.join(", ")));
        }
        if let Some(color) = self.color_label() {
            parts.push(color);
        }
        parts.join(" · ")
    }
    fn hover_text(&self) -> String {
        format!(
            "{}\n{}\n{}",
            self.label(),
            tr!(triggers.click_select_highlight_connections_double),
            self.status_text()
        )
    }
    fn matches(&self, query: &str) -> bool {
        self.id.to_lowercase().contains(query) || self.name.to_lowercase().contains(query)
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Relation {
    Direct,
    ViaTag(String),
    Linked,
    Read,
    Write,
}
impl Relation {
    fn label(&self) -> String {
        match self {
            Self::Direct => tr!(triggers.direct_reference).into(),
            Self::ViaTag(tag) => format!("{}: {tag}", tr!(triggers.reference_via_tag)),
            Self::Linked => "Triggers.Linked".into(),
            Self::Read => tr!(triggers.read_variable).into(),
            Self::Write => tr!(triggers.write_variable).into(),
        }
    }
}
struct Edge {
    from: usize,
    to: usize,
    relation: Relation,
    source: GraphTarget,
    opcode: Option<i32>,
}
impl Edge {
    fn source_label(&self) -> String {
        match (self.source.event, self.source.row) {
            (Some(event), Some(row)) => {
                let name = self
                    .opcode
                    .and_then(|id| mission::schema::opcode(event, id));
                format!(
                    "{} / {} #{} · {}",
                    self.source.id,
                    if event { "Events" } else { "Actions" },
                    row + 1,
                    name.map_or_else(
                        || self.opcode.map_or_else(String::new, |id| id.to_string()),
                        |spec| format!("{} {}", spec.id, crate::i18n::text(spec.name))
                    )
                )
            }
            _ => format!("{} / Triggers.Linked", self.source.id),
        }
    }
}
#[derive(Default)]
struct Model {
    nodes: Vec<Node>,
    lookup: BTreeMap<NodeKey, usize>,
    edges: Vec<Edge>,
    incoming: Vec<Vec<usize>>,
    outgoing: Vec<Vec<usize>>,
    invalid_lists: usize,
    unresolved_tags: usize,
}
fn present(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty()
        && id != "-1"
        && !id.eq_ignore_ascii_case("none")
        && !id.eq_ignore_ascii_case("<none>")
}
impl Model {
    fn node(&mut self, kind: Kind, id: &str, name: Option<String>) -> usize {
        let key = NodeKey::new(kind, id);
        if let Some(&index) = self.lookup.get(&key) {
            return index;
        }
        let index = self.nodes.len();
        self.lookup.insert(key.clone(), index);
        self.nodes.push(Node {
            key,
            id: id.trim().into(),
            defined: name.is_some(),
            color: None,
            name: name
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| id.trim().into()),
            tags: Vec::new(),
        });
        index
    }
    fn build(doc: &MapDocument) -> Self {
        let mut model = Self::default();
        for kind in [Kind::Trigger, Kind::Variable] {
            for id in mission::ids(doc, kind) {
                let raw = doc.ini_text(kind.registry(), &id);
                let name = raw
                    .split(',')
                    .nth(if kind == Kind::Trigger { 2 } else { 0 })
                    .unwrap_or(&id)
                    .trim()
                    .to_owned();
                let index = model.node(kind, &id, Some(name));
                if kind == Kind::Trigger {
                    model.nodes[index].color = mission::markers::color(doc, &id);
                }
            }
        }
        // Reuse structural references. Tags are projected onto trigger nodes,
        // retaining the intermediate Tag ID on edges and target-node labels.
        let references = mission::references(doc);
        let mut tags = BTreeMap::new();
        for reference in &references {
            if reference.from.0 == Kind::Tag && reference.to.0 == Kind::Trigger {
                let target = model.node(Kind::Trigger, &reference.to.1, None);
                model.nodes[target].tags.push(reference.from.1.clone());
                tags.insert(
                    reference.from.1.to_ascii_lowercase(),
                    reference.to.1.clone(),
                );
            }
        }
        for reference in references {
            if reference.from.0 == Kind::Trigger
                && reference.to.0 == Kind::Trigger
                && reference.field == "Linked"
            {
                let from = model.node(Kind::Trigger, &reference.from.1, None);
                let to = model.node(Kind::Trigger, &reference.to.1, None);
                model.edges.push(Edge {
                    from,
                    to,
                    relation: Relation::Linked,
                    source: model.nodes[from].target(),
                    opcode: None,
                });
            }
        }
        // Reference lacks row metadata. Decode lists separately so a damaged
        // Events list does not suppress valid Actions (or vice versa).
        for id in mission::ids(doc, Kind::Trigger) {
            let trigger = model.node(Kind::Trigger, &id, None);
            for (section, event) in [("Events", true), ("Actions", false)] {
                let Ok(rows) = mission::decode_list(&doc.ini_text(section, &id), event) else {
                    model.invalid_lists += 1;
                    continue;
                };
                for (row_index, row) in rows.iter().enumerate() {
                    let opcode = row[0].parse::<i32>().ok();
                    let mut targets = BTreeSet::new();
                    // Same typed action references as mission::references,
                    // including unlisted opcodes. Do not guess short ordinals.
                    if !event && row[2].len() >= 3 {
                        match row[1].as_str() {
                            "2" => {
                                targets.insert((Kind::Trigger, row[2].clone()));
                            }
                            "3" => {
                                targets.insert((Kind::Tag, row[2].clone()));
                            }
                            _ => {}
                        }
                    }
                    if let Some(spec) = opcode.and_then(|id| mission::schema::opcode(event, id)) {
                        for parameter in spec.parameters {
                            let mission::schema::ParameterKind::Reference(kind) = parameter.kind
                            else {
                                continue;
                            };
                            // A mismatched encoded parameter type does not gain
                            // semantics merely because an opcode has a schema.
                            if row[1].parse::<i32>().ok() != Some(spec.parameter_type) {
                                continue;
                            }
                            if let Some(value) = row.get(parameter.index) {
                                let trigger_reference =
                                    matches!(kind, Kind::Trigger | Kind::Tag) && value.len() >= 3;
                                let variable_reference = kind == Kind::Variable
                                    && matches!(
                                        (event, opcode),
                                        (true, Some(36 | 37)) | (false, Some(56 | 57))
                                    );
                                if trigger_reference || variable_reference {
                                    targets.insert((kind, value.clone()));
                                }
                            }
                        }
                    }
                    for (kind, value) in targets {
                        if !present(&value) {
                            continue;
                        }
                        let (target_kind, target_id, relation) = match kind {
                            Kind::Tag => {
                                let Some(target) = tags.get(&value.to_ascii_lowercase()) else {
                                    model.unresolved_tags += 1;
                                    continue;
                                };
                                (
                                    Kind::Trigger,
                                    target.as_str(),
                                    Relation::ViaTag(value.clone()),
                                )
                            }
                            Kind::Trigger => (kind, value.as_str(), Relation::Direct),
                            Kind::Variable => (
                                kind,
                                value.as_str(),
                                if event {
                                    Relation::Read
                                } else {
                                    Relation::Write
                                },
                            ),
                            _ => continue,
                        };
                        let target = model.node(target_kind, target_id, None);
                        let (from, to) = if relation == Relation::Read {
                            (target, trigger)
                        } else {
                            (trigger, target)
                        };
                        model.edges.push(Edge {
                            from,
                            to,
                            relation,
                            opcode,
                            source: GraphTarget {
                                kind: Kind::Trigger,
                                id: id.clone(),
                                event: Some(event),
                                row: Some(row_index),
                            },
                        });
                    }
                }
            }
        }
        model.incoming.resize_with(model.nodes.len(), Vec::new);
        model.outgoing.resize_with(model.nodes.len(), Vec::new);
        for (index, edge) in model.edges.iter().enumerate() {
            model.incoming[edge.to].push(index);
            model.outgoing[edge.from].push(index);
        }
        model
    }
    /// Visited-on-enqueue handles self references, cycles and diamonds once.
    fn reachable(&self, root: usize, direction: Direction) -> Vec<usize> {
        // Both means the union of upstream and downstream paths. Walking an
        // undirected component would also pull in siblings via a shared target.
        if direction == Direction::Both {
            let mut result = self.reachable(root, Direction::Upstream);
            let mut seen: BTreeSet<_> = result.iter().copied().collect();
            for node in self.reachable(root, Direction::Downstream) {
                if seen.insert(node) {
                    result.push(node);
                }
            }
            return result;
        }
        let mut seen = vec![false; self.nodes.len()];
        seen[root] = true;
        let mut queue = VecDeque::from([root]);
        let mut result = Vec::new();
        while let Some(node) = queue.pop_front() {
            result.push(node);
            let adjacent = self.outgoing[node]
                .iter()
                .filter(|_| direction != Direction::Upstream)
                .map(|&e| self.edges[e].to)
                .chain(
                    self.incoming[node]
                        .iter()
                        .filter(|_| direction != Direction::Downstream)
                        .map(|&e| self.edges[e].from),
                );
            for next in adjacent {
                if !seen[next] {
                    seen[next] = true;
                    queue.push_back(next);
                }
            }
        }
        result
    }
    #[cfg(test)]
    fn view(&self, focus: Option<&NodeKey>, query: &str, direction: Direction) -> View {
        self.paged_view(focus, query, direction, 0, 0)
    }
    fn paged_view(
        &self,
        focus: Option<&NodeKey>,
        query: &str,
        direction: Direction,
        node_page: usize,
        edge_page: usize,
    ) -> View {
        let scope = focus.and_then(|key| self.lookup.get(key)).map_or_else(
            || (0..self.nodes.len()).collect(),
            |&root| self.reachable(root, direction),
        );
        let query = query.trim().to_lowercase();
        let matches: Vec<_> = scope
            .iter()
            .copied()
            .filter(|&i| self.nodes[i].matches(&query))
            .collect();
        let mut candidates = matches.clone();
        candidates.sort_by_key(|&i| &self.nodes[i].key);
        // Keep the focus on the first page even for a large cycle.
        if query.is_empty()
            && let Some(root) = focus.and_then(|key| self.lookup.get(key))
        {
            candidates.retain(|i| i != root);
            candidates.insert(0, *root);
        }
        if !query.is_empty() {
            let allowed: BTreeSet<_> = scope.into_iter().collect();
            let mut seen: BTreeSet<_> = matches.iter().copied().collect();
            // One hop of context, never recursive expansion of search results.
            let context_start = candidates.len();
            for &node in &matches {
                for &edge in self.incoming[node].iter().chain(&self.outgoing[node]) {
                    for next in [self.edges[edge].from, self.edges[edge].to] {
                        if allowed.contains(&next) && seen.insert(next) {
                            candidates.push(next);
                        }
                    }
                }
            }
            candidates[context_start..].sort_by_key(|&i| &self.nodes[i].key);
        }
        let candidate_count = candidates.len();
        let node_pages = candidate_count.div_ceil(MAX_NODES).max(1);
        let node_page = node_page.min(node_pages - 1);
        let candidates: Vec<_> = candidates
            .into_iter()
            .skip(node_page * MAX_NODES)
            .take(MAX_NODES)
            .collect();
        let visible: BTreeSet<_> = candidates.iter().copied().collect();
        let mut all_edges = Vec::new();
        let mut layout_edges = BTreeSet::new();
        let mut boundary_edges = 0;
        for (index, edge) in self.edges.iter().enumerate() {
            let from = visible.contains(&edge.from);
            let to = visible.contains(&edge.to);
            if from || to {
                all_edges.push(index);
            }
            if from && to {
                layout_edges.insert((edge.from, edge.to));
            } else if from || to {
                boundary_edges += 1;
            }
        }
        let edge_count = all_edges.len();
        let edge_pages = edge_count.div_ceil(MAX_EDGES).max(1);
        let edge_page = edge_page.min(edge_pages - 1);
        let edges = all_edges
            .into_iter()
            .skip(edge_page * MAX_EDGES)
            .take(MAX_EDGES)
            .collect();
        View {
            nodes: candidates,
            edges,
            matches: matches.len(),
            candidate_count,
            edge_count,
            layout_edges: layout_edges.into_iter().collect(),
            node_page,
            node_pages,
            edge_page,
            edge_pages,
            boundary_edges,
        }
    }
}
struct View {
    nodes: Vec<usize>,
    edges: Vec<usize>,
    matches: usize,
    candidate_count: usize,
    edge_count: usize,
    layout_edges: Vec<(usize, usize)>,
    node_page: usize,
    node_pages: usize,
    edge_page: usize,
    edge_pages: usize,
    boundary_edges: usize,
}
#[derive(Clone, PartialEq, Eq)]
struct ViewRequest {
    focus: Option<NodeKey>,
    query: String,
    direction: Direction,
    node_page: usize,
    edge_page: usize,
}
struct PreparedView {
    view: View,
    cells: BTreeMap<usize, (usize, usize)>,
}
fn prepare(state: &mut GraphState, model: &Model) -> Arc<PreparedView> {
    let mut request = ViewRequest {
        focus: state.focus.clone(),
        query: state.query.clone(),
        direction: state.direction,
        node_page: state.node_page,
        edge_page: state.edge_page,
    };
    if let Some((previous, cached)) = &state.prepared {
        if *previous == request {
            return Arc::clone(cached);
        }
        if previous.focus != request.focus
            || previous.query != request.query
            || previous.direction != request.direction
        {
            request.node_page = 0;
            request.edge_page = 0;
        } else if previous.node_page != request.node_page {
            request.edge_page = 0;
        }
    }
    let view = model.paged_view(
        request.focus.as_ref(),
        &request.query,
        request.direction,
        request.node_page,
        request.edge_page,
    );
    state.node_page = view.node_page;
    state.edge_page = view.edge_page;
    request.node_page = view.node_page;
    request.edge_page = view.edge_page;
    let edge_page_only = state.prepared.as_ref().is_some_and(|(old, _)| {
        old.focus == request.focus
            && old.query == request.query
            && old.direction == request.direction
            && old.node_page == request.node_page
    });
    let cells = if edge_page_only {
        state.prepared.as_ref().unwrap().1.cells.clone()
    } else {
        layout(model, &view)
    };
    let prepared = Arc::new(PreparedView { cells, view });
    state.prepared = Some((request, Arc::clone(&prepared)));
    if !edge_page_only {
        state.last_node_click = None;
        state.fit = true;
        state.reset_camera = true;
    }
    prepared
}
fn button(ui: &mut egui::Ui, label: impl Into<egui::WidgetText>) -> egui::Response {
    ui.add(egui::Button::new(label).min_size(egui::vec2(32.0, 32.0)))
}

/// Reads the document without opening transactions or deferring any edits.
pub(super) fn show(
    ui: &mut egui::Ui,
    doc: &MapDocument,
    state: &mut GraphState,
) -> Option<GraphTarget> {
    let model = synchronize(doc, state);
    show_model(ui, state, model)
}
fn synchronize(doc: &MapDocument, state: &mut GraphState) -> Arc<Model> {
    if state
        .cache
        .as_ref()
        .is_none_or(|(id, revision, _)| *id != doc.id || *revision != doc.edit_revision())
    {
        if state.cache.as_ref().is_some_and(|(id, _, _)| *id != doc.id) {
            state.focus = None;
            state.selected = None;
        }
        state.prepared = None;
        state.last_node_click = None;
        state.node_page = 0;
        state.edge_page = 0;
        // edit_revision also covers pending edits and cancelled/undone transactions.
        state.cache = Some((doc.id, doc.edit_revision(), Arc::new(Model::build(doc))));
    }
    let model = Arc::clone(&state.cache.as_ref().unwrap().2);
    if state
        .focus
        .as_ref()
        .is_some_and(|key| !model.lookup.contains_key(key))
    {
        state.focus = None;
    }
    if state
        .selected
        .as_ref()
        .is_some_and(|key| !model.lookup.contains_key(key))
    {
        state.selected = None;
    }
    model
}
fn show_model(ui: &mut egui::Ui, state: &mut GraphState, model: Arc<Model>) -> Option<GraphTarget> {
    let mut target = None;
    let previous_filter = (state.query.clone(), state.focus.clone(), state.direction);
    ui.push_id("mission-reference-graph", |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        ui.spacing_mut().interact_size = ui.spacing().interact_size.max(egui::vec2(32.0, 32.0));
        ui.label(tr!(triggers.read_references_arrows_do_not_indicate));
        let width = ui.available_width();
        let compact = width < 600.0 || ui.available_height() < 400.0;
        ui.add(
            egui::TextEdit::singleline(&mut state.query)
                .hint_text(tr!(triggers.search_name_id))
                .desired_width(width),
        )
        .accessible_name(tr!(triggers.search_reference_nodes));
        ui.horizontal_wrapped(|ui| {
            if button(ui, tr!(triggers.restore_full_graph)).clicked() {
                state.reset_view();
            }
            if !compact {
                direction_controls(ui, state);
            }
            if button(ui, tr!(triggers.auto_layout)).clicked() {
                state.auto_layout();
            }
            if button(ui, tr!(common.fit_view)).clicked() {
                state.fit_view();
            }
            if !compact && button(ui, tr!(triggers.actual_size)).clicked() {
                state.one_to_one();
            }
            if compact {
                ui.menu_button(tr!(triggers.graph_options), |ui| {
                    crate::mission_ui::picker_spacing(ui);
                    if button(ui, tr!(triggers.actual_size)).clicked() {
                        state.one_to_one();
                        ui.close();
                    }
                    direction_controls(ui, state);
                    zoom_control(ui, state);
                });
            } else {
                zoom_control(ui, state);
            }
        });
        if let Some(&index) = state.focus.as_ref().and_then(|key| model.lookup.get(key)) {
            ui.label(format!(
                "{}: {}",
                tr!(triggers.current_focus),
                model.nodes[index].label()
            ));
        }
        if previous_filter != (state.query.clone(), state.focus.clone(), state.direction) {
            state.node_page = 0;
            state.edge_page = 0;
        }
        let prepared = prepare(state, &model);
        let view = &prepared.view;
        if !compact || view.node_pages > 1 || view.edge_pages > 1 {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(
                        view.node_page > 0,
                        egui::Button::new(tr!(triggers.previous_node_page))
                            .min_size(egui::vec2(32.0, 32.0)),
                    )
                    .clicked()
                {
                    state.node_page -= 1;
                }
                ui.label(tr!(
                    triggers.node_page_page_pages,
                    page = view.node_page + 1,
                    pages = view.node_pages
                ));
                if ui
                    .add_enabled(
                        view.node_page + 1 < view.node_pages,
                        egui::Button::new(tr!(triggers.next_node_page))
                            .min_size(egui::vec2(32.0, 32.0)),
                    )
                    .clicked()
                {
                    state.node_page += 1;
                }
                if ui
                    .add_enabled(
                        view.edge_page > 0,
                        egui::Button::new(tr!(triggers.previous_edge_page))
                            .min_size(egui::vec2(32.0, 32.0)),
                    )
                    .clicked()
                {
                    state.edge_page -= 1;
                }
                ui.label(tr!(
                    triggers.edge_page_page_pages,
                    page = view.edge_page + 1,
                    pages = view.edge_pages
                ));
                if ui
                    .add_enabled(
                        view.edge_page + 1 < view.edge_pages,
                        egui::Button::new(tr!(triggers.next_edge_page))
                            .min_size(egui::vec2(32.0, 32.0)),
                    )
                    .clicked()
                {
                    state.edge_page += 1;
                }
            });
        }
        ui.label(tr!(
            triggers.nodes_shown_shown_candidates_total_total,
            shown = view.nodes.len(),
            candidates = view.candidate_count,
            total = model.nodes.len(),
            edges = view.edges.len(),
            available = view.edge_count,
            all_edges = model.edges.len(),
            matches = view.matches
        ));
        if view.candidate_count > view.nodes.len() || view.edge_count > view.edges.len() {
            ui.weak(tr!(triggers.view_paginated_change_pages_search_focus));
        }
        if view.boundary_edges > 0 {
            ui.weak(tr!(
                triggers.references_across_node_pages_count_locate,
                count = view.boundary_edges
            ));
        }
        if model.invalid_lists > 0 || model.unresolved_tags > 0 {
            ui.weak(tr!(
                triggers.unparseable_instruction_lists_lists,
                lists = model.invalid_lists,
                tags = model.unresolved_tags
            ));
        }
        let height = ui.available_height().clamp(0.0, 760.0);
        egui::ScrollArea::vertical()
            .id_salt("graph-content")
            .max_height(height)
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                if view.nodes.is_empty() {
                    ui.weak(tr!(triggers.no_matching_nodes));
                    return;
                }
                egui::CollapsingHeader::new(tr!(triggers.graph_view))
                    .id_salt("trigger-graph-view")
                    .default_open(true)
                    .show(ui, |ui| {
                        draw(ui, &model, view, &prepared.cells, state, &mut target);
                    })
                    .header_response
                    .on_hover_text(tr!(triggers.scroll_zoom_around_pointer_right_middle));
                egui::CollapsingHeader::new(tr!(triggers.node_navigation))
                    .id_salt("trigger-graph-nodes")
                    .default_open(true)
                    .show(ui, |ui| {
                        for &index in &view.nodes {
                            let node = &model.nodes[index];
                            ui.push_id(("node", index), |ui| {
                                ui.horizontal_wrapped(|ui| {
                                    if button(ui, tr!(triggers.open_definition))
                                        .accessible_name(format!(
                                            "{}: {}",
                                            tr!(triggers.open_definition),
                                            node.label()
                                        ))
                                        .clicked()
                                    {
                                        target = Some(node.target());
                                    }
                                    if button(ui, tr!(triggers.focus_node))
                                        .accessible_name(format!(
                                            "{}: {}",
                                            tr!(triggers.focus_node),
                                            node.label()
                                        ))
                                        .clicked()
                                    {
                                        focus(state, node);
                                    }
                                    ui.label(node.label());
                                    if !node.defined {
                                        ui.weak(tr!(triggers.undefined));
                                    }
                                    if let Some(color) = node.color_label() {
                                        ui.weak(color);
                                    }
                                });
                                if !node.tags.is_empty() {
                                    ui.weak(tr!(
                                        triggers.tags_pointing_id_tags,
                                        id = node.id,
                                        tags = node.tags.join(", ")
                                    ));
                                }
                            });
                        }
                    });
                egui::CollapsingHeader::new(tr!(triggers.edges_sources))
                    .id_salt("trigger-graph-edges")
                    .default_open(true)
                    .show(ui, |ui| {
                        for &index in &view.edges {
                            let edge = &model.edges[index];
                            ui.push_id(("edge", index), |ui| {
                                ui.group(|ui| {
                                    ui.label(format!(
                                        "{} · {} → {} · {}",
                                        index + 1,
                                        model.nodes[edge.from].label(),
                                        model.nodes[edge.to].label(),
                                        edge.relation.label()
                                    ));
                                    ui.horizontal_wrapped(|ui| {
                                        if button(ui, tr!(triggers.go_source))
                                            .accessible_name(format!(
                                                "{}: {} · {} → {} · {}",
                                                tr!(triggers.go_source),
                                                edge.source_label(),
                                                model.nodes[edge.from].id,
                                                model.nodes[edge.to].id,
                                                edge.relation.label()
                                            ))
                                            .clicked()
                                        {
                                            target = Some(edge.source.clone());
                                        }
                                        ui.label(edge.source_label());
                                        if let Some(row) = edge.source.row {
                                            ui.weak(tr!(triggers.row_index_row, row = row));
                                        }
                                    });
                                    ui.horizontal_wrapped(|ui| {
                                        for (side, node_index) in
                                            [edge.from, edge.to].into_iter().enumerate()
                                        {
                                            let node = &model.nodes[node_index];
                                            ui.push_id(side, |ui| {
                                                if button(
                                                    ui,
                                                    format!(
                                                        "{}: {}",
                                                        tr!(triggers.focus_node),
                                                        node.id
                                                    ),
                                                )
                                                .clicked()
                                                {
                                                    focus(state, node);
                                                }
                                            });
                                        }
                                    });
                                });
                            });
                        }
                    });
            });
    });
    target
}
fn direction_controls(ui: &mut egui::Ui, state: &mut GraphState) {
    ui.add_enabled_ui(state.focus.is_some(), |ui| {
        for (direction, label) in [
            (Direction::Upstream, tr!(triggers.upstream)),
            (Direction::Downstream, tr!(triggers.downstream)),
            (Direction::Both, tr!(triggers.upstream_downstream)),
        ] {
            if ui
                .add(
                    egui::Button::new(label)
                        .selected(state.direction == direction)
                        .min_size(egui::vec2(32.0, 32.0)),
                )
                .clicked()
            {
                state.direction = direction;
            }
        }
    });
}
fn zoom_control(ui: &mut egui::Ui, state: &mut GraphState) {
    let mut percent = state.zoom * 100.0;
    if ui
        .add(
            egui::Slider::new(&mut percent, MIN_ZOOM * 100.0..=MAX_ZOOM * 100.0)
                .logarithmic(true)
                .suffix("%")
                // Format only: max_decimals would quantize the camera each frame.
                .custom_formatter(|value, _| {
                    format!("{value:.1}")
                        .trim_end_matches('0')
                        .trim_end_matches('.')
                        .to_owned()
                })
                .text(tr!(triggers.zoom)),
        )
        .changed()
    {
        state.zoom = percent / 100.0;
        state.fit = false;
    }
}

fn focus(state: &mut GraphState, node: &Node) {
    state.focus = Some(node.key.clone());
    state.selected = Some(node.key.clone());
    state.query.clear();
    state.node_page = 0;
    state.edge_page = 0;
    state.fit = true;
    state.reset_camera = true;
}
/// All induced pairs participate, independent of the current edge page.
fn layout(model: &Model, view: &View) -> BTreeMap<usize, (usize, usize)> {
    let mut nodes = view.nodes.clone();
    nodes.sort_by_key(|&i| &model.nodes[i].key);
    auto_layout::layout(&nodes, &view.layout_edges)
}
fn layout_size(cells: &BTreeMap<usize, (usize, usize)>) -> egui::Vec2 {
    egui::vec2(
        cells.values().map(|&(x, _)| x + 1).max().unwrap_or(1) as f32 * 300.0 + 64.0,
        cells.values().map(|&(_, y)| y + 1).max().unwrap_or(1) as f32 * 120.0 + 64.0,
    )
}
fn fit_zoom(size: egui::Vec2, viewport: egui::Vec2) -> f32 {
    ((viewport.x - 20.0).max(1.0) / size.x)
        .min((viewport.y - 20.0).max(1.0) / size.y)
        .clamp(MIN_ZOOM, 1.5)
}

/// Inset far enough to leave both the selection outline and status text intact.
fn marker_strip(rect: egui::Rect, zoom: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        rect.min + egui::vec2(4.0, 8.0) * zoom,
        egui::pos2(rect.left() + 8.0 * zoom, rect.bottom() - 8.0 * zoom),
    )
}

fn draw(
    ui: &mut egui::Ui,
    model: &Model,
    view: &View,
    cells: &BTreeMap<usize, (usize, usize)>,
    state: &mut GraphState,
    target: &mut Option<GraphTarget>,
) {
    let (viewport, origin, zoom) = navigation::canvas(ui, state, layout_size(cells));
    let node_size = egui::vec2(210.0, 78.0) * zoom;
    let pitch = egui::vec2(300.0, 120.0) * zoom;
    let painter = ui.painter_at(viewport);
    let selected_index = state
        .selected
        .as_ref()
        .and_then(|key| model.lookup.get(key))
        .copied()
        .filter(|index| view.nodes.contains(index));
    let related: BTreeSet<_> = selected_index
        .into_iter()
        .flat_map(|selected| {
            std::iter::once(selected).chain(
                model.incoming[selected]
                    .iter()
                    .chain(&model.outgoing[selected])
                    .flat_map(|&edge| [model.edges[edge].from, model.edges[edge].to]),
            )
        })
        .collect();
    ui.scope_builder(egui::UiBuilder::new().max_rect(viewport), |ui| {
        let mut clicked_node = false;
        ui.set_clip_rect(viewport.intersect(ui.clip_rect()));
        let rects: BTreeMap<_, _> = cells
            .iter()
            .map(|(&index, &(column, row))| {
                let origin = origin
                    + egui::vec2(
                        32.0 * zoom + column as f32 * pitch.x,
                        32.0 * zoom + row as f32 * pitch.y,
                    );
                (index, egui::Rect::from_min_size(origin, node_size))
            })
            .collect();
        let mut totals = BTreeMap::<(usize, usize), usize>::new();
        for &index in &view.edges {
            let edge = &model.edges[index];
            *totals.entry((edge.from, edge.to)).or_default() += 1;
        }
        let mut parallel = BTreeMap::<(usize, usize), usize>::new();
        for &index in &view.edges {
            let edge = &model.edges[index];
            // Cross-page references retain exact source navigation in the list.
            let (Some(&from), Some(&to)) = (rects.get(&edge.from), rects.get(&edge.to)) else {
                continue;
            };
            let lane = parallel.entry((edge.from, edge.to)).or_default();
            *lane += 1;
            let fraction = *lane as f32 / (totals[&(edge.from, edge.to)] + 1) as f32;
            let offset = (fraction - 0.5) * 52.0 * zoom;
            let mut color = match edge.relation {
                Relation::Read => egui::Color32::from_rgb(70, 180, 130),
                Relation::Write => egui::Color32::from_rgb(220, 160, 60),
                _ => ui.visuals().text_color().gamma_multiply(0.6),
            };
            let highlighted =
                selected_index.is_some_and(|selected| edge.from == selected || edge.to == selected);
            if selected_index.is_some() && !highlighted {
                color = color.gamma_multiply(0.25);
            }
            let stroke = egui::Stroke::new(
                if highlighted {
                    (2.5 * zoom).max(1.5)
                } else {
                    1.5 * zoom
                },
                color,
            );
            // Back edges and self loops run above boxes, ending at their top.
            let (start, bend_a, bend_b, end) = if to.left() > from.right() {
                let start = from.right_center() + egui::vec2(0.0, offset);
                let end = to.left_center() + egui::vec2(0.0, offset);
                let x = (start.x + end.x) * 0.5 + offset;
                (start, egui::pos2(x, start.y), egui::pos2(x, end.y), end)
            } else {
                let start = from.right_center() + egui::vec2(0.0, offset);
                let end = to.center_top() + egui::vec2(offset, 0.0);
                let x = from.right() + (12.0 + fraction * 48.0) * zoom;
                let y = from.top().min(to.top()) - (12.0 + fraction * 20.0) * zoom;
                painter.line_segment([start, egui::pos2(x, start.y)], stroke);
                (
                    egui::pos2(x, start.y),
                    egui::pos2(x, y),
                    egui::pos2(end.x, y),
                    end,
                )
            };
            painter.line_segment([start, bend_a], stroke);
            painter.line_segment([bend_a, bend_b], stroke);
            painter.arrow(bend_b, end - bend_b, stroke);
            let middle = bend_a.lerp(bend_b, 0.5);
            // At overview scale use the precise source buttons below instead.
            if zoom < 0.5 {
                continue;
            }
            let hit = egui::Rect::from_center_size(
                middle,
                egui::vec2(32.0, 32.0).max(egui::vec2(26.0, 20.0) * zoom),
            );
            painter.rect_filled(hit, 3.0, ui.visuals().panel_fill);
            painter.text(
                middle,
                egui::Align2::CENTER_CENTER,
                (index + 1).to_string(),
                egui::FontId::proportional(11.0 * zoom),
                color,
            );
            if !viewport.contains_rect(hit) {
                continue;
            }
            let response = ui
                .interact(
                    hit,
                    ui.scope_id().with(("canvas-edge", index)),
                    egui::Sense::click(),
                )
                .on_hover_text(format!(
                    "{}\n{} → {}\n{}",
                    edge.source_label(),
                    model.nodes[edge.from].label(),
                    model.nodes[edge.to].label(),
                    edge.relation.label()
                ));
            response.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::accesskit::Role::Button,
                    ui.is_enabled(),
                    format!(
                        "{}: {} · {} → {} · {}",
                        tr!(triggers.go_source),
                        edge.source_label(),
                        model.nodes[edge.from].id,
                        model.nodes[edge.to].id,
                        edge.relation.label()
                    ),
                )
            });
            if response.clicked() {
                *target = Some(edge.source.clone());
            }
        }
        for &index in &view.nodes {
            let node = &model.nodes[index];
            let rect = rects[&index];
            if !viewport.intersects(rect) || !ui.is_rect_visible(rect) {
                continue;
            }
            let selected = state.selected.as_ref() == Some(&node.key);
            let dimmed = selected_index.is_some() && !related.contains(&index);
            let response = ui.interact(
                rect.intersect(viewport),
                ui.scope_id().with(("canvas-node", index)),
                egui::Sense::click(),
            );
            let fill = if node.key.0 == Kind::Variable {
                egui::Color32::from_rgb(36, 76, 62)
            } else {
                egui::Color32::from_rgb(38, 59, 88)
            };
            painter.rect_filled(
                rect,
                6.0,
                if dimmed {
                    fill.gamma_multiply(0.4)
                } else {
                    fill
                },
            );
            // Marker is an inset accent, not the status fill or selection outline.
            if let Some(color) = node.color {
                painter.rect_filled(
                    marker_strip(rect, zoom),
                    1.0,
                    super::markers::color32(color),
                );
            }
            painter.rect_stroke(
                rect,
                6.0,
                egui::Stroke::new(
                    if selected || response.hovered() {
                        2.5
                    } else {
                        1.0
                    },
                    if selected {
                        ui.visuals().selection.stroke.color
                    } else {
                        egui::Color32::GRAY
                    },
                ),
                egui::StrokeKind::Inside,
            );
            if response.clicked() {
                let now = ui.input(|i| i.time);
                let delay = ui.ctx().options(|o| o.input_options.max_double_click_delay);
                // egui's multi-click count spans all widgets and mouse buttons.
                // Require two consecutive primary clicks on this node as well;
                // an earlier click elsewhere may make the second one a triple.
                let repeated = state.last_node_click.as_ref().is_some_and(|(key, time)| {
                    key == &node.key && (0.0..delay).contains(&(now - time))
                });
                if repeated && (response.double_clicked() || response.triple_clicked()) {
                    *target = Some(node.target());
                }
                state.last_node_click = Some((node.key.clone(), now));
                clicked_node = true;
                state.selected = Some(node.key.clone());
                ui.ctx().request_repaint();
            }
            response.on_hover_text(node.hover_text());
            if zoom < 0.25 {
                continue;
            }
            let text_painter =
                painter.with_clip_rect(rect.shrink(5.0 * zoom).intersect(painter.clip_rect()));
            let text_x = if node.color.is_some() { 14.0 } else { 10.0 };
            text_painter.text(
                rect.left_top() + egui::vec2(text_x, 9.0) * zoom,
                egui::Align2::LEFT_TOP,
                format!("{} · {}", crate::i18n::text(node.key.0.label()), node.id),
                egui::FontId::proportional(12.0 * zoom),
                egui::Color32::LIGHT_GRAY,
            );
            text_painter.text(
                rect.left_top() + egui::vec2(text_x, 31.0) * zoom,
                egui::Align2::LEFT_TOP,
                &node.name,
                egui::FontId::proportional(15.0 * zoom),
                egui::Color32::WHITE,
            );
            let footer = node.status_text();
            text_painter.text(
                rect.left_top() + egui::vec2(text_x, 56.0) * zoom,
                egui::Align2::LEFT_TOP,
                footer,
                egui::FontId::proportional(10.0 * zoom),
                egui::Color32::LIGHT_GRAY,
            );
        }
        // Background, toolbar, edge, right/middle clicks and drag releases break
        // the node's primary-click sequence, even while it stays selected.
        if !clicked_node && ui.input(|i| i.pointer.any_released()) {
            state.last_node_click = None;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn put(doc: &mut MapDocument, section: &str, id: &str, value: &str) {
        doc.set_ini(section, id, Some(value.as_bytes().to_vec()))
            .unwrap();
    }
    fn trigger(doc: &mut MapDocument, id: &str, linked: &str, name: &str) {
        put(
            doc,
            "Triggers",
            id,
            &format!("Neutral,{linked},{name},0,1,1,1,0"),
        );
        put(doc, "Events", id, "0");
        put(doc, "Actions", id, "0");
    }
    fn edge<'a>(model: &'a Model, from: &str, to: &str, relation: Relation) -> &'a Edge {
        model
            .edges
            .iter()
            .find(|e| {
                model.nodes[e.from].id == from
                    && model.nodes[e.to].id == to
                    && e.relation == relation
            })
            .unwrap()
    }
    #[test]
    fn direct_tag_and_header_references_keep_provenance_and_case_insensitive_ids() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "TR_A", "TR_C", "Sender");
        trigger(&mut doc, "TR_B", "<none>", "Receiver");
        trigger(&mut doc, "TR_C", "<none>", "Linked");
        put(&mut doc, "Tags", "TAG_B", "0,Receiver tag,tr_b");
        put(
            &mut doc,
            "Actions",
            "TR_A",
            &mission::encode_list(&[mission::action(22, "tr_b"), mission::action(70, "tag_b")]),
        );
        let model = Model::build(&doc);
        assert_eq!(model.nodes.len(), 3);
        assert_eq!(model.edges.len(), 3);
        let direct = edge(&model, "TR_A", "TR_B", Relation::Direct);
        assert_eq!(
            direct.source,
            GraphTarget {
                kind: Kind::Trigger,
                id: "TR_A".into(),
                event: Some(false),
                row: Some(0)
            }
        );
        let tag = edge(&model, "TR_A", "TR_B", Relation::ViaTag("tag_b".into()));
        assert_eq!(tag.source.row, Some(1));
        assert_eq!(model.nodes[tag.to].tags, ["TAG_B"]);
        let linked = edge(&model, "TR_A", "TR_C", Relation::Linked);
        assert_eq!((linked.source.event, linked.source.row), (None, None));
    }
    #[test]
    fn variable_reads_point_to_reader_and_writes_point_to_variable_with_exact_rows() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "TR_A", "<none>", "Reader and writer");
        put(&mut doc, "VariableNames", "7", "Ready,0");
        put(
            &mut doc,
            "Events",
            "TR_A",
            &mission::encode_list(&[
                vec!["13".into(), "0".into(), "5".into()],
                vec!["36".into(), "0".into(), "7".into()],
                vec!["37".into(), "0".into(), "7".into()],
            ]),
        );
        put(
            &mut doc,
            "Actions",
            "TR_A",
            &mission::encode_list(&[
                mission::action(11, "7"),
                mission::action(56, "7"),
                mission::action(57, "7"),
            ]),
        );
        let before = doc.snapshot().bytes().unwrap();
        let model = Model::build(&doc);
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
        assert_eq!(model.edges.len(), 4);
        for (relation, from, to, event) in [
            (Relation::Read, "7", "TR_A", true),
            (Relation::Write, "TR_A", "7", false),
        ] {
            let edges: Vec<_> = model
                .edges
                .iter()
                .filter(|e| e.relation == relation)
                .collect();
            assert_eq!(
                edges.iter().map(|e| e.source.row).collect::<Vec<_>>(),
                [Some(1), Some(2)]
            );
            for e in edges {
                assert_eq!(model.nodes[e.from].id, from);
                assert_eq!(model.nodes[e.to].id, to);
                assert_eq!(e.source.id, "TR_A");
                assert_eq!(e.source.event, Some(event));
            }
        }
    }
    #[test]
    fn cycles_and_self_references_terminate_in_all_directions_and_layout() {
        let mut doc = ra2_map_document::test_support::document();
        for (id, linked) in [("TR_A", "TR_B"), ("TR_B", "TR_A"), ("TR_C", "TR_C")] {
            trigger(&mut doc, id, linked, id);
        }
        let model = Model::build(&doc);
        let a = model.lookup[&NodeKey::new(Kind::Trigger, "TR_A")];
        let c = model.lookup[&NodeKey::new(Kind::Trigger, "TR_C")];
        for direction in [Direction::Upstream, Direction::Downstream, Direction::Both] {
            let reached = model.reachable(a, direction);
            assert_eq!(reached.len(), 2);
            assert_eq!(reached.iter().copied().collect::<BTreeSet<_>>().len(), 2);
            assert_eq!(model.reachable(c, direction), [c]);
        }
        let view = model.view(None, "", Direction::Both);
        assert_eq!(layout(&model, &view).len(), 3);
    }
    #[test]
    fn focus_respects_reference_direction_instead_of_variable_source_location() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "TR_WRITER", "<none>", "Writer");
        trigger(&mut doc, "TR_READER", "<none>", "Reader");
        put(&mut doc, "VariableNames", "7", "Ready,0");
        put(
            &mut doc,
            "Actions",
            "TR_WRITER",
            &mission::encode_list(&[mission::action(56, "7")]),
        );
        put(&mut doc, "Events", "TR_READER", "1,36,0,7");
        let model = Model::build(&doc);
        let key = NodeKey::new(Kind::Variable, "7");
        let root = model.lookup[&key];
        let ids = |direction| {
            model
                .reachable(root, direction)
                .into_iter()
                .map(|i| model.nodes[i].id.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Direction::Upstream), ["7", "TR_WRITER"]);
        assert_eq!(ids(Direction::Downstream), ["7", "TR_READER"]);
        assert_eq!(model.view(Some(&key), "", Direction::Both).nodes.len(), 3);
    }
    #[test]
    fn upstream_and_downstream_union_does_not_include_siblings() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "TR_A", "TR_C", "Focus");
        trigger(&mut doc, "TR_B", "TR_C", "Sibling");
        trigger(&mut doc, "TR_C", "<none>", "Shared target");
        let model = Model::build(&doc);
        let root = model.lookup[&NodeKey::new(Kind::Trigger, "TR_A")];
        let reached = model.reachable(root, Direction::Both);
        assert_eq!(
            reached
                .iter()
                .map(|&i| model.nodes[i].id.as_str())
                .collect::<Vec<_>>(),
            ["TR_A", "TR_C"]
        );
    }
    #[test]
    fn search_keeps_neighbor_context_and_large_views_are_bounded() {
        let mut doc = ra2_map_document::test_support::document();
        for index in 0..MAX_NODES + 10 {
            trigger(
                &mut doc,
                &format!("TR_{index:03}"),
                "<none>",
                if index == 0 { "Needle" } else { "Other" },
            );
        }
        put(
            &mut doc,
            "Actions",
            "TR_000",
            &mission::encode_list(&[mission::action(22, "TR_001")]),
        );
        let model = Model::build(&doc);
        let all = model.view(None, "", Direction::Both);
        assert_eq!(all.nodes.len(), MAX_NODES);
        assert_eq!(all.candidate_count, MAX_NODES + 10);
        let searched = model.view(None, " nEeDlE ", Direction::Both);
        assert_eq!(searched.matches, 1);
        assert_eq!(searched.nodes.len(), 2);
        assert_eq!(searched.edges.len(), 1);
        assert_eq!(model.view(None, "TR_001", Direction::Both).matches, 1);
        assert!(
            model
                .view(None, "missing", Direction::Both)
                .nodes
                .is_empty()
        );
    }
    #[test]
    fn dense_views_cap_edges_without_discarding_the_total_count() {
        let mut doc = ra2_map_document::test_support::document();
        // Fifteen actions fit the production 480-byte INI value limit;
        // forty triggers provide 600 edges, exceeding the page size.
        for i in 0..40 {
            let id = format!("TR_{i:03}");
            trigger(&mut doc, &id, "<none>", "Dense");
            put(
                &mut doc,
                "Actions",
                &id,
                &mission::encode_list(&vec![mission::action(22, "TR_000"); 15]),
            );
        }
        let model = Model::build(&doc);
        let view = model.view(None, "", Direction::Both);
        assert_eq!(model.edges.len(), 600);
        assert_eq!(view.edge_count, 600);
        assert_eq!(view.edges.len(), MAX_EDGES);
    }
    #[test]
    fn malformed_lists_and_unresolved_tags_do_not_invent_edges_or_hide_valid_lists() {
        let mut doc = ra2_map_document::test_support::document();
        trigger(&mut doc, "TR_A", "<none>", "Sender");
        trigger(&mut doc, "TR_B", "<none>", "Receiver");
        put(&mut doc, "Events", "TR_A", "1,36");
        put(
            &mut doc,
            "Actions",
            "TR_A",
            &mission::encode_list(&[
                mission::action(22, "TR_B"),
                mission::action(70, "MISSING_TAG"),
                mission::action(22, "1"),
            ]),
        );
        let model = Model::build(&doc);
        assert_eq!(model.invalid_lists, 1);
        assert_eq!(model.unresolved_tags, 1);
        assert_eq!(model.edges.len(), 1);
        assert_eq!(
            edge(&model, "TR_A", "TR_B", Relation::Direct).source.row,
            Some(0)
        );
    }
}
