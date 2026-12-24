//! Sparse descendants use the prepared root's scene; only publication loads another full scene.
use super::*;
use ra2_map_editing::{Editor, agent::CandidateExport};
use ra2_map_mcp::domains::PlanIdentity;

pub(super) struct Shadow {
    pub(super) editor: Editor,
    pub(super) state: Agent,
    bindings: VecDeque<(String, Option<String>)>,
}

pub(super) struct Promotion {
    pub(super) root: String,
    pub(super) source: Option<(MapInput, ra2_map_io::editor_io::Stamp, String)>,
    pub(super) loaded_source: (String, Arc<[u8]>),
    pub(super) created: bool,
    pub(super) structural: bool,
    pub(super) resource_revision: String,
    pub(super) export: CandidateExport,
    pub(super) results: Vec<Value>,
    pub(super) transaction: Option<String>,
    pub(super) finalized: bool,
}
impl Shadow {
    pub(super) fn basis(&self, context: &str) -> Option<String> {
        self.bindings
            .iter()
            .find(|(id, _)| id == context)
            .and_then(|(_, basis)| basis.clone())
    }
    fn bind(&mut self, context: &mut Value, root: &str, basis: Option<String>) {
        let Some(id) = context["context_ref"].as_str().map(str::to_owned) else {
            return;
        };
        if self.bindings.len() >= 48 {
            self.bindings.pop_front();
        }
        self.bindings.push_back((id, basis.clone()));
        context["planning_document_id"] = context["document_id"].clone();
        context["document_id"] = Value::Null;
        context["kind"] = json!("candidate");
        context["root_plan_id"] = json!(root);
        context["candidate"] = json!({"plan_id":basis.as_deref().unwrap_or(root),"generation":1});
        context["undo_token"] = Value::Null;
        context["redo_token"] = Value::Null;
    }
}
impl Documents {
    pub(super) fn invalidate_roots(&mut self, view: &MapView) {
        let baseline = Baseline::current(view);
        for plan in &mut self.plans {
            if plan.promotion.is_some()
                || !matches!(plan.status, "preparing" | "ready" | "validating")
                || plan.baseline == baseline
            {
                continue;
            }
            plan.status = "stale";
            plan.stage = "Source document changed; prepare a new candidate";
            plan.loader = None;
            plan.prepared = None;
            plan.validation = None;
            plan.recovery_read = None;
            plan.structure_read = None;
            if let Some(structure) = &mut plan.structure {
                structure.release();
            }
            let result = Self::describe(plan, view);
            self.completed.push((plan.request.clone(), result.clone()));
            if let Some(call) = plan.application.take() {
                self.completed.push((call, result));
            }
        }
    }
    pub(super) fn release_terminal_shadows(&mut self, view: &MapView) {
        let baseline = Baseline::current(view);
        for plan in &mut self.plans {
            if (!matches!(plan.status, "ready" | "preparing" | "validating")
                || plan.baseline != baseline)
                && let Some(shadow) = plan.shadow.as_mut()
            {
                shadow.editor.release_candidate_resources();
            }
        }
    }
    pub(super) fn query_nested(&mut self, call: &Call, view: &MapView) -> Result<Value> {
        let id = call.arguments["candidate"]["plan_id"]
            .as_str()
            .context("Missing candidate")?;
        ensure!(
            call.arguments["candidate"]["generation"] == 1,
            "Candidate generation mismatch"
        );
        let index = self
            .shadow_root(&call.client, id)
            .context("Unknown candidate")?;
        let root = &mut self.plans[index];
        Self::root_ready(root, view)?;
        let context = call.arguments["context_id"]
            .as_str()
            .context("Missing context")?;
        let shadow = root.shadow.as_mut().unwrap();
        let scene = root.prepared.as_ref().unwrap().result.as_ref().unwrap();
        let mut inner = call.clone();
        if !shadow.state.owns_context(&call.client, context) {
            ensure!(
                root.request.arguments["context_id"] == context,
                "Use the root's original application context or its own candidate context"
            );
            let captured = shadow.state.handle(
                &Call {
                    client: call.client.clone(),
                    tool: "editor_get_context".into(),
                    arguments: json!({"scope":{"kind":"document"}}),
                },
                &mut shadow.editor,
                scene,
            );
            ensure!(
                captured.get("error").is_none(),
                "Could not capture candidate query context"
            );
            inner.arguments["context_id"] = captured["context_ref"].clone();
        }
        let mut result = shadow.state.handle(&inner, &mut shadow.editor, scene);
        if result.get("error").is_none() {
            result["document_id"] = Value::Null;
            result["source"] = json!("exact_candidate");
            result["root_plan_id"] = json!(root.id);
        }
        Ok(result)
    }
    pub(super) fn shadow_root(&self, client: &str, id: &str) -> Option<usize> {
        self.plans.iter().position(|p| {
            p.request.client == client
                && (p.id == id
                    || p.shadow
                        .as_ref()
                        .is_some_and(|s| s.state.owns_plan(client, id)))
        })
    }
    pub(super) fn context_root(&self, client: &str, id: &str) -> Option<usize> {
        self.plans.iter().position(|p| {
            p.request.client == client
                && p.shadow
                    .as_ref()
                    .is_some_and(|s| s.state.owns_context(client, id))
        })
    }
    pub(super) fn root_ready(plan: &Candidate, view: &MapView) -> Result<()> {
        ensure!(
            plan.status == "ready" && plan.baseline == Baseline::current(view),
            "Root candidate is preparing, stale, committed or discarded; read edit_status"
        );
        Ok(())
    }
    pub(super) fn owns_nested(&self, client: &str, id: &str) -> bool {
        self.plans.iter().any(|p| {
            p.request.client == client
                && p.shadow
                    .as_ref()
                    .is_some_and(|s| s.state.owns_plan(client, id))
        })
    }
    pub(super) fn nested_job(&self, client: &str, reference: &str) -> Option<String> {
        self.plans
            .iter()
            .filter(|p| p.request.client == client)
            .find_map(|p| p.shadow.as_ref()?.state.plan_reference(client, reference))
    }
    pub(super) fn nested_status(&self, client: &str, id: &str, view: &MapView) -> Option<Value> {
        let root = &self.plans[self.shadow_root(client, id)?];
        let shadow = root.shadow.as_ref()?;
        if !shadow.state.owns_plan(client, id) {
            return None;
        }
        let scene = root.prepared.as_ref().and_then(|p| p.result.as_ref().ok());
        let mut result = shadow
            .state
            .plan_status(client, id, shadow.editor.document(), scene);
        if (root.status != "ready" || root.baseline != Baseline::current(view))
            && !matches!(
                result["status"].as_str(),
                Some("applied" | "included_in_commit" | "discarded" | "superseded")
            )
        {
            result["status"] = json!("stale");
        }
        result["planning_document_id"] = result["document_id"].clone();
        result["document_id"] = root
            .applied_document
            .as_ref()
            .map_or(Value::Null, |id| json!(id));
        result["kind"] = json!("candidate_edit");
        result["root_plan_id"] = json!(root.id);
        Some(result)
    }
    pub(super) fn discard_nested(&mut self, call: &Call, view: &MapView) -> Result<Value> {
        let request: EditDiscard = serde_json::from_value(call.arguments.clone())?;
        ensure!(request.generation == 1, "Candidate generation mismatch");
        let index = self
            .shadow_root(&call.client, &request.plan_id)
            .context("Unknown candidate")?;
        let root = &mut self.plans[index];
        let shadow = root.shadow.as_mut().context("Unknown nested candidate")?;
        let scene = root.prepared.as_ref().and_then(|p| p.result.as_ref().ok());
        shadow
            .state
            .release_job(
                &call.client,
                &request.plan_id,
                shadow.editor.document(),
                scene,
            )
            .context("Unknown nested candidate")?;
        let receipts = shadow
            .state
            .completed_receipts(&call.client, &request.plan_id);
        self.completed.extend(receipts);
        Ok(self
            .nested_status(&call.client, &request.plan_id, view)
            .unwrap())
    }
    pub(in crate::map_view::agent) fn handles_shadow(&self, call: &Call) -> bool {
        if call.tool == "editor_image" {
            return false;
        }
        if call.tool == "editor_get_context"
            && call
                .arguments
                .get("candidate")
                .is_some_and(|v| !v.is_null())
        {
            return true;
        }
        let id = call.arguments["context_id"]
            .as_str()
            .or_else(|| call.arguments["context_ref"].as_str())
            .unwrap_or("");
        self.context_root(&call.client, id).is_some()
    }
    pub(in crate::map_view::agent) fn handle_shadow(
        &mut self,
        call: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        self.handle_shadow_resolved(call, call, view, ctx)
    }
    pub(in crate::map_view::agent) fn handle_shadow_resolved(
        &mut self,
        call: &Call,
        resolved: &Call,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        if call.tool == "editor_get_context" {
            return self.capture_shadow(call, view, ctx);
        }
        let context = call.arguments["context_id"]
            .as_str()
            .or_else(|| call.arguments["context_ref"].as_str())
            .context("Missing candidate context")?;
        let index = self
            .context_root(&call.client, context)
            .context("Candidate context expired or belongs to another client")?;
        Self::root_ready(&self.plans[index], view)?;
        if call.tool == "plan_apply" {
            let id = call.arguments["candidate_ref"]
                .as_str()
                .context("Missing candidate")?
                .to_owned();
            ensure!(
                self.shadow_root(&call.client, &id) == Some(index),
                "Candidate belongs to another root context"
            );
            return self.promote(call, &id, view, ctx);
        }
        let writes = matches!(
            call.tool.as_str(),
            "map_settings_edit"
                | "mission_edit"
                | "objects_edit"
                | "terrain_edit"
                | "region_edit"
                | "map_ui_edit"
        );
        ensure!(
            writes || matches!(call.tool.as_str(), "editor_query" | "map_inspect"),
            "This command needs a published document; apply the exact candidate first"
        );
        let root = &mut self.plans[index];
        let root_id = root.id.clone();
        let scene = root
            .prepared
            .as_ref()
            .context("Prepared root scene unavailable")?
            .result
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        let shadow = root.shadow.as_mut().unwrap();
        let basis = shadow.basis(context);
        shadow
            .state
            .check_context(&call.client, context, &shadow.editor, scene)?;
        if let Some(id) = basis.as_deref() {
            ensure!(
                shadow.state.candidate_current(
                    &call.client,
                    id,
                    shadow.editor.document(),
                    Some(scene)
                ),
                "Bound candidate is stale, committed or discarded"
            );
        }
        let mut inner = resolved.clone();
        let apply = writes && inner.arguments["mode"] == "apply";
        if writes {
            inner.arguments["mode"] = json!("preview");
            if call.tool != "plan_create"
                && call.tool != "plan_revise"
                && let Some(basis) = basis.as_deref()
            {
                if let Some(parent) = inner.arguments.get("parent").filter(|p| !p.is_null()) {
                    ensure!(
                        parent["plan_id"] == basis && parent["generation"] == 1,
                        "Candidate context binds another parent; capture the intended candidate context"
                    );
                } else {
                    inner.arguments["parent"] = json!({"plan_id":basis,"generation":1});
                }
            }
        } else if call.tool == "editor_query" {
            if let Some(identity) = inner.arguments.get("candidate").filter(|v| !v.is_null()) {
                ensure!(identity["generation"] == 1, "Candidate generation mismatch");
                ensure!(
                    identity["plan_id"] == root_id
                        || identity["plan_id"]
                            .as_str()
                            .is_some_and(|id| shadow.state.owns_plan(&call.client, id)),
                    "Candidate belongs to another root context"
                );
            }
            if inner.arguments["candidate"]["plan_id"] == root_id {
                inner.arguments.as_object_mut().unwrap().remove("candidate");
            } else if inner.arguments.get("candidate").is_none_or(Value::is_null)
                && let Some(basis) = basis.as_deref()
            {
                inner.arguments["candidate"] = json!({"plan_id":basis,"generation":1});
            }
        }
        let mut result = if call.tool == "map_inspect" && basis.is_some() {
            let mut request: ra2_map_mcp::domains::MapInspect =
                serde_json::from_value(call.arguments.clone())?;
            if let Some(candidate) = request.candidate.as_ref() {
                ensure!(
                    candidate.generation == 1
                        && Some(candidate.plan_id.as_str()) == basis.as_deref(),
                    "map_inspect candidate must match the candidate bound to this context"
                );
            } else {
                request.candidate = Some(ra2_map_mcp::domains::PlanIdentity {
                    plan_id: basis.as_deref().unwrap().to_owned(),
                    generation: 1,
                });
            }
            request.context_ref = context.to_owned();
            shadow
                .state
                .inspect_candidate(&call.client, &request, &shadow.editor, scene)?
        } else {
            let mut original = call.clone();
            // Parent and preview coercion belong to candidate routing, not template resolution.
            for key in ["mode", "parent", "candidate"] {
                if let Some(value) = inner.arguments.get(key) {
                    original.arguments[key] = value.clone();
                } else {
                    original.arguments.as_object_mut().unwrap().remove(key);
                }
            }
            shadow
                .state
                .handle_resolved(&original, &inner, &mut shadow.editor, scene)
        };
        if result.get("error").is_some() {
            return Ok(result);
        }
        let id = result["plan_id"].as_str().map(str::to_owned);
        if let Some(context) = result.get_mut("context") {
            shadow.bind(context, &root_id, id.clone().or(basis));
        }
        if result.get("image_query").is_some() {
            result["image_query"]["arguments"]["context_id"] =
                result["context"]["context_ref"].clone();
        }
        result["root_plan_id"] = json!(root_id);
        result["kind"] = json!("candidate_edit");
        if call.tool == "editor_query" {
            result["document_id"] = Value::Null;
            result["source"] = json!("exact_candidate");
        }
        if result["preview_status"] == "pending" {
            result["review_kind"] = json!("document");
        }
        if apply {
            return self.promote(
                call,
                id.as_deref().context("Missing prepared descendant")?,
                view,
                ctx,
            );
        }
        Ok(result)
    }
    fn capture_shadow(
        &mut self,
        call: &Call,
        view: &MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        let identity: PlanIdentity = serde_json::from_value(call.arguments["candidate"].clone())?;
        ensure!(identity.generation == 1, "Candidate generation mismatch");
        let index = self
            .shadow_root(&call.client, &identity.plan_id)
            .context("Unknown candidate or another client")?;
        let root = &mut self.plans[index];
        Self::root_ready(root, view)?;
        let message = root
            .prepared
            .as_ref()
            .context("Close candidates have no editable map")?;
        let scene = message
            .result
            .as_ref()
            .map_err(|e| anyhow::anyhow!("{e:#}"))?;
        if root.shadow.is_none() {
            root.shadow = Some(Shadow {
                editor: view.editor.candidate_editor(
                    ctx.clone(),
                    message.directory.clone(),
                    scene,
                )?,
                state: Agent::default(),
                bindings: VecDeque::new(),
            });
        }
        let root_id = root.id.clone();
        let basis = (identity.plan_id != root_id).then_some(identity.plan_id);
        let shadow = root.shadow.as_mut().unwrap();
        let mut result = if let Some(id) = basis.as_deref() {
            shadow.state.capture_candidate_context_scoped(
                &call.client,
                &PlanIdentity {
                    plan_id: id.to_owned(),
                    generation: 1,
                },
                call.arguments.get("scope"),
                &shadow.editor,
                scene,
            )?
        } else {
            let arguments = json!({"scope":call.arguments.get("scope").cloned().unwrap_or(json!({"kind":"document"}))});
            shadow.state.handle(
                &Call {
                    client: call.client.clone(),
                    tool: "editor_get_context".into(),
                    arguments,
                },
                &mut shadow.editor,
                scene,
            )
        };
        if result.get("error").is_none() {
            shadow.bind(&mut result, &root_id, basis);
        }
        Ok(result)
    }
    pub(in crate::map_view::agent) fn shadow_picture(
        &self,
        call: &Call,
        view: &MapView,
    ) -> Option<Result<(Picture, ra2_map_assets::preview::PreviewSource, Value)>> {
        let context = call.arguments["context_id"].as_str().unwrap_or("");
        let identity = call.arguments["candidate"]["plan_id"].as_str();
        let index = identity
            .and_then(|id| self.shadow_root(&call.client, id))
            .or_else(|| self.context_root(&call.client, context))?;
        let root = &self.plans[index];
        let shadow = root.shadow.as_ref()?;
        let selected = if let Some(id) = identity {
            (id != root.id).then(|| id.to_owned())
        } else {
            shadow.basis(context)
        };
        Some((|| {
            Self::root_ready(root, view)?;
            ensure!(
                call.arguments["candidate"].is_null()
                    || call.arguments["candidate"]["generation"] == 1,
                "Candidate generation mismatch"
            );
            ensure!(
                identity.is_none_or(|id| id == root.id || shadow.state.owns_plan(&call.client, id)),
                "Candidate belongs to another root context"
            );
            let mut base = call.clone();
            base.arguments["candidate"] = json!({"plan_id":root.id,"generation":1});
            let (mut picture, source, mut result) = self.picture(&base, view)?;
            if let Some(id) = selected.as_deref() {
                picture.bytes = shadow
                    .state
                    .export_candidate(
                        &call.client,
                        id,
                        &shadow.editor,
                        root.prepared.as_ref().unwrap().result.as_ref().unwrap(),
                    )?
                    .bytes;
            }
            result["candidate_ref"] = json!(selected.as_deref().unwrap_or(&root.id));
            result["root_plan_id"] = json!(root.id);
            Ok((picture, source, result))
        })())
    }
    pub(super) fn promote(
        &mut self,
        call: &Call,
        id: &str,
        view: &mut MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        ensure!(
            !self.plans.iter().any(|p| p.id == id),
            "This candidate already has a publication attempt; query its original request or discard and create a new descendant"
        );
        let index = self
            .shadow_root(&call.client, id)
            .context("Unknown descendant candidate")?;
        let root = &self.plans[index];
        Self::root_ready(root, view)?;
        ensure!(root.id != id, "Apply the root candidate using edit_apply");
        Self::check_application(root, view)?;
        ensure!(
            !self
                .plans
                .iter()
                .any(|p| p.promotion.as_ref().is_some_and(|c| c.root == root.id)
                    && matches!(p.status, "preparing" | "ready" | "validating")),
            "This root already has an application in progress; query its original request"
        );
        let shadow = root.shadow.as_ref().unwrap();
        let message = root.prepared.as_ref().unwrap();
        let scene = message.result.as_ref().unwrap();
        let mut export = shadow
            .state
            .export_candidate(&call.client, id, &shadow.editor, scene)?;
        let bytes: Arc<[u8]> = std::mem::take(&mut export.bytes).into();
        let source = (!message.created && root.recovery.is_none() && root.structure.is_none())
            .then(|| scene.source.input.clone())
            .flatten()
            .map(|input| {
                (
                    input,
                    ra2_map_io::editor_io::Stamp::bytes(scene.source.bytes()),
                    scene.source.origin.clone(),
                )
            });
        let promotion = Promotion {
            root: root.id.clone(),
            source,
            loaded_source: (scene.source.name.clone(), scene.source.shared_bytes()),
            created: message.created,
            structural: root.structure.is_some(),
            resource_revision: scene.revision.id(),
            results: export.results.clone(),
            export,
            transaction: None,
            finalized: false,
        };
        let mut candidate = Candidate {
            id: id.into(),
            request: call.clone(),
            baseline: root.baseline.clone(),
            discard_dirty: root.discard_dirty,
            auto_apply: true,
            status: "preparing",
            error: None,
            stage: "Preparing exact candidate publication",
            loader: None,
            prepared: None,
            validation: None,
            application: None,
            applied_document: None,
            recovery_read: None,
            recovery: root.recovery.clone(),
            structure_read: None,
            structure: None,
            shadow: None,
            promotion: Some(promotion),
        };
        if let Some(structure) = root.structure.as_ref() {
            candidate.structure_read =
                Some(structure.continued(view.editor.document().unwrap(), bytes, ctx)?);
        } else {
            let loader = MapLoader::prepare(ctx.clone(), self.gpu.clone())?;
            loader.create(
                1,
                message.directory.clone(),
                scene.source.name.clone(),
                MapCreation::PreparedSnapshot {
                    bytes,
                    resources: message.resources.clone(),
                    reads_ares: Some(scene.source.reads_ares),
                },
            )?;
            candidate.loader = Some(loader);
        }
        let result = Self::describe(&candidate, view);
        self.retain(candidate);
        Ok(result)
    }
    pub(super) fn invalidate_promotions(&mut self, view: &MapView) {
        let stale = self
            .plans
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let promotion = p.promotion.as_ref()?;
                if !matches!(p.status, "preparing" | "ready" | "validating") {
                    return None;
                }
                let valid = self
                    .plans
                    .iter()
                    .find(|root| root.id == promotion.root)
                    .is_some_and(|root| {
                        root.status == "ready"
                            && root.baseline == Baseline::current(view)
                            && root.shadow.as_ref().is_some_and(|s| {
                                root.prepared
                                    .as_ref()
                                    .and_then(|m| m.result.as_ref().ok())
                                    .is_some_and(|scene| {
                                        s.state.candidate_current(
                                            &p.request.client,
                                            &p.id,
                                            s.editor.document(),
                                            Some(scene),
                                        )
                                    })
                            })
                    });
                (!valid).then_some(i)
            })
            .collect::<Vec<_>>();
        for i in stale {
            let p = &mut self.plans[i];
            p.status = "stale";
            p.stage = "Ancestor candidate is no longer available";
            p.loader = None;
            p.prepared = None;
            p.validation = None;
            p.structure_read = None;
            if let Some(s) = &mut p.structure {
                s.release();
            }
            let result = Self::describe(p, view);
            self.completed.push((p.request.clone(), result.clone()));
            if let Some(call) = p.application.take() {
                self.completed.push((call, result));
            }
        }
    }
    pub(super) fn finalize_promotions(&mut self, view: &MapView, completed: &mut [(Call, Value)]) {
        let applied = self
            .plans
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                (p.status == "applied" && p.promotion.as_ref().is_some_and(|c| !c.finalized))
                    .then_some(i)
            })
            .collect::<Vec<_>>();
        for i in applied {
            let document = view.editor.document().unwrap();
            let transaction = self.plans[i]
                .structure
                .as_ref()
                .and_then(|_| document.history_token(false));
            let root_id = self.plans[i].promotion.as_ref().unwrap().root.clone();
            let root_index = self.plans.iter().position(|p| p.id == root_id).unwrap();
            let (root, published) = (root_index, i);
            let plans = self.plans.make_contiguous();
            let (root, published) = if root < published {
                let (a, b) = plans.split_at_mut(published);
                (&mut a[root], &mut b[0])
            } else {
                let (a, b) = plans.split_at_mut(root);
                (&mut b[0], &mut a[published])
            };
            let promotion = published.promotion.as_mut().unwrap();
            promotion.results = promotion.export.resolved_results(document);
            promotion.transaction = transaction.clone();
            promotion.finalized = true;
            if let Some(shadow) = root.shadow.as_mut() {
                shadow.state.mark_external_applied(
                    &published.request.client,
                    &published.id,
                    &promotion.export,
                    document,
                    transaction,
                );
            }
            root.status = "included_in_commit";
            root.stage = "Included in descendant publication";
            root.applied_document = Some(document.id.to_string());
            root.prepared = None;
            root.loader = None;
        }
        for (_, result) in completed.iter_mut() {
            if let Some(p) = self
                .plans
                .iter()
                .find(|p| p.promotion.is_some() && result["plan_id"] == p.id)
            {
                *result = Self::describe(p, view);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{apply, blank, request, wait};
    use super::*;

    #[test]
    fn terrain_catalog_and_atlas_use_unpublished_root_and_nested_resource_snapshot() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, _directory) = super::super::super::super::test_support::view();
        view.editor.prepare_document_load(fixture.0.clone());
        view.scene = None;
        let mut service = Documents::default();
        let root = prepared(
            &mut service,
            &mut view,
            blank(&fixture.0, "Terrain discovery"),
        );
        let original = service
            .plans
            .iter()
            .find(|p| p.id == root)
            .unwrap()
            .request
            .arguments["context_id"]
            .clone();
        let read = Call {
            client: "documents-test".into(),
            tool: "editor_query".into(),
            arguments: json!({
            "context_id":original,"candidate":{"plan_id":root,"generation":1},"query":{"kind":"terrain_catalog","view":"materials"}}),
        };
        let catalog = service.query_candidate(&read, &view).unwrap();
        let reference = catalog["items"][0]["material_ref"].as_str().unwrap();
        let mut atlas = read.clone();
        atlas.tool = "editor_terrain_atlas".into();
        atlas.arguments["query"] = json!({"kind":"terrain_atlas","references":[reference]});
        let snapshot = service
            .terrain_atlas(&atlas, &mut view, &egui::Context::default())
            .unwrap()
            .unwrap();
        assert_eq!(
            snapshot.catalog_ref,
            catalog["catalog_ref"].as_str().unwrap()
        );
        let context = capture(
            &mut service,
            &mut view,
            &root,
            Some(json!({"kind":"document"})),
        );
        let child = edit(
            &mut service,
            &mut view,
            &context,
            "map_settings_edit",
            json!([{"op":"author","author":"Nested terrain read"}]),
        );
        let nested = query(
            &mut service,
            &mut view,
            &child["context"],
            json!({"kind":"terrain_catalog","view":"materials"}),
        );
        assert_eq!(nested["items"][0]["material_ref"], reference);
        atlas.arguments["context_id"] = child["context"]["context_ref"].clone();
        atlas.arguments["candidate"] = json!({"plan_id":child["plan_id"],"generation":1});
        let nested_snapshot = service
            .terrain_atlas(&atlas, &mut view, &egui::Context::default())
            .unwrap()
            .unwrap();
        assert!(Arc::ptr_eq(&snapshot.palette, &nested_snapshot.palette));
        assert!(view.scene.is_none());
        assert!(view.editor.document().is_none());
        atlas.arguments["candidate"]["generation"] = json!(2);
        assert!(
            service
                .terrain_atlas(&atlas, &mut view, &egui::Context::default())
                .unwrap()
                .is_err()
        );
    }

    fn capture(
        service: &mut Documents,
        view: &mut MapView,
        id: &str,
        scope: Option<Value>,
    ) -> Value {
        let mut call = Call {
            client: "documents-test".into(),
            tool: "editor_get_context".into(),
            arguments: json!({"candidate":{"plan_id":id,"generation":1}}),
        };
        if let Some(scope) = scope {
            call.arguments["scope"] = scope;
        }
        service
            .handle_shadow(&call, view, &egui::Context::default())
            .unwrap()
    }
    fn edit(
        service: &mut Documents,
        view: &mut MapView,
        context: &Value,
        tool: &str,
        operations: Value,
    ) -> Value {
        let call = Call {
            client: "documents-test".into(),
            tool: tool.into(),
            arguments: json!({"context_id":context["context_ref"],"request_id":identity("continue"),"mode":"preview","operations":operations}),
        };
        let result = service
            .handle_shadow(&call, view, &egui::Context::default())
            .unwrap();
        assert!(result.get("error").is_none(), "{result}");
        ra2_map_mcp::tools::validate_output(tool, &result).unwrap();
        if let Some(image) = result.get("image_query") {
            assert_eq!(
                image["arguments"]["context_id"],
                result["context"]["context_ref"]
            );
            let call = Call {
                client: call.client.clone(),
                tool: image["tool"].as_str().unwrap().into(),
                arguments: image["arguments"].clone(),
            };
            ra2_map_mcp::tools::validate(&call.tool, &call.arguments).unwrap();
            service.shadow_picture(&call, view).unwrap().unwrap();
        }
        result
    }
    fn prepared(service: &mut Documents, view: &mut MapView, operation: Value) -> String {
        let call = request(service, view, operation, "preview");
        let result = service
            .prepare(&call, view, &egui::Context::default())
            .unwrap();
        let id = result["plan_id"].as_str().unwrap().to_owned();
        assert_eq!(wait(service, view, &id)["status"], "ready");
        id
    }
    fn query(service: &mut Documents, view: &mut MapView, context: &Value, kind: Value) -> Value {
        service
            .handle_shadow(
                &Call {
                    client: "documents-test".into(),
                    tool: "editor_query".into(),
                    arguments: json!({"context_id":context["context_ref"],"query":kind}),
                },
                view,
                &egui::Context::default(),
            )
            .unwrap()
    }
    #[test]
    fn unpublished_document_continues_exact_cross_domain_bytes_and_remaps_aliases() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        std::fs::write(
            fixture.0.join("rulesmd.ini"),
            b"[SmudgeTypes]\n0=CRATER\n[CRATER]\nImage=GI\n",
        )
        .unwrap();
        let (mut view, _root) = super::super::super::super::test_support::view();
        view.editor.prepare_document_load(fixture.0.clone());
        view.scene = None;
        let mut service = Documents::default();
        let root = prepared(&mut service, &mut view, blank(&fixture.0, "Unpublished"));
        let c = capture(
            &mut service,
            &mut view,
            &root,
            Some(json!({"kind":"cells","cells":[[20,20],[21,20]]})),
        );
        assert_eq!(c["kind"], "candidate");
        assert!(c["document_id"].is_null());
        assert!(view.editor.document().is_none());
        let first = edit(
            &mut service,
            &mut view,
            &c,
            "objects_edit",
            json!([{"op":"place","section":"Smudge","type_id":"CRATER","cell":[20,20],"alias":"tree"}]),
        );
        let next = edit(
            &mut service,
            &mut view,
            &first["context"],
            "objects_edit",
            json!([{"op":"copy","object_id":"@tree","cell":[21,20],"alias":"copy"}]),
        );
        let last = edit(
            &mut service,
            &mut view,
            &next["context"],
            "map_settings_edit",
            json!([{"op":"author","author":"Continued"}]),
        );
        let objects = query(
            &mut service,
            &mut view,
            &last["context"],
            json!({"kind":"objects","section":"Smudge"}),
        );
        assert_eq!(objects["total"], 2, "{objects}");
        let inspected = service
            .handle_shadow(
                &Call {
                    client: "documents-test".into(),
                    tool: "map_inspect".into(),
                    arguments: json!({"context_ref":last["context"]["context_ref"]}),
                },
                &mut view,
                &egui::Context::default(),
            )
            .unwrap();
        assert_eq!(
            inspected["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i.get("object_id").is_some())
                .count(),
            2
        );
        let wide = capture(
            &mut service,
            &mut view,
            last["plan_id"].as_str().unwrap(),
            Some(json!({"kind":"rectangle","rectangle":[[20,20],[22,20]]})),
        );
        let outside = service.handle_shadow(
            &Call {
                client: "documents-test".into(), tool: "map_inspect".into(),
                arguments: json!({"context_ref":wide["context_ref"],"candidate":{"plan_id":last["plan_id"],"generation":1}}),
            },
            &mut view, &egui::Context::default(),
        ).unwrap();
        assert!(
            outside["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["cell"] == json!([22, 20]) && item.get("terrain").is_some()),
            "{outside}"
        );
        assert_eq!(
            outside["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| item.get("object_id").is_some())
                .count(),
            2
        );
        let whole = capture(
            &mut service,
            &mut view,
            last["plan_id"].as_str().unwrap(),
            Some(json!({"kind":"whole_map"})),
        );
        assert!(whole["scope"]["count"].as_u64().unwrap() > 2);
        let whole_read = service
            .handle_shadow(
                &Call {
                    client: "documents-test".into(),
                    tool: "map_inspect".into(),
                    arguments: json!({"context_ref":whole["context_ref"]}),
                },
                &mut view,
                &egui::Context::default(),
            )
            .unwrap();
        assert!(whole_read.get("error").is_none(), "{whole_read}");
        let id = last["plan_id"].as_str().unwrap();
        let image = Call {
            client: "documents-test".into(),
            tool: "editor_image".into(),
            arguments: json!({"context_id":last["context"]["context_ref"],"candidate":{"plan_id":id,"generation":1},"rectangle":[[19,19],[22,22]]}),
        };
        let (picture, _, _) = service.shadow_picture(&image, &view).unwrap().unwrap();
        let mut invalid = image.clone();
        invalid.arguments["candidate"] = json!({"plan_id":root,"generation":2});
        assert!(service.shadow_picture(&invalid, &view).unwrap().is_err());
        assert!(view.editor.document().is_none());
        let applying = apply(&mut service, &mut view, id).unwrap();
        assert_eq!(applying["status"], "preparing", "{applying}");
        let published = wait(&mut service, &mut view, id);
        assert_eq!(published["status"], "applied", "{published}");
        let doc = view.editor.document().unwrap();
        assert_eq!(doc.snapshot().bytes().unwrap(), picture.bytes);
        assert_eq!(doc.ini_text("Basic", "Author"), "Continued");
        for result in published["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r.get("object_id").is_some())
        {
            assert!(
                doc.record(result["object_id"].as_str().unwrap().parse().unwrap())
                    .is_some(),
                "{result}"
            );
        }
        assert!(view.editor.dirty());
        assert!(doc.history_token(false).is_none());
        assert_eq!(
            service.status("documents-test", &root, &view)["status"],
            "included_in_commit"
        );
        assert_eq!(
            service.status("documents-test", first["plan_id"].as_str().unwrap(), &view)["status"],
            "included_in_commit"
        );
        assert_eq!(
            apply(&mut service, &mut view, id).unwrap()["status"],
            "applied"
        );
    }
    #[test]
    fn descendant_cancellation_and_cross_root_queries_never_publish() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut service = Documents::default();
        let root = prepared(&mut service, &mut view, blank(&fixture.0, "First"));
        let other = prepared(&mut service, &mut view, blank(&fixture.0, "Second"));
        let c = capture(&mut service, &mut view, &root, None);
        let last = edit(
            &mut service,
            &mut view,
            &c,
            "map_settings_edit",
            json!([{"op":"author","author":"Never published"}]),
        );
        for identity in [
            json!({"plan_id":root,"generation":2}),
            json!({"plan_id":other,"generation":1}),
        ] {
            assert!(service.handle_shadow(&Call{client:"documents-test".into(),tool:"editor_query".into(),arguments:json!({"context_id":c["context_ref"],"candidate":identity,"query":{"kind":"map_settings"}})},&mut view,&egui::Context::default()).is_err());
        }
        assert!(service.handle_shadow(&Call{client:"documents-test".into(),tool:"plan_create".into(),arguments:json!({"context_ref":last["context"]["context_ref"],"request_id":"legacy","mode":"preview","operations":[]})},&mut view,&egui::Context::default()).is_err());
        let id = last["plan_id"].as_str().unwrap();
        assert_eq!(
            apply(&mut service, &mut view, id).unwrap()["status"],
            "preparing"
        );
        service
            .discard(
                &Call {
                    client: "documents-test".into(),
                    tool: "edit_discard".into(),
                    arguments: json!({"plan_id":root,"generation":1,"request_id":"cancel-root"}),
                },
                &view,
            )
            .unwrap();
        let completed = service.poll(&mut view, &egui::Context::default());
        assert_eq!(
            service.status("documents-test", id, &view)["status"],
            "stale"
        );
        assert!(
            completed
                .iter()
                .any(|(_, r)| r["plan_id"] == id && r["status"] == "stale")
        );
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
    }
    #[test]
    fn cancelling_sparse_descendant_finishes_original_external_receipt() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let root = prepared(&mut service, &mut view, blank(&fixture.0, "Receipt"));
        let context = capture(&mut service, &mut view, &root, None);
        let call = Call {
            client: "documents-test".into(),
            tool: "map_settings_edit".into(),
            arguments: json!({"context_id":context["context_ref"],"request_id":"cancel-external-original","mode":"preview","operations":[{"op":"author","author":"Cancelled"}]}),
        };
        let planned = service
            .handle_shadow(&call, &mut view, &egui::Context::default())
            .unwrap();
        service.discard(&Call {client:call.client.clone(),tool:"edit_discard".into(),arguments:json!({"plan_id":planned["plan_id"],"generation":1,"request_id":"cancel-external"})}, &view).unwrap();
        let completed = service.poll(&mut view, &egui::Context::default());
        let (original, result) = completed
            .iter()
            .find(|(c, _)| c.arguments["request_id"] == "cancel-external-original")
            .unwrap();
        assert_eq!(original.tool, call.tool);
        assert_eq!(original.arguments, call.arguments);
        assert_eq!(result["status"], "discarded");
        assert!(view.editor.document().is_some());
    }
    #[test]
    fn cancelling_publication_invalidates_the_planning_candidate_and_its_children() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let root = prepared(
            &mut service,
            &mut view,
            blank(&fixture.0, "Cancel publication"),
        );
        let context = capture(&mut service, &mut view, &root, None);
        let parent = edit(
            &mut service,
            &mut view,
            &context,
            "map_settings_edit",
            json!([{"op":"author","author":"Parent"}]),
        );
        let child = edit(
            &mut service,
            &mut view,
            &parent["context"],
            "map_settings_edit",
            json!([{"op":"rename","title":"Child"}]),
        );
        let id = parent["plan_id"].as_str().unwrap();
        assert_eq!(
            apply(&mut service, &mut view, id).unwrap()["status"],
            "preparing"
        );
        service.discard(&Call {client:"documents-test".into(),tool:"edit_discard".into(),arguments:json!({"plan_id":id,"generation":1,"request_id":"cancel-publication"})}, &view).unwrap();
        service.poll(&mut view, &egui::Context::default());
        assert_eq!(
            service.status("documents-test", id, &view)["status"],
            "discarded"
        );
        assert_eq!(
            service.status("documents-test", child["plan_id"].as_str().unwrap(), &view)["status"],
            "stale"
        );
        assert!(apply(&mut service, &mut view, id).is_err());
    }
    #[test]
    fn manual_live_edit_releases_stale_roots_and_does_not_exhaust_candidate_slots() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let live = prepared(&mut service, &mut view, blank(&fixture.0, "Live"));
        assert_eq!(
            apply(&mut service, &mut view, &live).unwrap()["status"],
            "applied"
        );
        let first = prepared(&mut service, &mut view, blank(&fixture.0, "First"));
        let context = capture(&mut service, &mut view, &first, None);
        let child = edit(
            &mut service,
            &mut view,
            &context,
            "map_settings_edit",
            json!([{"op":"author","author":"Old preview"}]),
        );
        let second = prepared(&mut service, &mut view, blank(&fixture.0, "Second"));
        view.editor
            .edit_document(view.scene.as_ref().unwrap(), "manual edit", |d| {
                d.set_ini("Basic", "Author", Some(b"User".to_vec()))
            })
            .unwrap();
        let completed = service.poll(&mut view, &egui::Context::default());
        for id in [&first, &second] {
            assert_eq!(
                service.status("documents-test", id, &view)["status"],
                "stale"
            );
            assert!(
                service
                    .plans
                    .iter()
                    .find(|p| &p.id == id)
                    .unwrap()
                    .prepared
                    .is_none()
            );
            assert!(
                completed
                    .iter()
                    .any(|(_, r)| r["plan_id"] == id.as_str() && r["status"] == "stale")
            );
        }
        let shadow = service
            .plans
            .iter()
            .find(|p| p.id == first)
            .unwrap()
            .shadow
            .as_ref()
            .unwrap();
        assert!(shadow.editor.document().is_none());
        assert_eq!(
            service.status("documents-test", child["plan_id"].as_str().unwrap(), &view)["status"],
            "stale"
        );
        let next = prepared(&mut service, &mut view, blank(&fixture.0, "Next"));
        assert_eq!(
            service.status("documents-test", &next, &view)["status"],
            "ready"
        );
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Author"),
            "User"
        );
    }
    #[test]
    fn unpublished_snow_uses_its_own_resources_and_leaves_live_temperate_map_unchanged() {
        let temperate = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let snow = ra2_map_assets::test_support::Fixture::with_startup_archives();
        for (from, to) in [
            ("isotem.pal", "isosno.pal"),
            ("unittem.pal", "unitsno.pal"),
            ("temperat.pal", "snow.pal"),
            ("temperatmd.ini", "snowmd.ini"),
            ("clear01.tem", "clear01.sno"),
        ] {
            std::fs::copy(snow.0.join(from), snow.0.join(to)).unwrap();
        }
        std::fs::write(
            temperate.0.join("rulesmd.ini"),
            b"[SmudgeTypes]\n0=WARM\n[WARM]\nImage=GI\n",
        )
        .unwrap();
        std::fs::write(
            snow.0.join("rulesmd.ini"),
            b"[SmudgeTypes]\n0=COLD\n[COLD]\nImage=GI\n",
        )
        .unwrap();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let warm = prepared(&mut service, &mut view, blank(&temperate.0, "Warm"));
        assert_eq!(
            apply(&mut service, &mut view, &warm).unwrap()["status"],
            "applied"
        );
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let live_revision = view.scene.as_ref().unwrap().revision.id();
        let mut operation = blank(&snow.0, "Snow candidate");
        operation["options"]["theater"] = json!("SNOW");
        let root = prepared(&mut service, &mut view, operation);
        let context = capture(
            &mut service,
            &mut view,
            &root,
            Some(json!({"kind":"cells","cells":[[20,20]]})),
        );
        assert_eq!(context["map"]["theater"], "SNOW");
        assert_ne!(context["resource_revision"], live_revision);
        let terrain = query(
            &mut service,
            &mut view,
            &context,
            json!({"kind":"terrain_catalog","view":"materials"}),
        );
        assert_eq!(terrain["theater"], "SNOW");
        let reference = terrain["items"][0]["material_ref"].as_str().unwrap();
        let atlas_call = Call {
            client: "documents-test".into(),
            tool: "editor_terrain_atlas".into(),
            arguments: json!({
            "context_id":context["context_ref"],"candidate":{"plan_id":root,"generation":1},
            "query":{"kind":"terrain_atlas","references":[reference]}}),
        };
        let atlas = service
            .terrain_atlas(&atlas_call, &mut view, &egui::Context::default())
            .unwrap()
            .unwrap();
        assert_eq!(atlas.theater, "SNOW");
        assert_eq!(
            atlas.resource_revision,
            context["resource_revision"].as_str().unwrap()
        );
        assert!(
            ra2_map_scene::terrain_catalog::ground_brush(
                view.scene.as_ref().unwrap(),
                None,
                Some(reference)
            )
            .is_err()
        );
        let types = query(
            &mut service,
            &mut view,
            &context,
            json!({"kind":"object_types","section":"Smudge"}),
        );
        assert!(
            types["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["type_id"] == "COLD")
        );
        assert!(
            !types["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["type_id"] == "WARM")
        );
        let last = edit(
            &mut service,
            &mut view,
            &context,
            "objects_edit",
            json!([{"op":"place","section":"Smudge","type_id":"COLD","cell":[20,20]}]),
        );
        let image = Call {
            client: "documents-test".into(),
            tool: "editor_image".into(),
            arguments: json!({"context_id":last["context"]["context_ref"],"candidate":{"plan_id":last["plan_id"],"generation":1},"rectangle":[[19,19],[21,21]]}),
        };
        let (_, source, _) = service.shadow_picture(&image, &view).unwrap().unwrap();
        assert_eq!(source.theater, "SNOW");
        assert_eq!(
            source.revision,
            context["resource_revision"].as_str().unwrap()
        );
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert_eq!(
            view.scene.as_ref().unwrap().source.header.theater,
            "TEMPERATE"
        );
    }
    #[test]
    fn edited_archive_candidate_preserves_origin_and_rejects_changed_root_source() {
        let (fixture, name, bytes) = super::super::archive_tests::archive_fixture();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let operation = json!({"op":"open","directory":fixture.0,"path":name,"source":"archive"});
        let id = prepared(&mut service, &mut view, operation.clone());
        let context = capture(&mut service, &mut view, &id, None);
        let edited = edit(
            &mut service,
            &mut view,
            &context,
            "map_settings_edit",
            json!([{"op":"author","author":"Archive candidate author"}]),
        );
        let child = edited["plan_id"].as_str().unwrap();
        apply(&mut service, &mut view, child).unwrap();
        assert_eq!(wait(&mut service, &mut view, child)["status"], "applied");
        assert!(view.editor.target().is_none());
        assert!(view.editor.dirty());
        assert_eq!(
            view.editor.reload_input(),
            Some(MapInput::Archive { name: name.clone() })
        );
        assert_eq!(view.editor.loaded_source().unwrap().1.as_ref(), bytes);
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Author"),
            "Archive candidate author"
        );
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let document_id = view.editor.document().unwrap().id;
        let id = prepared(&mut service, &mut view, operation);
        let context = capture(&mut service, &mut view, &id, None);
        let edited = edit(
            &mut service,
            &mut view,
            &context,
            "map_settings_edit",
            json!([{"op":"rename","title":"Should not publish"}]),
        );
        super::super::archive_tests::write_archive(
            &fixture.0.join("localmd.mix"),
            &name,
            &[bytes, b"\n; source changed".to_vec()].concat(),
        );
        let child = edited["plan_id"].as_str().unwrap();
        apply(&mut service, &mut view, child).unwrap();
        let failed = wait(&mut service, &mut view, child);
        assert_eq!(failed["status"], "failed", "{failed}");
        assert_eq!(view.editor.document().unwrap().id, document_id);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert!(view.editor.target().is_none());
    }
    #[test]
    fn edited_open_candidate_retains_source_stamp_and_detects_disk_conflicts() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::super::test_support::view();
        let path = root.join("continued-source.map");
        let bytes = crate::new_map::NewMapOptions {
            title: "Disk original".into(),
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap();
        std::fs::write(&path, &bytes).unwrap();
        let mut service = Documents::default();
        let id = prepared(
            &mut service,
            &mut view,
            json!({"op":"open","path":path,"directory":fixture.0}),
        );
        let c = capture(&mut service, &mut view, &id, None);
        let last = edit(
            &mut service,
            &mut view,
            &c,
            "map_settings_edit",
            json!([{"op":"author","author":"Modified candidate"}]),
        );
        let child = last["plan_id"].as_str().unwrap();
        apply(&mut service, &mut view, child).unwrap();
        assert_eq!(wait(&mut service, &mut view, child)["status"], "applied");
        let canonical = path.canonicalize().unwrap();
        assert_eq!(view.editor.target(), Some(&canonical));
        assert!(
            matches!(view.editor.save_expectation(&canonical), ra2_map_io::editor_io::Expected::Exact(Some(stamp)) if stamp == ra2_map_io::editor_io::Stamp::bytes(&bytes))
        );
        assert!(view.editor.dirty());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let id = prepared(
            &mut service,
            &mut view,
            json!({"op":"open","path":path,"directory":fixture.0}),
        );
        let c = capture(&mut service, &mut view, &id, None);
        let last = edit(
            &mut service,
            &mut view,
            &c,
            "map_settings_edit",
            json!([{"op":"rename","title":"Conflict"}]),
        );
        std::fs::write(&path, b"external change").unwrap();
        let child = last["plan_id"].as_str().unwrap();
        apply(&mut service, &mut view, child).unwrap();
        let failed = wait(&mut service, &mut view, child);
        assert_eq!(failed["status"], "failed", "{failed}");
        assert!(failed["error_detail"].as_str().unwrap().contains("changed"));
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
    }
    #[test]
    fn continued_structure_preserves_identity_and_undoes_all_changes_once() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, _root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let root = prepared(&mut service, &mut view, blank(&fixture.0, "Structure"));
        assert_eq!(
            apply(&mut service, &mut view, &root).unwrap()["status"],
            "applied"
        );
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let document = view.editor.document().unwrap().id;
        let mut call = request(
            &mut service,
            &view,
            json!({"op":"resize","width":24,"height":24,"offset":[0,0],"local":[2,2,20,16],"fill_level":2,"delete_outside":false}),
            "preview",
        );
        call.tool = "map_structure_edit".into();
        call.arguments
            .as_object_mut()
            .unwrap()
            .remove("dirty_policy");
        call.arguments["protection_policy"] = json!("allow_mission");
        let root = service
            .prepare_structure(&call, &view, &egui::Context::default())
            .unwrap()["plan_id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!(wait(&mut service, &mut view, &root)["status"], "ready");
        let c = capture(&mut service, &mut view, &root, None);
        let last = edit(
            &mut service,
            &mut view,
            &c,
            "map_settings_edit",
            json!([{"op":"author","author":"Resized continuation"}]),
        );
        let child = last["plan_id"].as_str().unwrap();
        apply(&mut service, &mut view, child).unwrap();
        let published = wait(&mut service, &mut view, child);
        assert_eq!(published["status"], "applied", "{published}");
        let doc = view.editor.document().unwrap();
        assert_eq!(doc.id, document);
        assert_eq!(doc.base.header.width, 24);
        assert_eq!(doc.ini_text("Basic", "Author"), "Resized continuation");
        assert_eq!(
            published["transaction_ref"],
            json!(doc.history_token(false))
        );
        let after = doc.snapshot().bytes().unwrap();
        view.editor.history(false, view.scene.as_ref().unwrap());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        view.editor.history(true, view.scene.as_ref().unwrap());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            after
        );
    }
}
