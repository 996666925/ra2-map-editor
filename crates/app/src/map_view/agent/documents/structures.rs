//! Structural commands reuse GUI planning and publish only a completely prepared scene.
use super::*;
use ra2_map_document::{document::PreparedReplacement, map_settings};

pub(super) struct Structure {
    replacement: Option<PreparedReplacement>,
    bytes: Option<Arc<[u8]>>,
    summary: map_settings::Summary,
    report: Arc<str>,
    report_sha256: String,
    options: map_settings::Options,
    reveal: bool,
    directory: PathBuf,
    name: String,
    resources: Option<ra2_map_assets::map_resources::MapResources>,
    reads_ares: bool,
    transaction: Option<String>,
}
impl Structure {
    pub(super) fn continued(
        &self,
        document: &ra2_map_document::document::MapDocument,
        bytes: Arc<[u8]>,
        ctx: &egui::Context,
    ) -> Result<mpsc::Receiver<Result<Structure>>> {
        let original = document.snapshot();
        let revision = document.edit_revision();
        let mut next = Self {
            replacement: None,
            bytes: Some(bytes.clone()),
            summary: self.summary.clone(),
            report: self.report.clone(),
            report_sha256: self.report_sha256.clone(),
            options: self.options.clone(),
            reveal: self.reveal,
            directory: self.directory.clone(),
            name: self.name.clone(),
            resources: self.resources.clone(),
            reads_ares: self.reads_ares,
            transaction: None,
        };
        let (send, receive) = mpsc::sync_channel(1);
        let wake = ctx.clone();
        std::thread::Builder::new()
            .name("agent-continued-structure".into())
            .spawn(move || {
                let result = PreparedReplacement::prepare(original, revision, bytes.to_vec()).map(
                    |replacement| {
                        next.replacement = Some(replacement);
                        next
                    },
                );
                let _ = send.send(result);
                wake.request_repaint();
            })?;
        Ok(receive)
    }
    pub fn describe(&self, plan_id: &str) -> Value {
        let summary = &self.summary;
        let mut preview_bytes = 2;
        let affected: Vec<_> = summary
            .affected
            .iter()
            .take(128)
            .take_while(|item| {
                let bytes = serde_json::to_vec(item)
                    .expect("serializable structural impact")
                    .len()
                    + 1;
                if preview_bytes + bytes > 8192 {
                    return false;
                }
                preview_bytes += bytes;
                true
            })
            .collect();
        let truncated = affected.len() < summary.affected.len();
        json!({"size":[self.options.width,self.options.height],"offset":self.options.offset,"local":self.options.local,"fill_level":self.options.fill_level,"delete_outside":self.options.delete_outside,"terrain_removed":summary.terrain_removed,"terrain_added":summary.terrain_added,"overlays_removed":summary.overlays_removed,"records_moved":summary.records_moved,"references_moved":summary.references_moved,"affected":affected,"affected_total":summary.affected.len(),"affected_truncated":truncated,"affected_preview_utf8_budget":8192,"affected_report":{"tool":"map_structure_report","arguments":{"plan_id":plan_id,"generation":1,"offset":0,"limit":4096},"format":"Concatenate page.text in order, then parse the complete JSON array; follow page.next_offset until null","offset_units":"utf8_bytes","total_utf8_bytes":self.report.len(),"sha256":self.report_sha256,"retention":"available while this candidate is retained, including blocked, discarded, applied or stale candidates"},"transaction_ref":self.transaction,"identity_policy":"requery_objects_after_structural_commit"})
    }
    pub(super) fn report(&self) -> (&str, &str, usize) {
        (
            &self.report,
            &self.report_sha256,
            self.summary.affected.len(),
        )
    }
    pub fn release(&mut self) {
        self.bytes = None;
        self.replacement = None;
    }
}
impl Documents {
    pub fn prepare_structure(
        &mut self,
        call: &Call,
        view: &MapView,
        ctx: &egui::Context,
    ) -> Result<Value> {
        let request: StructureEdit = serde_json::from_value(call.arguments.clone())?;
        let context = self
            .contexts
            .iter()
            .find(|c| c.id == request.context_id && c.client == call.client)
            .context("Capture application_context_id using editor_get_state")?;
        let baseline = Baseline::current(view);
        ensure!(
            context.baseline == baseline,
            "Document changed; capture application context again"
        );
        ensure!(
            !view.loading
                && !view.sprite_library_pending
                && !view.editor.saving
                && !view.editor.refresh
                && !view.editor.structural_refresh_pending()
                && !view.editor.gesture_active()
                && !view.editing_blocked(),
            "Finish the active editor operation first"
        );
        ensure!(
            self.plans
                .iter()
                .filter(|p| matches!(p.status, "preparing" | "ready" | "validating"))
                .count()
                < MAX_CANDIDATES,
            "Two document candidates are retained; apply or discard one first"
        );
        let scene = view.scene.as_ref().context("Open an editable map first")?;
        let document = view
            .editor
            .document()
            .context("Open an editable map first")?;
        let StructureOperation::Resize {
            width,
            height,
            offset,
            local,
            fill_level,
            delete_outside,
        } = request.operation;
        let options = map_settings::Options {
            width,
            height,
            offset,
            local,
            fill_level,
            delete_outside,
        };
        options.validate()?;
        let source = document.fork();
        let original = document.snapshot();
        let revision = document.edit_revision();
        let footprints = crate::map_settings_ui::footprints(scene, document);
        // Included entity coordinates live in their true source. Never pretend that
        // translating root bytes also migrated read-only source records.
        ensure!(
            scene.included_record_entries().next().is_none()
                || options.delta(document.base.header.width) == [0, 0]
                    && width as u32 == document.base.header.width
                    && height as u32 == document.base.header.height,
            "Structural geometry changes require updating the included object sources first; LocalSize-only edits remain available"
        );
        let reveal = request.reveal;
        let protection = request.protection_policy;
        let directory = view.directory.clone();
        let name = scene.source.name.clone();
        let resources = view.preview_resources.clone();
        let reads_ares = document.base.reads_ares;
        let (send, receive) = mpsc::sync_channel(1);
        let wake = ctx.clone();
        std::thread::Builder::new().name("agent-map-structure".into()).spawn(move || {
            let result=(||->Result<Structure> {
                let plan=map_settings::plan(&source,options,&footprints)?;
                if matches!(protection,ra2_map_mcp::domains::ProtectionPolicy::PreserveMission) {
                    let bound=source.record_iter().filter(|(_,r)| {
                        r.section=="Waypoints" || ra2_map_document::startup_owner::tag_column(&r.section).and_then(|i|r.fields().get(i).cloned()).is_some_and(|tag|!tag.is_empty() && !tag.eq_ignore_ascii_case("none") && !tag.eq_ignore_ascii_case("<none>"))
                    }).map(|(_,r)|format!("{}/{}",r.section,r.key)).collect::<std::collections::BTreeSet<_>>();
                    ensure!(plan.summary.references_moved==0 && (plan.options.delta(source.base.header.width)==[0,0] || bound.is_empty()) && !plan.summary.affected.iter().any(|a|bound.contains(&a.source) || a.source.starts_with("CellTags/") || a.source.contains("基地节点")),"mission_content_protected: resizing migrates or clips mission spatial content; explicitly choose protection_policy=allow_mission");
                }
                let replacement=if plan.can_apply() {Some(PreparedReplacement::prepare(original,revision,plan.bytes.clone())?)}else{None};
                let report: Arc<str> = serde_json::to_string(&plan.summary.affected)?.into();
                let report_sha256 = vera20k_core::util::sha256::sha256_hex(report.as_bytes());
                Ok(Structure {replacement,bytes:Some(plan.bytes.into()),summary:plan.summary,report,report_sha256,options:plan.options,reveal,directory,name,resources,reads_ares,transaction:None})
            })();
            let _=send.send(result);wake.request_repaint();
        })?;
        let candidate = Candidate {
            id: identity("structure-plan"),
            request: call.clone(),
            baseline,
            discard_dirty: false,
            auto_apply: matches!(request.mode, Mode::Apply),
            status: "preparing",
            error: None,
            stage: "Planning map structure",
            loader: None,
            prepared: None,
            validation: None,
            application: None,
            applied_document: None,
            recovery_read: None,
            recovery: None,
            structure_read: Some(receive),
            structure: None,
            shadow: None,
            promotion: None,
        };
        let result = Self::describe(&candidate, view);
        self.retain(candidate);
        Ok(result)
    }
    pub(super) fn poll_structure_read(
        plan: &mut Candidate,
        view: &MapView,
        ctx: &egui::Context,
        gpu: Option<egui_wgpu::RenderState>,
        completed: &mut Vec<(Call, Value)>,
    ) -> bool {
        let received = plan.structure_read.as_ref().unwrap().try_recv();
        let result = match received {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(anyhow::anyhow!("Structure planner exited")))
            }
            Err(mpsc::TryRecvError::Empty) => None,
        };
        let Some(result) = result else {
            ctx.request_repaint_after(Duration::from_millis(16));
            return false;
        };
        plan.structure_read = None;
        let result = result.and_then(|mut structure| {
            if structure.replacement.is_none() {
                structure.release();
                plan.structure = Some(structure);
                plan.status = "blocked";
                plan.stage = "Resolve out-of-bounds contents";
                return Ok(());
            }
            let loader = MapLoader::prepare(ctx.clone(), gpu)?;
            loader.create(
                1,
                structure.directory.clone(),
                structure.name.clone(),
                MapCreation::PreparedSnapshot {
                    bytes: structure.bytes.take().unwrap(),
                    resources: structure.resources.clone(),
                    reads_ares: Some(structure.reads_ares),
                },
            )?;
            plan.loader = Some(loader);
            plan.structure = Some(structure);
            Ok(())
        });
        if let Err(error) = result {
            plan.status = "failed";
            plan.error = Some(format!("{error:#}"));
        }
        if plan.status != "preparing" {
            completed.push((plan.request.clone(), Self::describe(plan, view)));
            return false;
        }
        true
    }
    pub(super) fn publish_structure(plan: &mut Candidate, view: &mut MapView) -> Result<()> {
        let structure = plan.structure.as_mut().unwrap();
        let mut message = plan
            .prepared
            .take()
            .context("Prepared structural scene is unavailable")?;
        let replacement = structure
            .replacement
            .take()
            .context("Prepared structural transaction is unavailable")?;
        let (changed, ()) = view.editor.replace_document_state(|document| {
            document
                .replace_prepared(
                    replacement,
                    crate::i18n::source!(workspace.map_dimensions_playable_area),
                )
                .map(|changed| (changed, ()))
        })?;
        structure.transaction = changed
            .then(|| view.editor.document().unwrap().history_token(false))
            .flatten();
        message.preview = view.editor.document().map(|d| (d.id, d.state_id));
        message.created = false;
        view.workbench.management.preserve_view = !structure.reveal;
        view.publish_loaded_map(message);
        // The new geometry was prepared in full; never schedule another load of
        // the committed bytes against the previous scene.
        view.editor.refresh = false;
        if changed {
            view.status = crate::i18n::tr!(map.agent_resized_map_undo).into();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{apply, blank, request, wait};
    use super::*;

    fn resize(service: &mut Documents, view: &MapView, mode: &str) -> Call {
        let mut call = request(service, view, json!({}), mode);
        call.tool = "map_structure_edit".into();
        call.arguments
            .as_object_mut()
            .unwrap()
            .remove("dirty_policy");
        call.arguments["protection_policy"] = json!("allow_mission");
        call.arguments["operation"] = json!({"op":"resize","width":24,"height":24,"offset":[0,0],"local":[2,2,20,16],"fill_level":2,"delete_outside":false});
        call
    }
    fn loaded(
        service: &mut Documents,
        view: &mut MapView,
        fixture: &ra2_map_assets::test_support::Fixture,
    ) {
        let call = request(
            service,
            view,
            blank(&fixture.0, "Structure source"),
            "apply",
        );
        let plan = service
            .prepare(&call, view, &egui::Context::default())
            .unwrap();
        let result = wait(service, view, plan["plan_id"].as_str().unwrap());
        assert_eq!(result["status"], "applied", "{result}");
    }
    #[test]
    fn structural_candidate_is_exact_retains_document_and_target_and_undoes_once() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let ctx = egui::Context::default();
        loaded(&mut service, &mut view, &fixture);
        let scene = view.scene.as_ref().unwrap();
        view.editor
            .edit_document(scene, "unsaved work", |doc| {
                doc.set_ini("Custom", "Preserve", Some(vec![0xfe, 0x81]))
            })
            .unwrap();
        view.editor.refresh = false;
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let identity = view.editor.document().unwrap().id;
        let target = view.editor.target().cloned();
        let call = resize(&mut service, &view, "preview");
        let plan = service.prepare_structure(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        let ready = wait(&mut service, &mut view, id);
        assert_eq!(ready["status"], "ready", "{ready}");
        assert_eq!(ready["undo_policy"], "one_history_step");
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let candidate = service
            .plans
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .prepared
            .as_ref()
            .unwrap()
            .result
            .as_ref()
            .unwrap()
            .source
            .bytes()
            .to_vec();
        let query = Call {
            client: call.client.clone(),
            tool: "editor_query".into(),
            arguments: json!({"context_id":call.arguments["context_id"],"candidate":{"plan_id":id,"generation":1},"query":{"kind":"map_settings"}}),
        };
        let queried = service.query_candidate(&query, &view).unwrap();
        assert_eq!(queried["items"][0]["size"], json!([24, 24]));
        assert_eq!(queried["source"], "exact_prepared_document");
        let mut terrain_query = query.clone();
        terrain_query.arguments["query"] = json!({"kind":"terrain_catalog","view":"materials"});
        let terrain = service.query_candidate(&terrain_query, &view).unwrap();
        assert!(!terrain["items"].as_array().unwrap().is_empty());
        let mut atlas_query = terrain_query.clone();
        atlas_query.tool = "editor_terrain_atlas".into();
        atlas_query.arguments["query"] =
            json!({"kind":"terrain_atlas","references":[terrain["items"][0]["material_ref"]]});
        let atlas = service
            .terrain_atlas(&atlas_query, &mut view, &ctx)
            .unwrap()
            .unwrap();
        assert_eq!(atlas.catalog_ref, terrain["catalog_ref"].as_str().unwrap());
        assert!(Arc::ptr_eq(
            &atlas.palette,
            &service
                .plans
                .iter()
                .find(|p| p.id == id)
                .unwrap()
                .prepared
                .as_ref()
                .unwrap()
                .result
                .as_ref()
                .unwrap()
                .palette
        ));
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let image = Call {
            client: call.client.clone(),
            tool: "editor_image".into(),
            arguments: json!({"context_id":call.arguments["context_id"],"candidate":{"plan_id":id,"generation":1},"rectangle":[[17,17],[25,25]]}),
        };
        let (picture, source, _) = service.picture(&image, &view).unwrap();
        assert_eq!(picture.bytes, candidate);
        assert_eq!(picture.resources, source.revision);
        assert!(!picture.cells.is_empty());
        let applied = apply(&mut service, &mut view, id).unwrap();
        assert_eq!(applied["status"], "applied", "{applied}");
        assert_eq!(view.editor.document().unwrap().id, identity);
        assert_eq!(view.editor.target(), target.as_ref());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            candidate
        );
        assert_eq!(view.scene.as_ref().unwrap().source.header.width, 24);
        assert_eq!(
            view.editor
                .document()
                .unwrap()
                .ini_value("Custom", "Preserve"),
            Some(vec![0xfe, 0x81])
        );
        assert!(!view.editor.refresh && !view.editor.structural_refresh_pending());
        assert!(view.editor.dirty());
        let transaction = view.editor.document().unwrap().history_token(false);
        assert_eq!(
            apply(&mut service, &mut view, id).unwrap()["status"],
            "applied"
        );
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            transaction
        );
        assert!(service.picture(&image, &view).is_err());
        view.editor.history(false, view.scene.as_ref().unwrap());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        view.editor.history(true, view.scene.as_ref().unwrap());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            candidate
        );
        drop(service);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn protected_and_stale_structures_never_publish() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let ctx = egui::Context::default();
        loaded(&mut service, &mut view, &fixture);
        view.editor.refresh = false;
        let before = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let mut call = resize(&mut service, &view, "apply");
        call.arguments["protection_policy"] = json!("preserve_mission");
        let plan = service.prepare_structure(&call, &view, &ctx).unwrap();
        let failed = wait(&mut service, &mut view, plan["plan_id"].as_str().unwrap());
        assert_eq!(failed["status"], "failed", "{failed}");
        assert!(
            failed["error_detail"]
                .as_str()
                .unwrap()
                .contains("mission_content_protected")
        );
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            before
        );
        let call = resize(&mut service, &view, "preview");
        let plan = service.prepare_structure(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        assert_eq!(wait(&mut service, &mut view, id)["status"], "ready");
        view.editor
            .edit_document(view.scene.as_ref().unwrap(), "manual", |d| {
                d.set_ini("Basic", "Author", Some(b"Manual".to_vec()))
            })
            .unwrap();
        assert!(apply(&mut service, &mut view, id).is_err());
        assert_eq!(view.editor.document().unwrap().base.header.width, 20);
        assert_eq!(
            view.editor.document().unwrap().ini_text("Basic", "Author"),
            "Manual"
        );
        drop(service);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn blocked_clipping_has_a_bounded_report_and_discard_cancels_automatic_publication() {
        let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
        let (mut view, root) = super::super::super::super::test_support::view();
        let mut service = Documents::default();
        let ctx = egui::Context::default();
        loaded(&mut service, &mut view, &fixture);
        view.editor
            .edit_document(
                view.scene.as_ref().unwrap(),
                "many spatial impacts",
                |document| {
                    for index in 0..300 {
                        document.waypoint(index, [20, 20])?;
                    }
                    Ok(())
                },
            )
            .unwrap();
        view.editor.refresh = false;
        let original = view.editor.document().unwrap().snapshot().bytes().unwrap();
        let history = view.editor.document().unwrap().history_token(false);
        let revision = view.editor.document().unwrap().edit_revision();
        let mut call = resize(&mut service, &view, "preview");
        call.arguments["operation"] = json!({"op":"resize","width":20,"height":20,"offset":[20,20],"local":[2,2,16,12],"fill_level":0,"delete_outside":false});
        let plan = service.prepare_structure(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        let state = wait(&mut service, &mut view, id);
        assert_eq!(state["status"], "blocked", "{state}");
        assert!(state["structure"]["affected_total"].as_u64().unwrap() > 128);
        assert!(state["structure"]["affected"].as_array().unwrap().len() <= 128);
        let mut report = Call {
            client: call.client.clone(),
            tool: "map_structure_report".into(),
            arguments: state["structure"]["affected_report"]["arguments"].clone(),
        };
        assert_eq!(report.arguments["plan_id"], id);
        let first = service.structure_report(&report).unwrap();
        let mut all = String::new();
        loop {
            let page = service.structure_report(&report).unwrap();
            all.push_str(page["page"]["text"].as_str().unwrap());
            let Some(next) = page["page"]["next_offset"].as_u64() else {
                break;
            };
            report.arguments["offset"] = json!(next);
        }
        let recovered: Value = serde_json::from_str(&all).unwrap();
        assert_eq!(
            recovered.as_array().unwrap().len(),
            state["structure"]["affected_total"].as_u64().unwrap() as usize
        );
        let retained = service
            .plans
            .iter()
            .find(|p| p.id == id)
            .unwrap()
            .structure
            .as_ref()
            .unwrap();
        assert_eq!(
            recovered,
            serde_json::to_value(&retained.summary.affected).unwrap()
        );
        assert_eq!(
            vera20k_core::util::sha256::sha256_hex(all.as_bytes()),
            first["report_sha256"]
        );
        let mut wrong_client = report.clone();
        wrong_client.client = "other-client".into();
        assert!(service.structure_report(&wrong_client).is_err());
        let mut invalid = report.clone();
        invalid.arguments["generation"] = json!(2);
        assert!(service.structure_report(&invalid).is_err());
        for limit in [0, 3, 8193] {
            invalid.arguments = report.arguments.clone();
            invalid.arguments["limit"] = json!(limit);
            assert!(service.structure_report(&invalid).is_err());
        }
        assert_eq!(
            view.editor.document().unwrap().history_token(false),
            history
        );
        assert_eq!(view.editor.document().unwrap().edit_revision(), revision);
        assert!(apply(&mut service, &mut view, id).is_err());
        // A changed live baseline must not revoke the immutable report.
        view.generation += 1;
        report.arguments["offset"] = json!(0);
        assert_eq!(service.structure_report(&report).unwrap(), first);
        let discard_blocked = Call {
            client: call.client.clone(),
            tool: "edit_discard".into(),
            arguments: json!({"plan_id":id,"generation":1,"request_id":"discard-blocked-report"}),
        };
        service.discard(&discard_blocked, &view).unwrap();
        let after_discard = service.structure_report(&report).unwrap();
        assert_eq!(after_discard["candidate_status"], "discarded");
        assert_eq!(after_discard["page"], first["page"]);
        assert_eq!(after_discard["report_sha256"], first["report_sha256"]);
        let mut expired = report.clone();
        expired.arguments["plan_id"] = json!("expired-plan");
        assert!(service.structure_report(&expired).is_err());
        let call = resize(&mut service, &view, "apply");
        let plan = service.prepare_structure(&call, &view, &ctx).unwrap();
        let id = plan["plan_id"].as_str().unwrap();
        let discard = Call {
            client: call.client.clone(),
            tool: "edit_discard".into(),
            arguments: json!({"plan_id":id,"generation":1,"request_id":"cancel-structure"}),
        };
        assert_eq!(
            service.discard(&discard, &view).unwrap()["status"],
            "discarded"
        );
        assert_eq!(wait(&mut service, &mut view, id)["status"], "discarded");
        let not_planned = Call {
            client: call.client.clone(),
            tool: "map_structure_report".into(),
            arguments: json!({"plan_id":id,"generation":1}),
        };
        assert!(service.structure_report(&not_planned).is_err());
        assert_eq!(
            view.editor.document().unwrap().snapshot().bytes().unwrap(),
            original
        );
        drop(service);
        drop(view);
        let _ = std::fs::remove_dir_all(root);
    }
}
