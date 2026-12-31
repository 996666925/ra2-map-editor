use super::*;

fn pending(tool: &str, arguments: Value) -> (Pending, mpsc::Receiver<Value>) {
    let (reply, result) = mpsc::sync_channel(2);
    let call = Call {
        client: "dispatch-test".into(),
        tool: tool.into(),
        arguments,
    };
    (Pending { call, reply }, result)
}

#[test]
fn only_an_accepted_image_request_transfers_its_reply_channel() {
    let (send, jobs) = mpsc::sync_channel(1);
    let worker = (send, mpsc::channel().1);
    let queue = |worker: Option<&ImageWorker<()>>, input| {
        let (pending, replies) = pending("editor_image", json!({}));
        images::enqueue(worker, pending, input, "unavailable", "busy");
        replies
    };
    let invalid = queue(None, Err(failure("image_rejected", "invalid")));
    assert_eq!(
        invalid.try_recv().unwrap()["error"]["code"],
        "image_rejected"
    );
    let missing = queue(None, Ok(()));
    assert_eq!(
        missing.try_recv().unwrap()["error"]["code"],
        "image_unavailable"
    );
    let accepted = queue(Some(&worker), Ok(()));
    assert_eq!(accepted.try_recv(), Err(mpsc::TryRecvError::Empty));
    let full = queue(Some(&worker), Ok(()));
    assert_eq!(
        full.try_recv().unwrap()["error"]["code"],
        "image_queue_busy"
    );
    let (job, ()) = jobs.try_recv().unwrap();
    job.reply.send(json!("ready")).unwrap();
    assert_eq!(accepted.try_recv().unwrap(), "ready");
    drop(jobs);
    let disconnected = queue(Some(&worker), Ok(()));
    assert_eq!(
        disconnected.try_recv().unwrap()["error"]["code"],
        "image_queue_busy"
    );
}

#[test]
fn application_handoff_validates_before_queueing_and_replays_only_exact_retries() {
    let (mut view, root) = crate::map_view::test_support::view();
    let mut agent = AgentUi::default();
    let ctx = egui::Context::default();
    let send = |agent: &mut AgentUi, view: &mut MapView, operations: Value| {
        let (pending, replies) = pending(
            "editor_map_view_edit",
            json!({
                "context_id": "view-context",
                "request_id": "same-id",
                "operations": operations,
            }),
        );
        agent.dispatch(pending, None, view, &ctx);
        replies
    };

    let invalid = send(&mut agent, &mut view, json!([]));
    assert_eq!(
        invalid.try_recv().unwrap()["error"]["code"],
        "invalid_arguments"
    );
    assert!(agent.take_application_request().is_none());

    let operations = json!([{"op": "cancel_interaction"}]);
    let first = send(&mut agent, &mut view, operations.clone());
    assert_eq!(first.try_recv(), Err(mpsc::TryRecvError::Empty));
    let pending = agent.take_application_request().unwrap();
    let result = json!({"applied": true});
    agent.finish_application_request(pending, result.clone());
    assert_eq!(first.try_recv().unwrap(), result);
    assert_eq!(first.try_recv(), Err(mpsc::TryRecvError::Disconnected));

    let retry = send(&mut agent, &mut view, operations);
    assert_eq!(retry.try_recv().unwrap(), result);
    let conflict = send(&mut agent, &mut view, json!([{"op": "clipboard_clear"}]));
    assert_eq!(
        conflict.try_recv().unwrap()["error"]["code"],
        "request_id_conflict"
    );
    assert!(agent.take_application_request().is_none());
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_retry_and_job_lookup_use_the_durable_receipt_after_restart() {
    let (mut view, root) = crate::map_view::test_support::view();
    let (retry, response) = pending(
        "file_apply",
        json!({
            "file_plan_id": "saved-plan", "generation": 1, "request_id": "saved-write",
        }),
    );
    let saved = json!({"status": "completed", "applied": true});
    AgentUi::new(&root)
        .files
        .journal()
        .unwrap()
        .record(&retry.call, saved.clone())
        .unwrap();

    let mut agent = AgentUi::new(&root);
    let ctx = egui::Context::default();
    agent.dispatch(retry, None, &mut view, &ctx);
    assert_eq!(response.try_recv().unwrap(), saved);
    let (lookup, response) = pending(
        "editor_job",
        json!({"op": "get", "reference": "saved-write"}),
    );
    agent.dispatch(lookup, None, &mut view, &ctx);
    assert_eq!(response.try_recv().unwrap(), saved);

    drop(agent);
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn transient_editor_guards_do_not_consume_the_request_id() {
    let (mut view, root) = crate::map_view::test_support::view();
    let mut agent = AgentUi::default();
    let ctx = egui::Context::default();
    let mut attempt = |view: &mut MapView| {
        let (pending, reply) = pending(
            "edit_discard",
            json!({
                "plan_id": "unknown", "generation": 1, "request_id": "discard",
            }),
        );
        agent.dispatch(pending, None, view, &ctx);
        reply.try_recv().unwrap()
    };
    assert_eq!(attempt(&mut view)["error"]["code"], "no_map");
    view.scene = Some(crate::test_support::terrain_scene());
    view.loading = true;
    assert_eq!(attempt(&mut view)["error"]["code"], "editor_busy");
    view.loading = false;
    let rejected = attempt(&mut view);
    assert!(rejected["error"]["code"].is_string(), "{rejected}");
    assert_ne!(rejected["error"]["code"], "editor_busy");
    assert_ne!(rejected["error"]["code"], "no_map");
    drop(view);
    std::fs::remove_dir_all(root).unwrap();
}
