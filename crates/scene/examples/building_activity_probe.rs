//! Explicit-time building activity probe through production Rules, SHP decode,
//! scene substitution and native CPU depth/raster. Not original-game parity.
//! Usage: building_activity_probe GAME_DIR MAP OUT_DIR BUILDING X Y
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{
    assets::Install, building_activity::BuildingActivitySession, map_resources::MapResources,
};
use ra2_map_document::document::MapDocument;
use ra2_map_scene::{
    map::{load_scene, load_scene_bytes},
    visual::ViewOptions,
};
use serde_json::json;
use std::{path::PathBuf, sync::Arc, time::Instant};
use vera20k_core::rules::ini_parser::IniFile;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 6,
        "usage: building_activity_probe GAME_DIR MAP OUT_DIR BUILDING X Y"
    );
    let game = PathBuf::from(&args[0]).canonicalize()?;
    let input = PathBuf::from(&args[1]).canonicalize()?;
    let out = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&out)?;
    let id = args[3].to_str().context("building ID must be UTF8")?;
    let cell = [
        args[4].to_str().context("X")?.parse()?,
        args[5].to_str().context("Y")?.parse()?,
    ];
    let resources = MapResources::read(&input)?.unwrap_or_default();
    let mut install = Install::open_with_resources(&game, Some(resources), &|| false)?;
    let original = load_scene(&mut install, input.to_str().context("map UTF8")?)?;
    let mut doc = MapDocument::new(
        original
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!(error.clone()))
            .context("map edit base")?
            .clone(),
    );
    doc.add_record("Structures", cell, "Americans", id)?;
    doc.commit("add activity probe building");
    let bytes = doc.snapshot().bytes()?;
    std::fs::write(out.join("building-activity.map"), &bytes)?;
    let scene = load_scene_bytes(
        &mut install,
        "building-activity.map",
        "activity probe".into(),
        bytes.clone(),
        Instant::now(),
    )?;
    let doc = MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!(error.clone()))
            .context("probe edit base")?
            .clone(),
    );
    let owner = doc
        .record_iter()
        .find(|(_, r)| {
            r.section == "Structures"
                && r.type_id().eq_ignore_ascii_case(id)
                && r.cell() == Some(cell)
        })
        .map(|(id, _)| id)
        .context("probe building owner")?;
    ensure!(
        scene.visual.has_building_activity_pose(owner),
        "probe building has no published body template"
    );
    let ini = IniFile::from_bytes(&bytes)?;
    let multiplayer = ini
        .section_or_empty("Basic")
        .read_bool("MultiplayerOnly", false);
    let session = BuildingActivitySession::open(
        Arc::new(install),
        &ini,
        multiplayer,
        None,
        None,
        id,
        &|| false,
    )?;
    let mut rows = Vec::new();
    let mut baseline = None;
    for tick in [0, 1, 2, 15, 30, 60, 100] {
        let start = Instant::now();
        let sample = session.sample(256, false, tick, &|| false)?;
        let preview = scene.visual.object_preview_building_activity_controlled(
            owner,
            &sample.pose,
            &|| false,
        )?;
        let raster = preview.render_controlled(ViewOptions::default(), &|| false)?;
        let file = format!("tick-{tick:04}.png");
        image::save_buffer(
            out.join(&file),
            &raster.rgba,
            raster.size[0],
            raster.size[1],
            image::ColorType::Rgba8,
        )?;
        let changed = baseline.as_ref().map(|(size, rgba): &([u32; 2], Vec<u8>)| {
            if *size == raster.size {
                Some(
                    rgba.iter()
                        .zip(&raster.rgba)
                        .filter(|(a, b)| a != b)
                        .count(),
                )
            } else {
                None
            }
        });
        if baseline.is_none() {
            baseline = Some((raster.size, raster.rgba.clone()));
        }
        rows.push(json!({"tick":tick,"file":file,"size":raster.size,
            "bounds":[preview.bounds().min.x,preview.bounds().min.y,preview.bounds().max.x,preview.bounds().max.y],
            "elapsed_ms":start.elapsed().as_millis(),"changed_rgba_bytes_from_zero_same_size":changed,
            "slots":sample.slots.iter().map(|s|json!({"slot":s.native_slot,"type":s.sample.metadata.animation_type,
                "frame":s.sample.frame,"drawable_frame":s.sample.drawable_frame,"rate_reload":s.sample.metadata.rate_reload,
                "binary_frame":s.sample.binary_frame})).collect::<Vec<_>>() }));
    }
    let report = json!({"scope":"fresh completed unoccupied building slots; actual installed assets/Rules, no live power lifecycle or original-game parity",
        "engine_revision":"dcdef05233ccca9a29dfdc3b0e2d158f874f5cc4","source":input,"building":id,"cell":cell,
        "resource_revision":session.revision().id(),"samples":rows});
    std::fs::write(out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
