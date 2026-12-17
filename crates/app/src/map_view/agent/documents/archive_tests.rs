use super::tests::{apply, request, wait};
use super::*;

pub(super) fn write_archive(path: &Path, member: &str, bytes: &[u8]) {
    let mut mix = Vec::new();
    mix.extend_from_slice(&0u32.to_le_bytes());
    mix.extend_from_slice(&1u16.to_le_bytes());
    mix.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    mix.extend_from_slice(&vera20k_core::assets::mix_hash::mix_hash(member).to_le_bytes());
    mix.extend_from_slice(&0u32.to_le_bytes());
    mix.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    mix.extend_from_slice(bytes);
    if path.exists() {
        // Keep any mapped backing file until the fixture is cleaned up.
        let retired = path.with_extension(ra2_map_mcp::identity("retired-mix"));
        std::fs::rename(path, retired).unwrap();
    }
    std::fs::write(path, mix).unwrap();
}

pub(super) fn archive_fixture() -> (ra2_map_assets::test_support::Fixture, String, Vec<u8>) {
    let fixture = ra2_map_assets::test_support::Fixture::with_startup_archives();
    let name = format!("archived-{}.map", ra2_map_mcp::identity("map"));
    let bytes = crate::new_map::NewMapOptions {
        title: "Archive original".into(),
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    write_archive(&fixture.0.join("localmd.mix"), &name, &bytes);
    (fixture, name, bytes)
}

#[test]
fn archive_open_reload_and_save_as_keep_explicit_source_and_original_bytes() {
    let (fixture, name, bytes) = archive_fixture();
    let (mut view, root) = super::super::super::test_support::view();
    let original_id = view.editor.document().unwrap().id;
    let mut service = Documents::default();
    let call = request(
        &mut service,
        &view,
        json!({"op":"open","directory":fixture.0,"path":name,"source":"archive"}),
        "preview",
    );
    let plan = service
        .prepare(&call, &view, &egui::Context::default())
        .unwrap();
    let id = plan["plan_id"].as_str().unwrap();
    let ready = wait(&mut service, &mut view, id);
    assert_eq!(ready["status"], "ready", "{ready}");
    assert_eq!(
        ready["map"]["source"],
        json!({"kind":"archive","name":name})
    );
    assert!(ready["map"]["target"].is_null());
    assert_eq!(view.editor.document().unwrap().id, original_id);
    assert_eq!(
        apply(&mut service, &mut view, id).unwrap()["status"],
        "applied"
    );
    assert!(view.editor.target().is_none());
    assert!(!view.editor.dirty());
    assert_eq!(view.editor.loaded_source().unwrap().1.as_ref(), bytes);
    assert_eq!(
        view.editor.reload_input(),
        Some(MapInput::Archive { name: name.clone() })
    );

    // A same-name loose map cannot change the recorded source on reload.
    std::fs::write(fixture.0.join(&name), b"not the archive map").unwrap();
    let call = request(&mut service, &view, json!({"op":"reload"}), "apply");
    let plan = service
        .prepare(&call, &view, &egui::Context::default())
        .unwrap();
    assert_eq!(
        wait(&mut service, &mut view, plan["plan_id"].as_str().unwrap())["status"],
        "applied"
    );
    assert_eq!(view.editor.loaded_source().unwrap().1.as_ref(), bytes);
    assert!(view.editor.target().is_none());

    let saved = root.join("archive-copy.map");
    view.editor.save_to(saved.clone());
    let until = Instant::now() + Duration::from_secs(20);
    while view.editor.saving {
        view.editor.poll(&egui::Context::default());
        assert!(Instant::now() < until, "save timed out");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(view.editor.target(), Some(&saved), "{}", view.editor.status);
    assert_eq!(
        view.editor.reload_input(),
        Some(MapInput::Disk {
            path: saved.clone()
        })
    );
    assert_eq!(view.editor.loaded_source().unwrap().1.as_ref(), bytes);
    let call = request(&mut service, &view, json!({"op":"reload"}), "apply");
    let plan = service
        .prepare(&call, &view, &egui::Context::default())
        .unwrap();
    assert_eq!(
        wait(&mut service, &mut view, plan["plan_id"].as_str().unwrap())["status"],
        "applied"
    );
    assert_eq!(view.editor.target(), Some(&saved.canonicalize().unwrap()));
    assert_eq!(
        view.editor.loaded_source().unwrap().1.as_ref(),
        std::fs::read(saved).unwrap()
    );
}

#[test]
fn archive_changed_after_preparation_and_cancelled_candidate_preserve_live_map() {
    let (fixture, name, bytes) = archive_fixture();
    let (mut view, _root) = super::super::super::test_support::view();
    let original_id = view.editor.document().unwrap().id;
    let mut service = Documents::default();
    let call = request(
        &mut service,
        &view,
        json!({"op":"open","directory":fixture.0,"path":name,"source":"archive"}),
        "preview",
    );
    let plan = service
        .prepare(&call, &view, &egui::Context::default())
        .unwrap();
    let id = plan["plan_id"].as_str().unwrap();
    assert_eq!(wait(&mut service, &mut view, id)["status"], "ready");
    write_archive(
        &fixture.0.join("localmd.mix"),
        &name,
        &[bytes, b"\n; changed".to_vec()].concat(),
    );
    assert_eq!(
        apply(&mut service, &mut view, id).unwrap()["status"],
        "failed"
    );
    assert_eq!(view.editor.document().unwrap().id, original_id);
    let call = request(
        &mut service,
        &view,
        json!({"op":"open","directory":fixture.0,"path":name,"source":"archive"}),
        "preview",
    );
    let plan = service
        .prepare(&call, &view, &egui::Context::default())
        .unwrap();
    let id = plan["plan_id"].as_str().unwrap();
    assert_eq!(wait(&mut service, &mut view, id)["status"], "ready");
    service
        .discard(
            &Call {
                client: call.client.clone(),
                tool: "edit_discard".into(),
                arguments: json!({"plan_id":id,"generation":1,"request_id":"cancel-archive"}),
            },
            &view,
        )
        .unwrap();
    assert_eq!(
        service.status(&call.client, id, &view)["status"],
        "discarded"
    );
    assert!(apply(&mut service, &mut view, id).is_err());
    assert_eq!(view.editor.document().unwrap().id, original_id);
}

#[test]
fn archive_resource_change_rejects_publication_even_when_member_is_unchanged() {
    let (fixture, name, _) = archive_fixture();
    let (mut view, _root) = super::super::super::test_support::view();
    let original = view.editor.document().unwrap().id;
    let mut service = Documents::default();
    let call = request(
        &mut service,
        &view,
        json!({"op":"open","directory":fixture.0,"path":name,"source":"archive"}),
        "preview",
    );
    let plan = service
        .prepare(&call, &view, &egui::Context::default())
        .unwrap();
    let id = plan["plan_id"].as_str().unwrap();
    assert_eq!(wait(&mut service, &mut view, id)["status"], "ready");
    std::fs::write(fixture.0.join("rulesmd.ini"), b"[General]\nCost=111\n").unwrap();
    assert_eq!(
        apply(&mut service, &mut view, id).unwrap()["status"],
        "failed"
    );
    assert_eq!(view.editor.document().unwrap().id, original);
}

#[test]
fn document_source_contract_defaults_to_disk_and_rejects_ambiguous_archive_paths() {
    assert!(matches!(
        serde_json::from_value::<DocumentOperation>(
            json!({"op":"open","directory":"C:/game","path":"missing.map"})
        )
        .unwrap(),
        DocumentOperation::Open {
            source: DocumentSource::Disk,
            ..
        }
    ));
    assert!(
        serde_json::from_value::<DocumentOperation>(
            json!({"op":"open","directory":"C:/game","path":"map.map","source":"auto"})
        )
        .is_err()
    );
    let (mut view, _root) = super::super::super::test_support::view();
    let (fixture, name, _) = archive_fixture();
    let mut service = Documents::default();
    for operation in [
        json!({"op":"open","directory":fixture.0,"path":name}),
        json!({"op":"open","directory":fixture.0,"path":"../map.map","source":"archive"}),
        json!({"op":"open","directory":fixture.0,"path":"C:\\map.map","source":"archive"}),
    ] {
        let call = request(&mut service, &view, operation, "preview");
        assert!(
            service
                .prepare(&call, &view, &egui::Context::default())
                .is_err()
        );
    }
    // Ensure no stale work was queued by invalid selectors.
    assert!(
        service
            .poll(&mut view, &egui::Context::default())
            .is_empty()
    );
}
