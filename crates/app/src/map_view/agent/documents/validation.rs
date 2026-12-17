use super::*;
use ra2_map_io::batch_validation::{FrozenBytes, FrozenMap};

impl Documents {
    pub(in crate::map_view::agent) fn capture_validation(
        &self,
        call: &Call,
        request: &EditorValidate,
        view: &MapView,
    ) -> Option<Result<FrozenMap>> {
        let index = request
            .candidate
            .as_ref()
            .and_then(|candidate| self.shadow_root(&call.client, &candidate.plan_id))
            .or_else(|| self.context_root(&call.client, &request.context_id))?;
        Some((|| {
            let root = &self.plans[index];
            Self::root_ready(root, view)?;
            ensure!(
                request
                    .candidate
                    .as_ref()
                    .is_none_or(|candidate| candidate.generation == 1),
                "Candidate generation mismatch"
            );
            let shadow = root.shadow.as_ref();
            ensure!(
                root.request.arguments["context_id"] == request.context_id
                    || shadow.is_some_and(|shadow| shadow
                        .state
                        .owns_context(&call.client, &request.context_id)),
                "Use the candidate's original application context or its own candidate context"
            );
            let selected = request
                .candidate
                .as_ref()
                .map(|candidate| (candidate.plan_id != root.id).then(|| candidate.plan_id.clone()))
                .unwrap_or_else(|| shadow.and_then(|shadow| shadow.basis(&request.context_id)));
            let prepared = root
                .prepared
                .as_ref()
                .context("Close-document candidates have no map to validate")?;
            let scene = prepared
                .result
                .as_ref()
                .map_err(|error| anyhow::anyhow!("{error:#}"))?;
            if let Some(shadow) =
                shadow.filter(|shadow| shadow.state.owns_context(&call.client, &request.context_id))
            {
                shadow.state.check_context(
                    &call.client,
                    &request.context_id,
                    &shadow.editor,
                    scene,
                )?;
                if let Some(basis) = shadow.basis(&request.context_id) {
                    ensure!(
                        shadow.state.candidate_current(
                            &call.client,
                            &basis,
                            shadow.editor.document(),
                            Some(scene)
                        ),
                        "Candidate context is stale, committed or discarded"
                    );
                }
            }
            let bytes = if let Some(id) = selected.as_deref() {
                let shadow = shadow.context("Candidate has no editable descendant")?;
                shadow
                    .state
                    .export_candidate(&call.client, id, &shadow.editor, scene)?
                    .bytes
            } else {
                scene.source.bytes().to_vec()
            };
            let selected = selected.as_deref().unwrap_or(&root.id);
            Ok(FrozenMap {
                bytes: FrozenBytes::Candidate(bytes),
                directory: prepared.directory.clone(),
                resources: prepared.resources.clone(),
                expected_revision: scene.revision.id(),
                reads_ares: scene.source.reads_ares,
                name: scene.source.name.clone(),
                origin: scene.source.origin.clone(),
                source: json!({"kind":"candidate","plan_id":selected,"root_plan_id":root.id,"generation":1,"document_id":null,"document_revision":null,"resource_revision":scene.revision.id()}),
            })
        })())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{blank, request, wait};
    use super::*;

    fn validate(context: &Value, candidate: Option<Value>) -> (Call, EditorValidate) {
        let call = Call {
            client: "documents-test".into(),
            tool: "editor_validate".into(),
            arguments: json!({"context_id":context,"request_id":identity("validate"),"candidate":candidate,"dependencies":false}),
        };
        let request = serde_json::from_value(call.arguments.clone()).unwrap();
        (call, request)
    }
    fn bytes(frozen: &FrozenMap) -> Vec<u8> {
        match &frozen.bytes {
            FrozenBytes::Candidate(bytes) => bytes.clone(),
            FrozenBytes::Document(snapshot) => snapshot.bytes().unwrap(),
        }
    }
    #[test]
    fn snapshot_validation_captures_root_and_nested_candidates_without_publication() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root_dir) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let ctx = egui::Context::default();
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let open = request(
            &mut service,
            &view,
            blank(&fixture.0, "Validation root"),
            "preview",
        );
        let root = service.prepare(&open, &view, &ctx).unwrap();
        let root_id = root["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut service, &mut view, root_id)["status"], "ready");
        let (call, query) = validate(
            &open.arguments["context_id"],
            Some(json!({"plan_id":root_id,"generation":1})),
        );
        let frozen_root = service
            .capture_validation(&call, &query, &view)
            .unwrap()
            .unwrap();
        let captured = service.handle_shadow(&Call { client: call.client.clone(), tool: "editor_get_context".into(),
            arguments: json!({"candidate":{"plan_id":root_id,"generation":1},"scope":{"kind":"document"}}) }, &mut view, &ctx).unwrap();
        let edit = |context: Value, author: &str| Call {
            client: "documents-test".into(),
            tool: "map_settings_edit".into(),
            arguments: json!({"context_id":context,"request_id":identity("author"),"mode":"preview","operations":[{"op":"author","author":author}]}),
        };
        let first = service
            .handle_shadow(
                &edit(captured["context_ref"].clone(), "First candidate"),
                &mut view,
                &ctx,
            )
            .unwrap();
        let nested = service
            .handle_shadow(
                &edit(first["context"]["context_ref"].clone(), "Nested candidate"),
                &mut view,
                &ctx,
            )
            .unwrap();
        assert!(nested.get("error").is_none(), "{nested}");
        let (call, query) = validate(
            &nested["context"]["context_ref"],
            Some(json!({"plan_id":nested["plan_id"],"generation":1})),
        );
        let frozen = service
            .capture_validation(&call, &query, &view)
            .unwrap()
            .unwrap();
        assert_ne!(bytes(&frozen), bytes(&frozen_root));
        assert!(String::from_utf8_lossy(&bytes(&frozen)).contains("Nested candidate"));
        let report =
            ra2_map_io::batch_validation::run_snapshot(&frozen, false, false, &|| false).unwrap();
        assert_eq!(report["passed"], true, "{report}");
        assert_eq!(report["maps"][0]["source"]["plan_id"], nested["plan_id"]);
        assert_eq!(report["maps"][0]["source"]["root_plan_id"], root_id);
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        assert_eq!(
            service.status("documents-test", root_id, &view)["status"],
            "ready"
        );
        let mut invalid = query.clone();
        invalid.candidate.as_mut().unwrap().generation = 2;
        assert!(
            service
                .capture_validation(&call, &invalid, &view)
                .unwrap()
                .is_err()
        );
        let mut other = call.clone();
        other.client = "other".into();
        assert!(service.capture_validation(&other, &query, &view).is_none());
        service.discard(&Call { client: call.client.clone(), tool: "edit_discard".into(),
            arguments: json!({"plan_id":nested["plan_id"],"generation":1,"request_id":"discard-validation-candidate"}) }, &view).unwrap();
        assert!(
            service
                .capture_validation(&call, &query, &view)
                .unwrap()
                .is_err()
        );
        drop(service);
        drop(view);
        let _ = std::fs::remove_dir_all(root_dir);
    }
}
