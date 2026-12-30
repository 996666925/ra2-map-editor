//! Agent authoring through the editor's document transactions and placement tools.
use crate::Editor;
use anyhow::{Context, Result, bail, ensure};
use ra2_map_document::document::{Cell, HistoryName, MapDocument, Record, Target, Value};
use ra2_map_mcp::{Call, Create, Mode, Operation, Revise, Scope, failure, identity};
use ra2_map_scene::{fill_tools, map::MapScene, placement, terrain_tools};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

const MAX_SCOPE: usize = 4096;
const MAX_PLANS: usize = 24;
const MAX_CONTEXTS: usize = 48;
const REQUESTS_PER_CLIENT: usize = 512;
const MAX_RECEIPT_BYTES: usize = 64 * 1024 * 1024;
const CLIENT_QUOTAS: usize = 8;
const DEFAULT_EDIT_NAME: HistoryName = HistoryName::Localized {
    raw: "Agent map edit",
    source: crate::i18n::source!(editing.agent_map_edit),
};
mod diagnostics;
mod domains;
mod mission_reuse;
mod spatial;
mod terrain_discovery;

#[derive(Clone)]
struct ContextRef {
    id: String,
    client: String,
    document: u64,
    revision: u64,
    resources: String,
    candidate: Option<String>,
    cells: BTreeSet<Cell>,
}
#[derive(Clone)]
struct Delta {
    target: Target,
    before: Option<Value>,
    after: Option<Value>,
}
#[derive(Clone)]
struct Plan {
    id: String,
    client: String,
    context_id: String,
    document: u64,
    revision: u64,
    resources: String,
    cells: BTreeSet<Cell>,
    operations: Vec<Operation>,
    slots: Vec<Vec<(Cell, String)>>,
    changes: Vec<Delta>,
    products: Vec<Delta>,
    applied: bool,
    discarded: bool,
    transaction: Option<String>,
    superseded: bool,
    parent: Option<String>,
    ancestors: Vec<String>,
    included: bool,
    results: Vec<Json>,
    tunnel_completions: Vec<crate::editing::tunnel_edit::TunnelDraftCompletion>,
    terrain_path_completions: Vec<crate::editing::TerrainPathCompletion>,
    label: HistoryName,
}
struct Receipt {
    client: String,
    id: String,
    tool: String,
    arguments: Json,
    result: Json,
    bytes: usize,
}

#[derive(Default)]
pub struct Agent {
    contexts: VecDeque<ContextRef>,
    plans: VecDeque<Plan>,
    receipts: VecDeque<Receipt>,
    journal: Option<ra2_map_mcp::journal::Journal>,
}
pub struct Picture {
    pub bytes: Vec<u8>,
    pub cells: BTreeSet<Cell>,
    pub resources: String,
}

/// Exact immutable bytes and object identities exported for full-scene publication.
/// Record IDs belong to the planning document until resolved against the published one.
pub struct CandidateExport {
    pub bytes: Vec<u8>,
    pub results: Vec<Json>,
    pub ancestors: Vec<String>,
    pub changed_targets: usize,
    records: BTreeMap<u64, (String, String)>,
    materialized_ids: BTreeMap<u64, u64>,
}
impl CandidateExport {
    fn resolved_ids(&self, document: &MapDocument) -> BTreeMap<u64, u64> {
        let records = document
            .record_iter()
            .map(|(id, r)| ((r.section.clone(), r.key.clone()), id))
            .collect::<BTreeMap<_, _>>();
        let mut ids = self
            .records
            .iter()
            .filter_map(|(id, key)| records.get(key).map(|next| (*id, *next)))
            .collect::<BTreeMap<_, _>>();
        let materialized = ids.clone();
        for (original, intermediate) in &self.materialized_ids {
            if let Some(next) = materialized.get(intermediate).copied() {
                ids.insert(*original, next);
            }
        }
        ids
    }
    pub fn resolved_results(&self, document: &MapDocument) -> Vec<Json> {
        let mut results = self.results.clone();
        remap_results(&mut results, &self.resolved_ids(document));
        results
    }
}

fn arg<'a>(args: &'a Json, key: &str) -> Result<&'a str> {
    args[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 256)
        .context(format!("Missing or invalid {key}"))
}
fn scope_summary(cells: &BTreeSet<Cell>) -> Json {
    let bounds: Option<([u16; 2], [u16; 2])> = cells.iter().fold(None, |bounds, &[x, y]| {
        Some(match bounds {
            Some(([left, top], [right, bottom])) => {
                ([left.min(x), top.min(y)], [right.max(x), bottom.max(y)])
            }
            None => ([x, y], [x, y]),
        })
    });
    let preview: Vec<_> = cells.iter().take(128).copied().collect();
    let preview_count = preview.len();
    json!({"cells":preview,"count":cells.len(),"scope_retained":true,"preview_count":preview_count,"truncated":cells.len()>preview_count,"complete":cells.len()<=preview_count,"bounds":bounds,"coordinates":"ra2_logical_cells","inspect_tool":"map_inspect"})
}

fn map_geometry(document: &MapDocument) -> Json {
    let width = document.base.header.width;
    let height = document.base.header.height;
    let side = document.base.header.cell_grid().side();
    let mut bounds: Option<([u16; 2], [u16; 2])> = None;
    let mut count = 0usize;
    for y in 0..side {
        for x in 0..side {
            let cell = [x, y];
            if !document.contains_cell(cell) {
                continue;
            }
            count += 1;
            bounds = Some(match bounds {
                Some(([left, top], [right, bottom])) => {
                    ([left.min(x), top.min(y)], [right.max(x), bottom.max(y)])
                }
                None => (cell, cell),
            });
        }
    }
    json!({
        "coordinates":"ra2_logical_cells",
        "size_width":width,
        "size_height":height,
        "cell_grid_side":side,
        "logical_bounds":bounds,
        "playable_cell_count":count,
        "boundary":"A logical cell [x,y] is in Size when x + y > width, x + y <= width + 2 * height, x - y < width, and y - x < width; it must also fit within the cell grid.",
        "size_is_rectangle":false
    })
}
fn doc(editor: &Editor) -> Result<&MapDocument> {
    editor.document().context("Open an editable map first")
}
fn scope_cells(editor: &Editor, scope: Option<&Json>) -> Result<BTreeSet<Cell>> {
    let document = doc(editor)?;
    let mut cells = editor.agent_selection();
    let mut whole_map = false;
    if let Some(scope) = scope {
        let scope: Scope = serde_json::from_value(scope.clone())?;
        use ra2_map_mcp::ScopeKind;
        let is_selection = matches!(scope.kind, Some(ScopeKind::Selection));
        whole_map = matches!(scope.kind, Some(ScopeKind::WholeMap));
        let no_coordinates = matches!(
            scope.kind,
            Some(ScopeKind::Selection | ScopeKind::WholeMap | ScopeKind::Document)
        );
        ensure!(
            !no_coordinates
                || scope.cells.is_empty()
                    && scope.rectangle.is_none()
                    && scope.path.is_empty()
                    && scope.polygon.is_empty(),
            "This scope kind cannot include coordinates"
        );
        let selection = cells;
        cells = scope.cells.into_iter().collect();
        if is_selection {
            cells = selection;
        }
        if whole_map {
            let w = document.base.header.width as i32;
            let h = document.base.header.height as i32;
            for sum in w + 1..=w + 2 * h {
                for x in 0..=sum {
                    let y = sum - x;
                    if (x - y).abs() < w && document.contains_cell([x as u16, y as u16]) {
                        cells.insert([x as u16, y as u16]);
                    }
                }
            }
        }
        if !scope.polygon.is_empty() {
            let bounds =
                scope
                    .polygon
                    .iter()
                    .fold(([u16::MAX; 2], [0; 2]), |(mut min, mut max), at| {
                        for i in 0..2 {
                            min[i] = min[i].min(at[i]);
                            max[i] = max[i].max(at[i]);
                        }
                        (min, max)
                    });
            ensure!(
                (usize::from(bounds.1[0] - bounds.0[0]) + 1)
                    * (usize::from(bounds.1[1] - bounds.0[1]) + 1)
                    <= MAX_SCOPE,
                "Polygon bounding area exceeds 4096 cells"
            );
            cells.extend(
                ra2_map_scene::cliff_tools::enclose(&scope.polygon)?
                    .into_iter()
                    .filter(|&at| document.contains_cell(at)),
            );
        }
        for line in scope.path.windows(2) {
            cells.extend(
                ra2_map_document::document::cell_line(line[0], line[1])
                    .into_iter()
                    .filter(|&at| document.contains_cell(at)),
            );
        }
        if let Some([start, end]) = scope.rectangle {
            let lo = [start[0].min(end[0]), start[1].min(end[1])];
            let hi = [start[0].max(end[0]), start[1].max(end[1])];
            ensure!(
                (usize::from(hi[0] - lo[0]) + 1) * (usize::from(hi[1] - lo[1]) + 1) <= MAX_SCOPE,
                "Scope exceeds 4096 cells"
            );
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    if document.check_cell([x, y]).is_ok() {
                        cells.insert([x, y]);
                    }
                }
            }
        }
    }
    ensure!(
        whole_map || cells.len() <= MAX_SCOPE,
        "Select at most 4096 cells or explicitly use scope.kind=whole_map"
    );
    for &at in &cells {
        document.check_cell(at)?;
    }
    Ok(cells)
}

