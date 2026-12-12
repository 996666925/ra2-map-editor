//! Real-install binary transport / native snapshot comparison, without a GUI.
//! Usage: building_activity_process_probe EDITOR_EXE GAME_DIR MAP BUILDING OUT_DIR
use anyhow::{Context, Result, bail, ensure};
use ra2_map_assets::{
    assets::{DecodedImage, Install},
    building_activity::BuildingActivitySession,
    building_activity_worker::{WorkerRequest, WorkerSource},
    map_resources::MapResources,
};
use ra2_map_document::document::MapDocument;
use ra2_map_io::{
    building_activity_process::BuildingActivityProcess, preview_process::PreviewProcessLimits,
};
use ra2_map_scene::{map::load_scene, visual::ViewOptions};
use serde_json::json;
use std::{path::PathBuf, sync::Arc, time::Instant};
use vera20k_core::rules::ini_parser::IniFile;

fn equal_image(a: &DecodedImage, b: &DecodedImage) -> Result<()> {
    ensure!(
        serde_json::to_value(&a.info)? == serde_json::to_value(&b.info)?,
        "Image metadata changed in transit"
    );
    ensure!(
        a.rgba == b.rgba && a.indices == b.indices && a.model_remap_gain == b.model_remap_gain,
        "Image bytes changed in transit"
    );
    Ok(())
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 5,
        "usage: building_activity_process_probe EDITOR_EXE GAME_DIR MAP BUILDING OUT_DIR"
    );
    let exe = PathBuf::from(&args[0]).canonicalize()?;
    let game = PathBuf::from(&args[1]).canonicalize()?;
    let path = PathBuf::from(&args[2]).canonicalize()?;
    let id = args[3].to_str().context("building ID must be UTF8")?;
    let out = PathBuf::from(&args[4]);
    std::fs::create_dir_all(&out)?;
    let resources = MapResources::read(&path)?.unwrap_or_default();
    let mut install = Install::open_with_resources(&game, Some(resources.clone()), &|| false)?;
    let scene = load_scene(&mut install, path.to_str().context("map path UTF8")?)?;
    let document = MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|e| anyhow::anyhow!(e.clone()))?
            .clone(),
    );
    let owner = document
        .record_iter()
        .find(|(_, r)| r.section == "Structures" && r.type_id().eq_ignore_ascii_case(id))
        .map(|(key, _)| key)
        .context("map must contain selected building")?;
    ensure!(
        scene.visual.has_building_activity_pose(owner),
        "building has no activity template"
    );
    let bytes = document.snapshot().bytes()?;
    let ini = {
        let _dialect =
            vera20k_core::rules::ares_switch::read_ares_way(install.manager.ships_ares());
        IniFile::from_bytes(&bytes)?
    };
    let multiplayer = ini
        .section_or_empty("Basic")
        .read_bool("MultiplayerOnly", false);
    let source = WorkerSource {
        directory: game,
        resources: Some(resources),
        theater: install.theater_name.clone(),
        bundled_ice: install.theater.uses_bundled_ice(),
        revision: install.revision.id(),
    };
    let open = WorkerRequest::Open {
        source: Box::new(source),
        map: bytes,
        multiplayer,
        mode: None,
        extra_art: None,
        id: id.to_owned(),
    };
    let direct = BuildingActivitySession::open(
        Arc::new(install),
        &ini,
        multiplayer,
        None,
        None,
        id,
        &|| false,
    )?;
    let limits = PreviewProcessLimits::default();
    let prepared = Instant::now();
    let mut process = BuildingActivityProcess::start(&exe, limits, &open, &|| false)?;
    let pid = process.process_id().context("worker PID")?;
    ensure!(
        process.revision() == direct.revision().id(),
        "Wrong worker revision"
    );
    let open_ms = prepared.elapsed().as_millis();
    let mut rows = Vec::new();
    for (tick, health, blackout) in [
        (0, 256, false),
        (1, 256, false),
        (2, 256, false),
        (15, 256, false),
        (30, 256, false),
        (60, 256, false),
        (100, 256, false),
        (15, 64, false),
        (30, 256, true),
        (0, 256, false),
    ] {
        let started = Instant::now();
        let sample = process.sample(health, blackout, tick, &|| false)?;
        let expected = direct.sample(health, blackout, tick, &|| false)?;
        check_sample(&sample, &expected)?;
        let preview = scene.visual.object_preview_building_activity_controlled(
            owner,
            &sample.pose,
            &|| false,
        )?;
        let raster = preview.render_controlled(ViewOptions::default(), &|| false)?;
        let file = format!(
            "sample-{}-tick-{tick}-health-{health}-blackout-{blackout}.png",
            rows.len()
        );
        image::save_buffer(
            out.join(&file),
            &raster.rgba,
            raster.size[0],
            raster.size[1],
            image::ColorType::Rgba8,
        )?;
        rows.push(json!({"tick":tick,"health":health,"blackout":blackout,"elapsed_ms":started.elapsed().as_millis(),"size":raster.size,"file":file,
            "slots":sample.slots.iter().map(|slot|json!({"slot":slot.native_slot,"frame":slot.sample.frame,"drawable_frame":slot.sample.drawable_frame,"rate_reload":slot.sample.metadata.rate_reload})).collect::<Vec<_>>(), "identical_to_direct":true}));
    }
    process.close(&|| false)?;
    drop(process);
    let report = json!({"passed":true,"scope":"real installation and isolated native building session, exact binary snapshots versus direct sampler and scene substitution; no GUI or original-game pixel parity",
        "worker_pid":pid,"engine_revision":"d95a671860ba95ed9e6230e244f99422022490cf","resource_revision":direct.revision().id(),"memory_limit":limits.memory_bytes,"request_timeout_ms":limits.request_timeout.as_millis(),"open_ms":open_ms,"samples":rows});
    std::fs::write(out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
fn check_sample(
    sample: &ra2_map_assets::building_activity::BuildingActivitySample,
    expected: &ra2_map_assets::building_activity::BuildingActivitySample,
) -> Result<()> {
    ensure!(
        sample.tick == expected.tick
            && sample.body_frame == expected.body_frame
            && sample.damaged == expected.damaged,
        "Sample metadata differs"
    );
    ensure!(
        sample.slots.len() == expected.slots.len(),
        "Slot count differs"
    );
    for (a, b) in sample.slots.iter().zip(&expected.slots) {
        ensure!(
            a.native_slot == b.native_slot && a.sample == b.sample,
            "Native slot clocks differ"
        );
    }
    equal_image(&sample.pose.body, &expected.pose.body)?;
    match (&sample.pose.shadow, &expected.pose.shadow) {
        (None, None) => (),
        (Some(a), Some(b)) => equal_image(a, b)?,
        _ => bail!("Shadow presence differs"),
    }
    Ok(())
}