fn diff(before: &MapDocument, after: &MapDocument) -> Vec<Delta> {
    let a = before.snapshot();
    let b = after.snapshot();
    b.changed_targets_since(&a)
        .unwrap()
        .filter_map(|t| {
            let old = before.value(t);
            let new = after.value(t);
            (old != new).then(|| Delta {
                target: t.clone(),
                before: old,
                after: new,
            })
        })
        .collect()
}
fn set_changes(document: &mut MapDocument, changes: &[Delta]) -> Result<BTreeMap<u64, u64>> {
    let mut remap = BTreeMap::new();
    // Remove first, so moving a Terrain record cannot replace another record by key.
    for c in changes.iter().filter(|c| c.after.is_none()) {
        document.set(c.target.clone(), None)?;
    }
    for c in changes.iter().filter(|c| c.after.is_some()) {
        if let (Target::Record(id), Some(Value::Record(r))) = (&c.target, &c.after)
            && c.before.is_none()
            && document.record(*id).is_none()
        {
            let materialized = if r.section == "Waypoints" {
                // Scratch has already chosen the semantic waypoint number;
                // insert_record intentionally assigns a new number for copies.
                document.insert_waypoint_exact(r.clone())?
            } else {
                document.insert_record(r.clone())?
            };
            remap.insert(*id, materialized);
        } else {
            document.set(c.target.clone(), c.after.clone())?;
        }
    }
    Ok(remap)
}
fn remap(changes: &mut [Delta], ids: &BTreeMap<u64, u64>, document: &MapDocument) {
    for c in changes {
        if let Target::Record(id) = &mut c.target {
            if let Some(new) = ids.get(id) {
                *id = *new;
            }
            c.after = document.value(&c.target);
        }
    }
}
fn remap_results(results: &mut [Json], ids: &BTreeMap<u64, u64>) {
    fn remap_id(value: &mut Json, ids: &BTreeMap<u64, u64>) {
        if let Some(id) = value
            .as_str()
            .and_then(|v| v.parse::<u64>().ok())
            .and_then(|id| ids.get(&id))
        {
            *value = json!(id.to_string());
        }
    }
    for result in results {
        if let Some(value) = result.get_mut("object_id") {
            remap_id(value, ids);
        }
        if let Some(values) = result.get_mut("object_ids").and_then(Json::as_array_mut) {
            for value in values {
                remap_id(value, ids);
            }
        }
    }
}

impl Agent {
    pub fn with_receipt_store(root: std::path::PathBuf) -> Self {
        Self {
            journal: Some(ra2_map_mcp::journal::Journal::new(root)),
            ..Self::default()
        }
    }
    pub fn retention(&self) -> Json {
        json!({"contexts_per_client":MAX_CONTEXTS,"context_total_limit":MAX_CONTEXTS * CLIENT_QUOTAS,
            "recent_requests_per_client":REQUESTS_PER_CLIENT,"recent_requests_total_limit":REQUESTS_PER_CLIENT * CLIENT_QUOTAS,
            "recent_request_bytes_limit":MAX_RECEIPT_BYTES,"terminal_edit_receipts_durable":self.journal.is_some(),"durable_edit_tools":"live_map_transactions; application-managed document candidates remain process-local",
            "contexts_and_candidates":"current_editor_process","receipt_kind":"historical_result_not_live_state"})
    }
    fn durable_edit(tool: &str) -> bool {
        matches!(
            tool,
            "objects_edit"
                | "terrain_edit"
                | "region_edit"
                | "map_settings_edit"
                | "mission_edit"
                | "map_ui_edit"
                | "plan_create"
                | "plan_revise"
                | "plan_apply"
                | "edit_apply"
                | "edit_discard"
                | "history_step"
        )
    }
    fn persist(&self, call: &Call, result: &mut Json) {
        if !Self::durable_edit(&call.tool) {
            return;
        }
        if let Some(journal) = &self.journal {
            // Candidates are process-local. Persist their identities as historical
            // results too, so eviction/restart never silently reexecutes a request.
            if let Err(error) = journal.record(call, result.clone()) {
                result["receipt_warning"] = json!({"code":"receipt_unavailable","message":format!("{error:#}"),"effect_may_have_completed":true});
            }
        }
    }
    fn retain_receipt(&mut self, call: &Call, result: Json) {
        let Some(id) = call.arguments["request_id"].as_str() else {
            return;
        };
        let bytes = serde_json::to_vec(&call.arguments).unwrap().len()
            + serde_json::to_vec(&result).unwrap().len();
        if bytes > MAX_RECEIPT_BYTES {
            return;
        }
        self.receipts
            .retain(|receipt| receipt.client != call.client || receipt.id != id);
        while self
            .receipts
            .iter()
            .filter(|receipt| receipt.client == call.client)
            .count()
            >= REQUESTS_PER_CLIENT
            || self.receipts.len() >= REQUESTS_PER_CLIENT * CLIENT_QUOTAS
            || self
                .receipts
                .iter()
                .map(|receipt| receipt.bytes)
                .sum::<usize>()
                + bytes
                > MAX_RECEIPT_BYTES
        {
            let index = self
                .receipts
                .iter()
                .position(|receipt| receipt.client == call.client)
                .or((!self.receipts.is_empty()).then_some(0));
            let Some(index) = index else { break };
            self.receipts.remove(index);
        }
        if bytes <= MAX_RECEIPT_BYTES {
            self.receipts.push_back(Receipt {
                client: call.client.clone(),
                id: id.into(),
                tool: call.tool.clone(),
                arguments: call.arguments.clone(),
                result,
                bytes,
            });
        }
    }
    pub fn owns_context(&self, client: &str, id: &str) -> bool {
        self.contexts
            .iter()
            .any(|c| c.client == client && c.id == id)
    }
    pub fn owns_plan(&self, client: &str, id: &str) -> bool {
        self.plans.iter().any(|p| p.client == client && p.id == id)
    }
    pub fn plan_reference(&self, client: &str, reference: &str) -> Option<String> {
        self.job_plan_id(client, reference)
    }
    /// Propagate cancellation to the application's authoritative request receipts.
    pub fn completed_receipts(&self, client: &str, id: &str) -> Vec<(Call, Json)> {
        self.receipts
            .iter()
            .filter(|r| {
                r.client == client && r.result["plan_id"] == id && r.result["status"] == "discarded"
            })
            .map(|r| {
                (
                    Call {
                        client: r.client.clone(),
                        tool: r.tool.clone(),
                        arguments: r.arguments.clone(),
                    },
                    r.result.clone(),
                )
            })
            .collect()
    }
    pub fn capture_candidate_context(
        &mut self,
        client: &str,
        id: &str,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<Json> {
        self.capture_candidate_context_scoped(
            client,
            &ra2_map_mcp::domains::PlanIdentity {
                plan_id: id.to_owned(),
                generation: 1,
            },
            None,
            editor,
            scene,
        )
    }
    pub fn capture_candidate_context_scoped(
        &mut self,
        client: &str,
        identity: &ra2_map_mcp::domains::PlanIdentity,
        scope: Option<&Json>,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<Json> {
        ensure!(identity.generation == 1, "Candidate generation mismatch");
        let id = &identity.plan_id;
        ensure!(
            self.candidate_current(client, id, editor.document(), Some(scene)),
            "Candidate is stale, committed or discarded"
        );
        // Reading a candidate may cover the entire map without changing its write scope.
        let cells = if scope.is_some() {
            scope_cells(editor, scope)?
        } else {
            self.plan(client, id)?.cells.clone()
        };
        Ok(self.freeze_candidate(client, editor, scene, cells, id))
    }
    pub fn export_candidate(
        &self,
        client: &str,
        id: &str,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<CandidateExport> {
        let document = doc(editor)?;
        ensure!(
            self.candidate_current(client, id, Some(document), Some(scene)),
            "Candidate is stale, committed or discarded"
        );
        let plan = self.plan(client, id)?;
        let mut scratch = document.fork();
        let materialized_ids = set_changes(&mut scratch, &plan.changes)?;
        Ok(CandidateExport {
            bytes: scratch.snapshot().bytes()?,
            results: plan.results.clone(),
            ancestors: plan.ancestors.clone(),
            changed_targets: plan.changes.len(),
            records: scratch
                .record_iter()
                .map(|(id, r)| (id, (r.section.clone(), r.key.clone())))
                .collect(),
            materialized_ids,
        })
    }
    /// Inspect the exact descendant without replacing the planning document or its history.
    pub fn inspect_candidate(
        &self,
        client: &str,
        request: &ra2_map_mcp::domains::MapInspect,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<Json> {
        let identity = request
            .candidate
            .as_ref()
            .context("Candidate identity required")?;
        let context = &request.context_ref;
        let candidate = &identity.plan_id;
        let document = doc(editor)?;
        let scope = self.context(client, context, document, scene)?;
        let plan = self.plan(client, candidate)?;
        ensure!(identity.generation == 1, "Candidate generation mismatch");
        let same_source_context = plan.context_id.as_str() == context;
        let candidate_bound_context = scope.candidate.as_deref() == Some(candidate);
        ensure!(
            same_source_context || candidate_bound_context,
            "Candidate is bound to another context or scope"
        );
        ensure!(
            plan.document == scope.document,
            "Candidate belongs to another document"
        );
        ensure!(
            plan.revision == scope.revision,
            "Candidate belongs to another document revision"
        );
        ensure!(
            plan.resources == scope.resources,
            "Candidate belongs to another resource revision"
        );
        ensure!(
            self.candidate_current(client, candidate, Some(document), Some(scene)),
            "Candidate is stale, committed or discarded"
        );
        let mut scratch = document.fork();
        set_changes(&mut scratch, &plan.changes)?;
        Ok(inspect(
            &scratch,
            scene,
            &scope.cells,
            request.offset as usize,
        ))
    }
    /// The app publishes a prepared scene, so this virtual editor has no history to commit.
    pub fn mark_external_applied(
        &mut self,
        client: &str,
        id: &str,
        export: &CandidateExport,
        document: &MapDocument,
        transaction: Option<String>,
    ) {
        let ids = export.resolved_ids(document);
        for plan in self
            .plans
            .iter_mut()
            .filter(|p| p.client == client && (p.id == id || export.ancestors.contains(&p.id)))
        {
            plan.applied = plan.id == id;
            plan.included = plan.id != id;
            plan.transaction = transaction.clone();
            remap_results(&mut plan.results, &ids);
        }
    }
    fn job_plan_id(&self, client: &str, reference: &str) -> Option<String> {
        self.plans
            .iter()
            .find(|plan| plan.client == client && plan.id == reference)
            .map(|p| p.id.clone())
            .or_else(|| {
                let receipt = self
                    .receipts
                    .iter()
                    .find(|r| r.client == client && r.id == reference)?;
                let id = receipt.result["plan_id"]
                    .as_str()
                    .or_else(|| receipt.result["candidate_ref"].as_str())
                    .or_else(|| receipt.result["basis_ref"].as_str())?;
                self.plans
                    .iter()
                    .find(|p| p.client == client && p.id == id)
                    .map(|p| p.id.clone())
            })
    }
    pub fn job_status(
        &self,
        client: &str,
        reference: &str,
        document: Option<&MapDocument>,
        scene: Option<&MapScene>,
    ) -> Option<Json> {
        self.job_plan_id(client, reference)
            .map(|id| self.plan_status(client, &id, document, scene))
    }
    /// Release an uncommitted candidate without requiring a currently open map.
    pub fn release_job(
        &mut self,
        client: &str,
        reference: &str,
        document: Option<&MapDocument>,
        scene: Option<&MapScene>,
    ) -> Option<Json> {
        let id = self.job_plan_id(client, reference)?;
        let plan = self
            .plans
            .iter_mut()
            .find(|p| p.client == client && p.id == id)
            .unwrap();
        if !plan.applied && !plan.included {
            plan.discarded = true;
            plan.changes.clear();
            plan.products.clear();
            plan.slots.clear();
            plan.operations.clear();
        }
        let result = self.plan_status(client, &id, document, scene);
        if result["status"] == "discarded" {
            for receipt in self.receipts.iter_mut().filter(|r| {
                r.client == client
                    && r.tool != "editor_job"
                    && (r.result["plan_id"] == id
                        || r.result["candidate_ref"] == id
                        || r.result["basis_ref"] == id)
            }) {
                receipt.result = result.clone();
            }
        }
        Some(result)
    }
    /// Query an already prepared application's candidate using its own baseline and catalogs.
    pub fn query_prepared_scene(
        scene: &MapScene,
        request: &ra2_map_mcp::domains::EditorQuery,
    ) -> Result<Json> {
        if let Some(result) = terrain_discovery::query(scene, request) {
            let mut result = match result {
                Ok(result) => result,
                Err(error) => return Ok(ra2_map_scene::terrain_catalog::failure(error)),
            };
            result["candidate"] = json!(request.candidate);
            result["source"] = json!("exact_prepared_document");
            return Ok(result);
        }
        let base = scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let document = MapDocument::new(base.clone());
        let items = domains::query(&document, scene, &request.query)?;
        let total = items.len();
        let offset = request.offset as usize;
        let limit = usize::from(request.limit);
        Ok(
            json!({"items":items.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),"total":total,"next_offset":(offset.saturating_add(limit)<total).then_some(offset.saturating_add(limit)),"candidate":request.candidate,"snapshot_id":request.candidate.as_ref().map(|p|format!("{}:{}",p.plan_id,p.generation)),"resource_revision":scene.revision.id(),"source":"exact_prepared_document","document_id":null,"document_revision":null}),
        )
    }
    pub fn check_context(
        &self,
        client: &str,
        id: &str,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<()> {
        self.context(client, id, doc(editor)?, scene).map(|_| ())
    }
    /// Current candidate state is shared by the UI and protocol, unlike old request receipts.
    pub fn plan_status(
        &self,
        client: &str,
        id: &str,
        document: Option<&MapDocument>,
        scene: Option<&MapScene>,
    ) -> Json {
        let Ok(plan) = self.plan(client, id) else {
            return failure("unknown_plan", "Plan expired or belongs to another client");
        };
        let current = document.zip(scene).is_some_and(|(doc, scene)| {
            plan.document == doc.id
                && plan.revision == doc.edit_revision()
                && plan.resources == scene.revision.id()
                && plan.ancestors.iter().all(|id| {
                    self.plan(client, id)
                        .is_ok_and(|p| !p.applied && !p.discarded && !p.superseded && !p.included)
                })
        });
        let status = if plan.discarded {
            "discarded"
        } else if plan.included {
            "included_in_commit"
        } else if plan.superseded {
            "superseded"
        } else if plan.applied {
            "applied"
        } else if current {
            "ready"
        } else {
            "stale"
        };
        json!({"plan_id":plan.id,"generation":1,"basis_ref":plan.id,"status":status,"applied":plan.applied,"transaction_ref":plan.transaction,"changed_targets":plan.changes.len(),"scope":scope_summary(&plan.cells),"document_id":plan.document.to_string(),"revision":plan.revision.to_string(),"ancestors":plan.ancestors,"results":plan.results})
    }
    pub fn candidate_current(
        &self,
        client: &str,
        id: &str,
        document: Option<&MapDocument>,
        scene: Option<&MapScene>,
    ) -> bool {
        self.plan_status(client, id, document, scene)["status"] == "ready"
    }
    /// Receipts remain readable while the UI is busy or has closed its map.
    pub fn retained(&self, call: &Call) -> Option<Json> {
        // Internal query made by the public editor_job route; it is deliberately
        // absent from the MCP catalog and is validated by its own small contract.
        if call.tool == "job_get" {
            return Some(match arg(&call.arguments,"ref") {
                Ok(id)=>self.receipts.iter().find(|r|r.client==call.client&&r.id==id).map(|r|r.result.clone()).or_else(|| self.durable_lookup(&call.client,id,None)).unwrap_or_else(||{let mut error=failure("unknown_request","No retained receipt; inspect the current map before resubmitting with a fresh request_id");error["retention"]=self.retention();error}),
                Err(e)=>failure("invalid_arguments",e.to_string()),
            });
        }
        if let Err(error) = ra2_map_mcp::tools::validate(&call.tool, &call.arguments) {
            return Some(error);
        }
        let id = call.arguments.get("request_id")?.as_str()?;
        if id.is_empty() || id.len() > 256 {
            return Some(failure(
                "invalid_arguments",
                "request_id must contain 1..256 characters",
            ));
        }
        self.receipts
            .iter()
            .find(|r| r.client == call.client && r.id == id)
            .map(|r| {
                if r.tool == call.tool && r.arguments == call.arguments {
                    r.result.clone()
                } else {
                    ra2_map_mcp::request_conflict(&r.tool, &r.arguments, call, &r.result)
                }
            })
            .or_else(|| self.durable_lookup(&call.client, id, Some(call)))
    }
    fn durable_lookup(&self, client: &str, id: &str, call: Option<&Call>) -> Option<Json> {
        self.journal
            .as_ref()
            .and_then(|journal| match journal.lookup(client, id, call) {
                Ok(result) => result,
                Err(error) => Some(failure(
                    "receipt_unavailable",
                    format!("{error:#}; inspect the map before resubmitting"),
                )),
            })
    }
    pub fn handle(&mut self, call: &Call, editor: &mut Editor, scene: &MapScene) -> Json {
        self.handle_resolved(call, call, editor, scene)
    }
    /// Execute application-frozen package bytes while receipts retain the user's exact request.
    pub fn handle_resolved(
        &mut self,
        call: &Call,
        resolved: &Call,
        editor: &mut Editor,
        scene: &MapScene,
    ) -> Json {
        if let Some(result) = self.retained(call) {
            return result;
        }
        if call.client != resolved.client
            || call.tool != resolved.tool
            || call.arguments["request_id"] != resolved.arguments["request_id"]
        {
            return failure(
                "invalid_resolution",
                "Resolved request identity differs from original",
            );
        }
        if let Err(error) = ra2_map_mcp::tools::validate(&resolved.tool, &resolved.arguments) {
            return error;
        }
        let request = call.arguments.get("request_id").and_then(Json::as_str);
        if request.is_some()
            && Self::durable_edit(&call.tool)
            && let Some(journal) = &self.journal
            && let Err(error) =
                journal.record(call, json!({"status":"committing","effect":"map_edit"}))
        {
            return failure(
                "receipt_unavailable",
                format!("{error:#}; map edit was not started"),
            );
        }
        let mut result = self
            .execute(resolved, editor, scene)
            .unwrap_or_else(|error| diagnostics::failure(error, resolved));
        if request.is_some() {
            self.persist(call, &mut result);
            self.retain_receipt(call, result.clone());
        }
        result
    }

    /// Application commands share the same receipt lookup as map transactions.
    pub fn record_result(&mut self, call: &Call, result: Json) {
        self.retain_receipt(call, result);
    }
    pub fn update_result(&mut self, client: &str, request: &str, mut value: Json) {
        if let Some(image) = value.get_mut("image").and_then(Json::as_object_mut) {
            image.remove("data");
            value["image_available"] = json!(true);
            value["image_hint"] = json!(
                "Use editor_image with a fresh context to retrieve the current map or retained candidate"
            );
        }
        if let Some(call) = self
            .receipts
            .iter()
            .find(|r| r.client == client && r.id == request)
            .map(|r| Call {
                client: r.client.clone(),
                tool: r.tool.clone(),
                arguments: r.arguments.clone(),
            })
        {
            self.retain_receipt(&call, value);
        }
    }
    fn context(
        &self,
        client: &str,
        id: &str,
        document: &MapDocument,
        scene: &MapScene,
    ) -> Result<ContextRef> {
        let c = self
            .contexts
            .iter()
            .find(|c| c.id == id && c.client == client)
            .context("Context expired; call editor_get_context again")?;
        if c.document != document.id
            || c.revision != document.edit_revision()
            || c.resources != scene.revision.id()
        {
            return Err(diagnostics::StaleContext {
                id: id.into(),
                same_document: c.document == document.id,
                candidate: c.candidate.clone(),
            }
            .into());
        }
        Ok(c.clone())
    }
    fn freeze(
        &mut self,
        client: &str,
        editor: &Editor,
        scene: &MapScene,
        cells: BTreeSet<Cell>,
    ) -> Json {
        self.freeze_with_candidate(client, editor, scene, cells, None)
    }
    fn freeze_with_candidate(
        &mut self,
        client: &str,
        editor: &Editor,
        scene: &MapScene,
        cells: BTreeSet<Cell>,
        candidate: Option<&str>,
    ) -> Json {
        let document = editor
            .document()
            .expect("frozen context requires a document");
        let reused = self
            .contexts
            .iter()
            .position(|c| {
                c.client == client
                    && c.document == document.id
                    && c.revision == document.edit_revision()
                    && c.resources == scene.revision.id()
                    && c.cells == cells
                    && c.candidate.as_deref() == candidate
            })
            .and_then(|index| self.contexts.remove(index));
        let c = reused.unwrap_or_else(|| ContextRef {
            id: identity("context"),
            client: client.into(),
            document: document.id,
            revision: document.edit_revision(),
            resources: scene.revision.id(),
            candidate: candidate.map(str::to_owned),
            cells,
        });
        let mut result = json!({"context_ref":c.id,"document_id":c.document.to_string(),"map":{"name":editor.document_name(),"source_name":scene.source.name,"target":editor.target(),"title":scene.source.title,"theater":scene.source.header.theater,"geometry":map_geometry(document)},"revision":c.revision.to_string(),"resource_revision":c.resources,"scope":scope_summary(&c.cells),"undo_token":document.history_token(false),"redo_token":document.history_token(true),"defaults":{"trees":tree_types(scene).into_iter().take(4).collect::<Vec<_>>(),"ore":scene.catalog.ore,"gems":scene.catalog.gems},"limits":{"scope_cells":MAX_SCOPE,"count":1000,"plans":MAX_PLANS},"operations":["scatter","resources","ground","move_object","delete_object"],"domain_tools":["map_settings_edit","mission_edit","objects_edit","terrain_edit","region_edit","map_ui_edit"],"help_tool":"help","terrain_authoring":ra2_map_mcp::tools::CLIFF_AUTHORING_GUIDANCE});
        result["ground_authoring"] = json!(ra2_map_mcp::tools::GROUND_AUTHORING_GUIDANCE);
        result["retention"] = self.retention();
        if self
            .contexts
            .iter()
            .filter(|old| old.client == client)
            .count()
            >= MAX_CONTEXTS
            || self.contexts.len() >= MAX_CONTEXTS * CLIENT_QUOTAS
        {
            let index = self
                .contexts
                .iter()
                .position(|old| old.client == client)
                .unwrap_or(0);
            self.contexts.remove(index);
        }
        self.contexts.push_back(c);
        result
    }
    fn freeze_candidate(
        &mut self,
        client: &str,
        editor: &Editor,
        scene: &MapScene,
        cells: BTreeSet<Cell>,
        candidate: &str,
    ) -> Json {
        self.freeze_with_candidate(client, editor, scene, cells, Some(candidate))
    }
    fn execute(&mut self, call: &Call, editor: &mut Editor, scene: &MapScene) -> Result<Json> {
        let a = &call.arguments;
        let client = &call.client;
        match call.tool.as_str() {
            "map_ui_edit" => {
                let request = serde_json::from_value(a.clone())?;
                self.prepare_domain(call, request, editor, scene, None, |d, _, ops, _, _| {
                    domains::map_ui(d, scene, ops)
                })
            }
            "map_settings_edit" => {
                let request: ra2_map_mcp::domains::EditRequest<
                    ra2_map_mcp::domains::SettingsOperation,
                > = serde_json::from_value(a.clone())?;
                self.prepare_domain(
                    call,
                    request,
                    editor,
                    scene,
                    None,
                    |document, scene, ops, _, _| domains::settings(document, scene, ops),
                )
            }
            "mission_edit" => {
                let request: ra2_map_mcp::domains::EditRequest<
                    ra2_map_mcp::domains::MissionOperation,
                > = serde_json::from_value(a.clone())?;
                self.prepare_domain(call, request, editor, scene, None, |d, s, o, _, _| {
                    domains::mission(d, s, o)
                })
            }
            "objects_edit" => self.prepare_domain(
                call,
                serde_json::from_value(a.clone())?,
                editor,
                scene,
                None,
                spatial::objects,
            ),
            "terrain_edit" => {
                let request: ra2_map_mcp::domains::EditRequest<
                    ra2_map_mcp::spatial::TerrainOperation,
                > = serde_json::from_value(a.clone())?;
                let protection = request.protection_policy;
                let document = doc(editor)?;
                let prepared = request
                    .operations
                    .iter()
                    .filter_map(|operation| {
                        if let ra2_map_mcp::spatial::TerrainOperation::PathDraft {
                            source_draft_id,
                            source_content_id,
                        } = operation
                        {
                            Some(editor.terrain_path_draft().prepare(
                                document,
                                scene,
                                source_draft_id,
                                source_content_id,
                            ))
                        } else {
                            None
                        }
                    })
                    .collect::<Result<Vec<_>>>()?;
                ensure!(
                    prepared.is_empty()
                        || request.operations.len() == 1 && request.parent.is_none(),
                    "A source terrain path must be the sole operation of a root candidate"
                );
                let prepared = prepared.into_iter().next();
                let completion = prepared
                    .as_ref()
                    .map(|prepared| prepared.completion.clone());
                self.prepare_domain(call, request, editor, scene, completion, |d, s, o, c, _| {
                    spatial::terrain_with_path(d, s, o, c, protection, prepared.as_ref())
                })
            }
            "region_edit" => {
                let request: ra2_map_mcp::domains::EditRequest<
                    ra2_map_mcp::spatial::RegionOperation,
                > = serde_json::from_value(a.clone())?;
                let clipboard = spatial::freeze_clipboard(editor, &request.operations)?;
                self.prepare_domain(call, request, editor, scene, None, |d, s, o, c, _| {
                    spatial::region(d, s, o, c, clipboard.as_deref())
                })
            }
            "editor_query" => {
                use ra2_map_mcp::domains::*;
                let request: EditorQuery = serde_json::from_value(a.clone())?;
                let document = doc(editor)?;
                self.context(client, &request.context_id, document, scene)?;
                if let Some(candidate) = &request.candidate {
                    ensure!(candidate.generation == 1, "Candidate generation mismatch");
                    ensure!(
                        self.candidate_current(
                            client,
                            &candidate.plan_id,
                            Some(document),
                            Some(scene)
                        ),
                        "Candidate is stale, committed or discarded"
                    );
                }
                if let Some(result) = terrain_discovery::query(scene, &request) {
                    let mut result = result?;
                    result["document_id"] = json!(document.id.to_string());
                    result["document_revision"] = json!(document.edit_revision().to_string());
                    result["candidate"] = json!(request.candidate);
                    return Ok(result);
                }
                let mut scratch;
                let source = if let Some(candidate) = &request.candidate {
                    scratch = document.fork();
                    set_changes(
                        &mut scratch,
                        &self.plan(client, &candidate.plan_id)?.changes,
                    )?;
                    &scratch
                } else {
                    document
                };
                let items = domains::query(source, scene, &request.query)?;
                let total = items.len();
                let offset = request.offset as usize;
                let limit = usize::from(request.limit);
                Ok(
                    json!({"items":items.into_iter().skip(offset).take(limit).collect::<Vec<_>>(),"total":total,"next_offset":(offset.saturating_add(limit)<total).then_some(offset.saturating_add(limit)),"document_id":document.id.to_string(),"document_revision":document.edit_revision().to_string(),"candidate":request.candidate,"resource_revision":scene.revision.id()}),
                )
            }
            "job_get" => {
                let id = arg(a, "ref")?;
                Ok(self.receipts.iter().find(|r|r.client==*client&&r.id==id).map(|r|r.result.clone()).unwrap_or_else(||failure("unknown_request","No retained receipt for this request in this editor session. Obtain a fresh context and inspect the map before resubmitting")))
            }
            "editor_get_context" => {
                let document = doc(editor)?;
                let cells = if let Some(id) = a["refresh_context_ref"].as_str() {
                    let old = self
                        .contexts
                        .iter()
                        .find(|c| c.client == *client && c.id == id)
                        .context("Context expired; supply scope explicitly")?;
                    ensure!(
                        old.document == document.id,
                        "Cannot refresh a scope from a different document"
                    );
                    ensure!(
                        old.candidate.is_none(),
                        "Use candidate={{plan_id,generation:1}} to read a candidate context"
                    );
                    for &cell in &old.cells {
                        document.check_cell(cell)?;
                    }
                    old.cells.clone()
                } else {
                    scope_cells(editor, a.get("scope"))?
                };
                Ok(self.freeze(client, editor, scene, cells))
            }
            "map_inspect" => {
                let document = doc(editor)?;
                let c = self.context(client, arg(a, "context_ref")?, document, scene)?;
                let request: ra2_map_mcp::domains::MapInspect = serde_json::from_value(a.clone())?;
                if request.candidate.is_some() {
                    self.inspect_candidate(client, &request, editor, scene)
                } else {
                    Ok(inspect(document, scene, &c.cells, request.offset as usize))
                }
            }
            "plan_create" => {
                let request: Create = serde_json::from_value(a.clone())?;
                let document = doc(editor)?;
                let c = self.context(client, &request.context_ref, document, scene)?;
                ensure!(
                    !c.cells.is_empty(),
                    "Select a region in the editor, or pass scope.rectangle to editor_get_context"
                );
                ensure!(
                    !request.operations.is_empty() && request.operations.len() <= 16,
                    "Use 1..16 operations"
                );
                let mut scratch = document.fork();
                let slots = run(&mut scratch, scene, &c.cells, &request.operations, None)?;
                let changes = diff(document, &scratch);
                let plan = Plan {
                    id: identity("plan"),
                    client: client.clone(),
                    context_id: request.context_ref.clone(),
                    document: document.id,
                    revision: document.edit_revision(),
                    resources: c.resources,
                    cells: c.cells,
                    operations: request.operations,
                    slots,
                    products: changes.clone(),
                    changes,
                    applied: false,
                    discarded: false,
                    transaction: None,
                    superseded: false,
                    parent: None,
                    ancestors: Vec::new(),
                    included: false,
                    results: Vec::new(),
                    tunnel_completions: Vec::new(),
                    terrain_path_completions: Vec::new(),
                    label: request
                        .label
                        .map(HistoryName::Verbatim)
                        .unwrap_or(DEFAULT_EDIT_NAME),
                };
                self.finish(plan, request.mode, &request.request_id, editor, scene)
            }
            "plan_revise" => {
                let request: Revise = serde_json::from_value(a.clone())?;
                let document = doc(editor)?;
                let c = self.context(client, &request.context_ref, document, scene)?;
                let old = self.plan(client, &request.basis_ref)?.clone();
                ensure!(
                    old.document == document.id
                        && old.resources == c.resources
                        && !old.superseded
                        && !old.discarded,
                    "Basis belongs to an expired map or was superseded; use latest basis_ref"
                );
                ensure!(
                    old.cells == c.cells,
                    "Revision must use the same frozen scope"
                );
                ensure!(
                    old.operations.len() == 1 && request.count <= 1000,
                    "Count revision supports one scatter or resource operation, count <=1000"
                );
                let mut operations = old.operations.clone();
                match &mut operations[0] {
                    Operation::Scatter { count, .. } | Operation::Resources { count, .. } => {
                        *count = request.count
                    }
                    _ => bail!("Only scatter/resources support count revision"),
                }
                let mut clean = document.fork();
                if old.applied {
                    for change in &old.products {
                        ensure!(
                            document.value(&change.target) == change.after,
                            "An earlier product was manually changed or undone; inspect before revising"
                        );
                    }
                    for change in old.products.iter().rev() {
                        clean.set(change.target.clone(), change.before.clone())?;
                    }
                } else {
                    ensure!(
                        old.revision == document.edit_revision(),
                        "Candidate is stale; create a new plan"
                    );
                }
                let mut desired = clean.fork();
                run(&mut desired, scene, &c.cells, &operations, Some(&old.slots))?;
                // Retain physical IDs and keys for unchanged objects when count changes.
                let added: Vec<_> = desired
                    .record_iter()
                    .filter(|(id, _)| clean.record(*id).is_none())
                    .map(|(id, r)| (id, r.clone()))
                    .collect();
                let reusable: Vec<_> = old
                    .products
                    .iter()
                    .filter_map(|d| match (&d.target, &d.after) {
                        (Target::Record(id), Some(Value::Record(r))) if d.before.is_none() => {
                            Some((*id, r.clone()))
                        }
                        _ => None,
                    })
                    .collect();
                let mut reused = Vec::new();
                for (id, r) in added {
                    if let Some((old_id, old_r)) = reusable.iter().find(|(_, v)| {
                        v.section == r.section && v.type_id() == r.type_id() && v.cell() == r.cell()
                    }) {
                        desired.set(Target::Record(id), None)?;
                        reused.push((*old_id, old_r.clone()));
                    }
                }
                for (id, r) in reused {
                    desired.set(Target::Record(id), Some(Value::Record(r)))?;
                }
                let plan = Plan {
                    id: identity("plan"),
                    client: client.clone(),
                    context_id: request.context_ref.clone(),
                    document: document.id,
                    revision: document.edit_revision(),
                    resources: c.resources,
                    cells: c.cells,
                    operations,
                    slots: old.slots,
                    changes: diff(document, &desired),
                    products: diff(&clean, &desired),
                    applied: false,
                    discarded: false,
                    transaction: None,
                    superseded: false,
                    parent: Some(old.id),
                    ancestors: Vec::new(),
                    included: false,
                    results: Vec::new(),
                    tunnel_completions: Vec::new(),
                    terrain_path_completions: Vec::new(),
                    label: old.label,
                };
                self.finish(plan, request.mode, &request.request_id, editor, scene)
            }
            "edit_apply" => {
                let request: ra2_map_mcp::contracts::EditApply = serde_json::from_value(a.clone())?;
                ensure!(request.generation == 1, "Candidate generation mismatch");
                let plan = self.plan(client, &request.plan_id)?.clone();
                if plan.included {
                    return Ok(self.plan_status(client, &plan.id, editor.document(), Some(scene)));
                }
                ensure!(
                    !plan.superseded && !plan.discarded,
                    "Candidate was discarded or superseded"
                );
                if plan.applied {
                    return Ok(self.plan_status(client, &plan.id, editor.document(), Some(scene)));
                }
                self.finish(plan, Mode::Apply, &request.request_id, editor, scene)
            }
            "edit_discard" => {
                let request: ra2_map_mcp::contracts::EditDiscard =
                    serde_json::from_value(a.clone())?;
                ensure!(request.generation == 1, "Candidate generation mismatch");
                let plan = self.plan(client, &request.plan_id)?;
                if !plan.applied && !plan.included {
                    self.plans
                        .iter_mut()
                        .find(|p| p.id == request.plan_id)
                        .unwrap()
                        .discarded = true;
                }
                Ok(self.plan_status(client, &request.plan_id, editor.document(), Some(scene)))
            }
            "plan_apply" => {
                let document = doc(editor)?;
                let c = self.context(client, arg(a, "context_ref")?, document, scene)?;
                let plan = self.plan(client, arg(a, "candidate_ref")?)?.clone();
                ensure!(
                    plan.cells == c.cells,
                    "Candidate must use its original frozen scope"
                );
                ensure!(
                    !plan.applied && !plan.superseded && !plan.discarded,
                    "Candidate already applied or superseded"
                );
                self.finish(plan, Mode::Apply, arg(a, "request_id")?, editor, scene)
            }
            "plan_discard" => {
                let id = arg(a, "ref")?;
                let plan = self.plan(client, id)?;
                ensure!(!plan.applied, "Applied work requires explicit history_step");
                self.plans
                    .iter_mut()
                    .find(|p| p.id == id)
                    .unwrap()
                    .discarded = true;
                Ok(json!({"discarded":id}))
            }
            "plan_status" => {
                Ok(self.plan_status(client, arg(a, "ref")?, editor.document(), Some(scene)))
            }
            "history_step" => {
                let document = doc(editor)?;
                use ra2_map_mcp::contracts::{HistoryDirection, HistoryStep};
                let request: HistoryStep = serde::Deserialize::deserialize(a)?;
                let c = self.context(client, &request.context_ref, document, scene)?;
                let redo = matches!(request.direction, HistoryDirection::Redo);
                ensure!(
                    document.history_token(redo).as_deref()
                        == Some(request.expected_token.as_str()),
                    "History changed; obtain current context before undo/redo"
                );
                ensure!(
                    !editor.saving
                        && (!editor.gesture_active() || editor.terrain_path_candidate_allowed())
                        && editor.check_property_draft(),
                    "Finish the active edit first"
                );
                // Explicit history requests consume the validated token as well as
                // cancelling the deferred path, through the shared GUI cancellation.
                if editor.terrain_path_candidate_allowed() {
                    editor.cancel_active(scene);
                }
                editor.history(redo, scene);
                Ok(self.freeze(client, editor, scene, c.cells))
            }
            _ => bail!("Unsupported editor tool"),
        }
    }
    fn plan(&self, client: &str, id: &str) -> Result<&Plan> {
        self.plans
            .iter()
            .find(|p| p.id == id && p.client == client)
            .context("Plan expired or belongs to another client")
    }
    #[allow(clippy::too_many_arguments)]
    fn prepare_domain<T>(
        &mut self,
        call: &Call,
        request: ra2_map_mcp::domains::EditRequest<T>,
        editor: &mut Editor,
        scene: &MapScene,
        path_completion: Option<crate::editing::TerrainPathCompletion>,
        edit: impl FnOnce(
            &mut MapDocument,
            &MapScene,
            &[T],
            &BTreeSet<Cell>,
            &[Json],
        ) -> Result<Vec<Json>>,
    ) -> Result<Json> {
        ensure!(
            !request.operations.is_empty() && request.operations.len() <= 64,
            "Use 1..64 domain operations"
        );
        let document = doc(editor)?;
        let context = self.context(&call.client, &request.context_id, document, scene)?;
        if editor.gesture_active() {
            let inherited = request.parent.as_ref().is_some_and(|parent| {
                self.plan(&call.client, &parent.plan_id)
                    .is_ok_and(|plan| !plan.terrain_path_completions.is_empty())
            });
            ensure!(
                editor.terrain_path_candidate_allowed() && (path_completion.is_some() || inherited),
                "Only an explicitly bound terrain path candidate may edit while its deferred draft is active"
            );
        }
        let completion = if call.tool == "terrain_edit" {
            let operations: Vec<ra2_map_mcp::spatial::TerrainOperation> =
                serde_json::from_value(call.arguments["operations"].clone())?;
            let draft = editor.tunnel_draft();
            let captured = operations
                .iter()
                .enumerate()
                .map(|(index, op)| {
                    draft
                        .capture_completion(document, op)
                        .map(|token| token.map(|token| (index, token)))
                })
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            ensure!(
                captured.len() <= 1,
                "Bind at most one source tunnel draft per candidate"
            );
            captured.into_iter().next()
        } else {
            None
        };
        let mut scratch = document.fork();
        let mut ancestors = Vec::new();
        let mut results = Vec::new();
        let mut inherited_scope = BTreeSet::new();
        let mut tunnel_completions = Vec::new();
        let mut terrain_path_completions = Vec::new();
        if let Some(parent) = request.parent {
            ensure!(parent.generation == 1, "Parent generation mismatch");
            ensure!(
                self.candidate_current(&call.client, &parent.plan_id, Some(document), Some(scene)),
                "Parent is stale, committed or discarded"
            );
            let parent = self.plan(&call.client, &parent.plan_id)?;

            ensure!(
                parent.ancestors.len() < 16,
                "Candidate chain exceeds 16 ancestors"
            );
            let ids = set_changes(&mut scratch, &parent.changes)?;
            inherited_scope = parent.cells.clone();
            ancestors = parent.ancestors.clone();
            ancestors.push(parent.id.clone());
            results = parent.results.clone();
            tunnel_completions = parent.tunnel_completions.clone();
            terrain_path_completions = parent.terrain_path_completions.clone();
            remap_results(&mut results, &ids);
        }
        let before_operations = scratch.fork();
        let edited = edit(
            &mut scratch,
            scene,
            &request.operations,
            &context.cells,
            &results,
        )?;
        if let Some((index, mut completion)) = completion {
            completion.bind_result(&edited[index])?;
            tunnel_completions.push(completion);
        }
        if let Some(completion) = path_completion {
            terrain_path_completions.push(completion);
        }
        results.extend(edited);
        // Snapshot serialization catches invalid physical records before a candidate is retained.
        scratch.snapshot().bytes()?;
        let changes = diff(document, &scratch);
        let additions = diff(&before_operations, &scratch);
        let mut cells = if matches!(
            call.tool.as_str(),
            "objects_edit" | "terrain_edit" | "region_edit"
        ) {
            spatial::guard(
                &before_operations,
                scene,
                &additions,
                &context.cells,
                request.scope_policy,
                request.protection_policy,
            )?
        } else {
            context.cells
        };
        cells.extend(inherited_scope);
        let plan = Plan {
            id: identity("plan"),
            client: call.client.clone(),
            context_id: request.context_id.clone(),
            document: document.id,
            revision: document.edit_revision(),
            resources: context.resources,
            cells,
            operations: Vec::new(),
            slots: Vec::new(),
            products: changes.clone(),
            changes,
            applied: false,
            discarded: false,
            transaction: None,
            superseded: false,
            parent: None,
            ancestors,
            included: false,
            results,
            tunnel_completions,
            terrain_path_completions,
            label: HistoryName::Verbatim(
                request
                    .label
                    .unwrap_or_else(|| format!("Agent {}", call.tool)),
            ),
        };
        self.finish(plan, request.mode, &request.request_id, editor, scene)
    }
    fn finish(
        &mut self,
        mut plan: Plan,
        mode: Mode,
        request: &str,
        editor: &mut Editor,
        scene: &MapScene,
    ) -> Result<Json> {
        let document = doc(editor)?;
        if (self
            .plans
            .iter()
            .filter(|p| p.client == plan.client)
            .count()
            >= MAX_PLANS
            || self.plans.len() >= MAX_PLANS * CLIENT_QUOTAS)
            && !self.plans.iter().any(|p| p.id == plan.id)
        {
            if let Some(index) = self.plans.iter().position(|p| {
                p.client == plan.client
                    && (p.applied
                        || p.discarded
                        || p.superseded
                        || p.included
                        || p.document != document.id
                        || p.revision != document.edit_revision()
                        || p.resources != scene.revision.id())
            }) {
                self.plans.remove(index);
            } else {
                bail!("Candidate limit reached; apply or discard a retained plan first");
            }
        }
        ensure!(
            plan.document == document.id
                && plan.revision == document.edit_revision()
                && plan.resources == scene.revision.id(),
            "Candidate is stale; obtain context and prepare again"
        );
        if let Some(parent) = &plan.parent {
            ensure!(
                !self.plan(&plan.client, parent)?.superseded,
                "Basis superseded; use latest basis_ref"
            );
        }
        for ancestor in &plan.ancestors {
            let ancestor = self.plan(&plan.client, ancestor)?;
            ensure!(
                !ancestor.applied
                    && !ancestor.discarded
                    && !ancestor.superseded
                    && !ancestor.included,
                "Ancestor candidate is no longer available"
            );
        }
        let changed = plan.changes.len();
        let mut completed_tunnels = Vec::new();
        let mut completed_terrain_paths = Vec::new();
        if matches!(mode, Mode::Apply) {
            ensure!(
                (!editor.gesture_active()
                    || !plan.terrain_path_completions.is_empty()
                        && editor.terrain_path_candidate_allowed())
                    && editor.check_property_draft()
                    && !editor.structural_refresh_pending(),
                "Finish the active editor operation first"
            );
            let unchanged_paths = plan
                .terrain_path_completions
                .iter()
                .map(|completion| completion.unchanged(editor, scene))
                .collect::<Vec<_>>();
            let ids = if plan.terrain_path_completions.is_empty() {
                editor.edit_document(scene, plan.label.clone(), |document| {
                    set_changes(document, &plan.changes)
                })?
            } else {
                editor.edit_document_with_terrain_path(scene, plan.label.clone(), |document| {
                    set_changes(document, &plan.changes)
                })?
            };
            for (completion, unchanged) in plan.terrain_path_completions.iter().zip(unchanged_paths)
            {
                completed_terrain_paths.push(completion.complete(editor, unchanged));
            }
            for completion in &plan.tunnel_completions {
                completed_tunnels.push(editor.complete_tunnel_draft(completion));
            }
            remap(&mut plan.products, &ids, doc(editor)?);
            remap_results(&mut plan.results, &ids);
            plan.applied = true;
            plan.transaction = (changed > 0)
                .then(|| doc(editor).unwrap().history_token(false))
                .flatten();
            for ancestor in &plan.ancestors {
                let ancestor = self.plans.iter_mut().find(|p| p.id == *ancestor).unwrap();
                ancestor.included = true;
                ancestor.transaction = plan.transaction.clone();
                remap_results(&mut ancestor.results, &ids);
            }
            if let Some(parent) = &plan.parent
                && let Some(p) = self.plans.iter_mut().find(|p| p.id == *parent)
            {
                p.superseded = true;
            }
        }
        let mut result = ra2_map_mcp::output::value(ra2_map_mcp::output::EditReceipt {
            request_id: request.into(),
            job_ref: request.into(),
            basis_ref: plan.id.clone(),
            candidate_ref: (!plan.applied).then(|| plan.id.clone()),
            plan_id: plan.id.clone(),
            generation: 1,
            applied: plan.applied,
            changed_targets: changed,
            placed: plan
                .operations
                .iter()
                .enumerate()
                .map(|(i, o)| match o {
                    Operation::Scatter { count, .. } | Operation::Resources { count, .. } => {
                        usize::from(*count).min(plan.slots[i].len())
                    }
                    _ => 0,
                })
                .sum(),
            preview_status: ra2_map_mcp::output::ImageState::NotRequested,
            transaction_ref: if plan.applied && changed > 0 {
                doc(editor)?.history_token(false)
            } else {
                None
            },
            results: plan.results.clone(),
            ancestors: plan.ancestors.clone(),
        });
        if !completed_tunnels.is_empty() {
            result["tunnel_draft_completion"] = json!(completed_tunnels);
        }
        if !completed_terrain_paths.is_empty() {
            result["terrain_path_draft_completion"] = json!(completed_terrain_paths);
        }
        result["context"] = if plan.applied {
            self.freeze(&plan.client, editor, scene, plan.cells.clone())
        } else {
            self.freeze_candidate(&plan.client, editor, scene, plan.cells.clone(), &plan.id)
        };
        if !plan.cells.is_empty() && plan.cells.len() <= MAX_SCOPE {
            let rectangle = result["context"]["scope"]["bounds"].clone();
            let bounds: [[u16; 2]; 2] = serde_json::from_value(rectangle.clone())?;
            let area = usize::from(bounds[1][0] - bounds[0][0] + 1)
                * usize::from(bounds[1][1] - bounds[0][1] + 1);
            if area <= MAX_SCOPE {
                let mut arguments =
                    json!({"context_id":result["context"]["context_ref"],"rectangle":rectangle});
                if !plan.applied {
                    arguments["candidate"] = json!({"plan_id":plan.id,"generation":1});
                }
                result["image_query"] = json!({"tool":"editor_image","arguments":arguments});
            }
        }
        self.plans.retain(|p| p.id != plan.id);
        self.plans.push_back(plan);
        Ok(result)
    }
    pub fn image(
        &self,
        client: &str,
        request: &ra2_map_mcp::contracts::EditorImage,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<Picture> {
        let context = self.context(client, &request.context_id, doc(editor)?, scene)?;
        if let Some(candidate) = &request.candidate {
            ensure!(candidate.generation == 1, "Candidate generation mismatch");
        }
        let candidate = request
            .candidate
            .as_ref()
            .map(|c| c.plan_id.as_str())
            .or(context.candidate.as_deref());
        if let Some(bound) = context.candidate.as_deref() {
            ensure!(
                candidate == Some(bound),
                "Image context belongs to another candidate"
            );
        }
        let [a, b] = request.rectangle;
        let min = [a[0].min(b[0]), a[1].min(b[1])];
        let max = [a[0].max(b[0]), a[1].max(b[1])];
        ensure!(
            max.iter().all(|v| *v < 1024),
            "Image logical coordinates must be in 0..1023"
        );
        ensure!(
            (usize::from(max[0] - min[0]) + 1) * (usize::from(max[1] - min[1]) + 1) <= MAX_SCOPE,
            "Image exceeds 4096 cells; choose a smaller rectangle"
        );
        let cells: BTreeSet<_> = context
            .cells
            .iter()
            .copied()
            .filter(|at| at[0] >= min[0] && at[0] <= max[0] && at[1] >= min[1] && at[1] <= max[1])
            .collect();
        ensure!(
            !cells.is_empty(),
            "Image rectangle does not intersect its context scope"
        );
        let document = doc(editor)?;
        let bytes = if let Some(id) = candidate {
            let plan = self.plan(client, id)?;
            ensure!(
                self.candidate_current(client, id, Some(document), Some(scene)),
                "Candidate is stale, committed or discarded"
            );
            ensure!(
                plan.context_id == request.context_id || context.candidate.as_deref() == Some(id),
                "Candidate is bound to another context or scope"
            );
            let mut scratch = document.fork();
            set_changes(&mut scratch, &plan.changes)?;
            scratch.snapshot().bytes()?
        } else {
            document.snapshot().bytes()?
        };
        Ok(Picture {
            bytes,
            cells,
            resources: context.resources,
        })
    }
    pub fn picture(
        &self,
        client: &str,
        context: &str,
        candidate: Option<&str>,
        editor: &Editor,
        scene: &MapScene,
    ) -> Result<Picture> {
        let document = doc(editor)?;
        let c = self.context(client, context, document, scene)?;
        ensure!(!c.cells.is_empty(), "Select a region for a bounded image");
        ensure!(
            c.cells.len() <= MAX_SCOPE,
            "Image exceeds 4096 cells; capture a bounded image scope"
        );
        let bytes = if let Some(id) = candidate {
            let plan = self.plan(client, id)?;
            ensure!(
                self.candidate_current(client, id, Some(document), Some(scene))
                    && plan.resources == c.resources
                    && (plan.context_id == context || c.candidate.as_deref() == Some(id)),
                "Candidate is stale"
            );
            let mut scratch = document.fork();
            set_changes(&mut scratch, &plan.changes)?;
            scratch.snapshot().bytes()?
        } else {
            document.snapshot().bytes()?
        };
        Ok(Picture {
            bytes,
            cells: c.cells,
            resources: c.resources,
        })
    }
}

fn inspect(
    document: &MapDocument,
    scene: &MapScene,
    cells: &BTreeSet<Cell>,
    offset: usize,
) -> Json {
    let protection = inspection_protection(document, scene);
    // One stable stream keeps multi-cell objects unique and offsets consistent
    // across local objects, read-only includes and terrain cells.
    let mut page = document
        .record_iter()
        .map(|(id, r)| (id, r, false))
        .chain(scene.included_record_entries().map(|(id, r)| (id, r, true)))
        .filter_map(|(id, r, included)| {
            let (footprint, error) = inspection_footprint(scene, r);
            (r.cell().is_some_and(|at| cells.contains(&at))
                || footprint.iter().any(|at| cells.contains(at)))
            .then_some((Some((id, r, included, footprint, error)), None))
        })
        .chain(cells.iter().map(|&at| (None, Some(at))))
        .skip(offset)
        .take(101)
        .collect::<Vec<_>>();
    let next = (page.len() > 100).then_some(offset.saturating_add(100));
    page.truncate(100);
    let items = page
        .into_iter()
        .map(|(record, at)| {
            if let Some((id, r, included, footprint, error)) = record {
                let mission_reason_count = footprint
                    .iter()
                    .filter_map(|at| protection.get(at))
                    .map(Vec::len)
                    .sum::<usize>();
                let mut reasons = footprint
                    .iter()
                    .filter_map(|at| protection.get(at))
                    .flatten()
                    .take(16 - usize::from(included))
                    .cloned()
                    .collect::<Vec<_>>();
                let mission_protected = mission_reason_count != 0;
                if included {
                    reasons.push(json!({"code":"included_read_only","source":"resolved_include"}));
                }
                let fields = r.fields();
                json!({
                    "object_id":if included {format!("included:{id}")} else {id.to_string()},
                    "object_ref":(!included).then_some(id),
                    "section":r.section,"type_id":r.type_id(),"cell":r.cell(),
                    "footprint":footprint,
                    "footprint_in_scope":footprint.iter().filter(|at|cells.contains(*at)).collect::<Vec<_>>(),
                    "footprint_complete":error.is_none(),"footprint_error":error,
                    "subcell":(r.section=="Infantry").then(||fields.get(5).and_then(|v|v.parse::<u8>().ok())).flatten(),
                    "on_bridge":ra2_map_scene::visual::object_on_bridge(r),
                    "included":included,"writable":!included,"read_only":included,
                    "source":if included {"resolved_include"} else {"current_document"},
                    "mission_protected":mission_protected,"protection_reasons":reasons,
                    "protection_reason_count":mission_reason_count+usize::from(included),
                    "protection_reasons_truncated":mission_reason_count+usize::from(included)>reasons.len()
                })
            } else {
                let at = at.unwrap();
                let all_reasons = protection.get(&at).map(Vec::as_slice).unwrap_or_default();
                let reasons = all_reasons.iter().take(16).collect::<Vec<_>>();
                json!({"cell":at,"terrain":terrain_tools::value(document,scene,at),"overlay":document.overlay(at),
                    "mission_protected":!all_reasons.is_empty(),"protection_reasons":reasons,
                    "protection_reason_count":all_reasons.len(),"protection_reasons_truncated":all_reasons.len()>reasons.len()})
            }
        })
        .collect::<Vec<_>>();
    json!({"items":items,"next_offset":next})
}

fn inspection_footprint(scene: &MapScene, record: &Record) -> (Vec<Cell>, Option<String>) {
    let (cells, error) = match footprint(scene, record) {
        Ok(cells) => (cells, None),
        Err(error) => (record.cell().into_iter().collect(), Some(error.to_string())),
    };
    // Malformed or repeated metadata must not duplicate an object or its reasons.
    (
        cells
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        error,
    )
}

/// Explain the same local mission cells guarded by PreserveMission. Included
/// records have separate read-only identity; AllowMission cannot make them writable.
pub(crate) fn inspection_protection(
    document: &MapDocument,
    scene: &MapScene,
) -> BTreeMap<Cell, Vec<Json>> {
    use ra2_map_document::{mission, startup_owner};
    let mut protected = BTreeMap::<Cell, Vec<Json>>::new();
    for (_, key, value) in document.ini_entries("CellTags") {
        if let Some(at) = mission::cell_at(document, &key) {
            protected.entry(at).or_default().push(json!({
                "code":"mission_cell_tag","cell":at,"tag":String::from_utf8_lossy(&value).chars().take(256).collect::<String>(),
                "tag_truncated":String::from_utf8_lossy(&value).chars().count()>256,
                "source":"current_document","required_policy":"allow_mission"
            }));
        }
    }
    for (id, record) in document.record_iter() {
        let fields = record.fields();
        let tag = startup_owner::tag_column(&record.section)
            .and_then(|index| fields.get(index))
            .filter(|tag| {
                !tag.is_empty()
                    && !tag.eq_ignore_ascii_case("none")
                    && !tag.eq_ignore_ascii_case("<none>")
            });
        let waypoint = record.section == "Waypoints";
        if !waypoint && tag.is_none() {
            continue;
        }
        for at in inspection_footprint(scene, record).0 {
            protected.entry(at).or_default().push(json!({
                "code":if waypoint {"mission_waypoint"} else {"mission_object_tag"},
                "cell":at,"object_id":id.to_string(),"tag":tag.map(|tag|tag.chars().take(256).collect::<String>()),
                "tag_truncated":tag.is_some_and(|tag|tag.chars().count()>256),
                "waypoint":waypoint.then_some(&record.key),
                "source":"current_document","required_policy":"allow_mission"
            }));
        }
    }
    protected
}

fn tree_types(scene: &MapScene) -> Vec<String> {
    scene
        .catalog
        .object_types
        .get("Terrain")
        .into_iter()
        .flatten()
        .filter(|id| {
            scene
                .catalog
                .radar
                .terrain
                .get(&id.to_ascii_uppercase())
                .is_some_and(|kind| {
                    (kind.is_flammable || id.to_ascii_uppercase().starts_with("TREE"))
                        && !kind.spawns_tiberium
                        && !kind.is_veinhole
                })
                && !scene
                    .catalog
                    .rules
                    .section_or_empty(id)
                    .read_bool("IsARock", false)
                && has_sprite(scene, "Terrain", id)
        })
        .cloned()
        .collect()
}
fn has_sprite(scene: &MapScene, section: &str, id: &str) -> bool {
    // A registered type with no actual image must not be offered for placement.
    scene
        .sprites
        .get(section, id)
        .is_some_and(|v| v.image.is_some())
}
fn footprint(scene: &MapScene, r: &Record) -> Result<Vec<Cell>> {
    if r.section != "Terrain" {
        return placement::footprint(scene, r);
    }
    let at = r.cell().context("Invalid object coordinate")?;
    let kind = scene
        .catalog
        .radar
        .terrain
        .get(&r.type_id().to_ascii_uppercase())
        .context("Terrain footprint metadata missing")?;
    kind.occupied_cell_offsets()?
        .into_iter()
        .map(|(dx, dy)| {
            Ok([
                at[0]
                    .checked_add_signed(dx)
                    .context("Footprint out of range")?,
                at[1]
                    .checked_add_signed(dy)
                    .context("Footprint out of range")?,
            ])
        })
        .collect()
}
fn occupied(document: &MapDocument, scene: &MapScene) -> BTreeSet<Cell> {
    let mut cells: BTreeSet<_> = document
        .record_iter()
        .map(|(_, r)| r)
        .chain(scene.included_records())
        .flat_map(|r| footprint(scene, r).unwrap_or_else(|_| r.cell().into_iter().collect()))
        .collect();
    for (_, key, _) in document.ini_entries("CellTags") {
        if let Some(at) = ra2_map_document::mission::cell_at(document, &key) {
            cells.insert(at);
        }
    }
    cells
}
fn hash(seed: u64, at: Cell) -> u64 {
    let mut n = seed ^ (u64::from(at[0]) << 32) ^ u64::from(at[1]);
    n = n.wrapping_add(0x9e3779b97f4a7c15);
    n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
    n ^ (n >> 31)
}
fn run(
    document: &mut MapDocument,
    scene: &MapScene,
    cells: &BTreeSet<Cell>,
    operations: &[Operation],
    reuse: Option<&[Vec<(Cell, String)>]>,
) -> Result<Vec<Vec<(Cell, String)>>> {
    let mut layouts = Vec::new();
    for (index, op) in operations.iter().enumerate() {
        let mut slots = Vec::new();
        match op {
            Operation::Scatter {
                section,
                types,
                count,
                seed,
                spacing,
                avoid,
            } => {
                ensure!(
                    matches!(section.as_str(), "Terrain" | "Smudge")
                        && *count <= 1000
                        && (1..=32).contains(spacing)
                        && avoid.len() <= MAX_SCOPE,
                    "Unsupported scatter options"
                );
                let types = if types.is_empty() {
                    ensure!(
                        section == "Terrain",
                        "Smudge requires explicit real type IDs"
                    );
                    tree_types(scene).into_iter().take(4).collect()
                } else {
                    types.clone()
                };
                ensure!(
                    !types.is_empty() && types.len() <= 32,
                    "No available scatter assets; search assets first"
                );
                for id in &types {
                    ensure!(
                        scene
                            .catalog
                            .object_types
                            .get(section)
                            .is_some_and(|v| v.contains(id))
                            && has_sprite(scene, section, id),
                        "Unavailable asset: {id}"
                    );
                }
                let mut template_doc = document.fork();
                let mut templates = BTreeMap::new();
                for id in &types {
                    let rid = template_doc.add_record(
                        section,
                        *cells.first().context("Empty scope")?,
                        "Neutral",
                        id,
                    )?;
                    templates.insert(id.clone(), template_doc.record(rid).unwrap().clone());
                }
                let taken = occupied(document, scene);
                if let Some(reuse) = reuse {
                    slots = reuse[index].clone();
                } else {
                    let mut order: Vec<_> = cells.iter().copied().collect();
                    order.sort_by_key(|&at| (hash(*seed, at), at));
                    let mut used = taken.clone();
                    for at in order {
                        if avoid.contains(&at)
                            || slots.iter().any(|(p, _)| {
                                p[0].abs_diff(at[0]).max(p[1].abs_diff(at[1])) < *spacing
                            })
                        {
                            continue;
                        }
                        let id = types
                            [(hash(seed.wrapping_add(1), at) % types.len() as u64) as usize]
                            .clone();
                        let r = templates[&id].moved(at)?;
                        let area = footprint(scene, &r)?;
                        if area.iter().all(|p| {
                            cells.contains(p)
                                && !used.contains(p)
                                && !avoid.contains(p)
                                && document.overlay(*p).0 == NO_OVERLAY_ID
                                && fill_tools::paintable(
                                    scene,
                                    terrain_tools::value(document, scene, *p),
                                )
                        }) {
                            used.extend(area);
                            slots.push((at, id));
                            if slots.len() == 1000 {
                                break;
                            }
                        }
                    }
                }
                let mut used = taken;
                for (at, id) in slots.iter().take(usize::from(*count)) {
                    let rid = document.add_record(section, *at, "Neutral", id)?;
                    let area = footprint(scene, document.record(rid).unwrap())?;
                    ensure!(
                        area.iter().all(|p| cells.contains(p)
                            && !used.contains(p)
                            && document.overlay(*p).0 == NO_OVERLAY_ID
                            && fill_tools::paintable(
                                scene,
                                terrain_tools::value(document, scene, *p)
                            )),
                        "A retained scatter position is occupied or unsuitable; inspect before revising"
                    );
                    used.extend(area);
                }
            }
            Operation::Resources { gems, count, seed } => {
                ensure!(*count <= 1000, "Resource count exceeds 1000");
                let id = if *gems {
                    scene.catalog.gems
                } else {
                    scene.catalog.ore
                }
                .context("Requested resource is unavailable")?;
                let name = scene
                    .catalog
                    .overlays
                    .get(usize::from(id))
                    .context("Resource metadata unavailable")?;
                let frame = (0..=11)
                    .rev()
                    .find(|&frame| {
                        scene
                            .sprites
                            .overlay_frames
                            .contains_key(&(name.clone(), frame))
                    })
                    .context("Resource image unavailable")?;
                let taken = occupied(document, scene);
                if let Some(reuse) = reuse {
                    slots = reuse[index].clone();
                } else {
                    let mut order: Vec<_> = cells
                        .iter()
                        .copied()
                        .filter(|at| {
                            !taken.contains(at)
                                && document.overlay(*at).0 == NO_OVERLAY_ID
                                && fill_tools::paintable(
                                    scene,
                                    terrain_tools::value(document, scene, *at),
                                )
                        })
                        .collect();
                    // Form a compact patch, with deterministic variation inside each ring.
                    let center = order
                        .iter()
                        .min_by_key(|&&at| hash(*seed, at))
                        .copied()
                        .unwrap_or([0, 0]);
                    order.sort_by_key(|&at| {
                        (
                            at[0].abs_diff(center[0]).max(at[1].abs_diff(center[1])),
                            hash(*seed, at),
                            at,
                        )
                    });
                    slots = order
                        .into_iter()
                        .take(1000)
                        .map(|at| (at, String::new()))
                        .collect();
                }
                for (at, _) in slots.iter().take(usize::from(*count)) {
                    ensure!(
                        cells.contains(at)
                            && !taken.contains(at)
                            && document.overlay(*at).0 == NO_OVERLAY_ID
                            && fill_tools::paintable(
                                scene,
                                terrain_tools::value(document, scene, *at)
                            ),
                        "A retained resource position is occupied or unsuitable"
                    );
                    document.set(Target::Overlay(*at), Some(Value::Overlay(id, frame)))?;
                }
            }
            Operation::Ground { material, auto_lat } => {
                let brush = scene
                    .palette
                    .brushes
                    .iter()
                    .find(|b| b.raw == *material && fill_tools::material(scene, b).is_ok())
                    .context("Material is unavailable or not flat base ground")?;
                let taken = occupied(document, scene);
                let selected = cells
                    .iter()
                    .copied()
                    .filter(|at| !taken.contains(at) && document.overlay(*at).0 == NO_OVERLAY_ID)
                    .collect();
                let plan = fill_tools::plan(document, scene, brush, selected, *auto_lat)?;
                ensure!(
                    plan.edits.keys().all(|at| cells.contains(at)
                        && !taken.contains(at)
                        && document.overlay(*at).0 == NO_OVERLAY_ID),
                    "Automatic LAT would extend outside the frozen region or touch occupied cells; enlarge scope or use auto_lat=false"
                );
                plan.apply(document)?;
            }
            Operation::MoveObject { object_ref, at } => {
                let r = document
                    .record(*object_ref)
                    .context("Object no longer exists")?
                    .clone();
                ensure!(
                    matches!(r.section.as_str(), "Terrain" | "Smudge"),
                    "P0 move/delete supports Terrain and Smudge only"
                );
                ensure!(
                    footprint(scene, &r)?.iter().all(|at| cells.contains(at)),
                    "Source footprint outside scope"
                );
                let moved = r.moved(*at)?;
                let mut scratch = document.fork();
                scratch.set(Target::Record(*object_ref), None)?;
                let taken = occupied(&scratch, scene);
                ensure!(
                    footprint(scene, &moved)?.iter().all(|p| cells.contains(p)
                        && !taken.contains(p)
                        && document.overlay(*p).0 == NO_OVERLAY_ID
                        && fill_tools::paintable(scene, terrain_tools::value(document, scene, *p))),
                    "Destination footprint outside scope or occupied"
                );
                document.set(Target::Record(*object_ref), Some(Value::Record(moved)))?;
            }
            Operation::DeleteObject { object_ref } => {
                let r = document
                    .record(*object_ref)
                    .context("Object no longer exists")?;
                ensure!(
                    matches!(r.section.as_str(), "Terrain" | "Smudge")
                        && footprint(scene, r)?.iter().all(|at| cells.contains(at)),
                    "Only Terrain/Smudge entirely inside scope can be deleted"
                );
                document.set(Target::Record(*object_ref), None)?;
            }
        }
        layouts.push(slots);
    }
    Ok(layouts)
}

#[cfg(test)]
mod tests;
