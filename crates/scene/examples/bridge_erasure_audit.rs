//! Inspect erasure of bridgeheads in a saved map. Args: GAME MAP OUTPUT.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::document::{MapDocument, Target, Value};
use ra2_map_scene::{
    bridge_tools,
    map::{MapScene, load_scene_bytes},
    terrain_tools::value,
    visual::ViewOptions,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Instant,
};
use vera20k_core::map::bridge_facts::high_bridge_stamp_for_overlay;
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;
fn render(
    install: &mut Install,
    doc: &MapDocument,
    out: &Path,
    name: &str,
    region: [u16; 4],
) -> Result<()> {
    let bytes = doc.snapshot().bytes()?;
    std::fs::write(out.join(format!("{name}.yrm")), &bytes)?;
    let scene = load_scene_bytes(install, name, "erasure audit".into(), bytes, Instant::now())?;
    let mut bounds = egui::Rect::NOTHING;
    for c in &scene.cells {
        if (region[0]..=region[1]).contains(&c.rx)
            && (region[2]..=region[3]).contains(&c.ry)
            && let Some(r) = scene.cell_rect(c)
        {
            bounds = bounds.union(r);
        }
    }
    bounds = bounds.expand(90.);
    let scale = (1600. / bounds.width().max(bounds.height())).min(1.);
    let size = [
        (bounds.width() * scale).ceil() as u32,
        (bounds.height() * scale).ceil() as u32,
    ];
    let rgba = scene.visual.raster(
        bounds,
        size,
        ViewOptions {
            lighting: false,
            ..Default::default()
        },
    )?;
    image::save_buffer(
        out.join(format!("{name}.png")),
        &rgba,
        size[0],
        size[1],
        image::ColorType::Rgba8,
    )?;
    Ok(())
}
fn bridgeheads(scene: &MapScene, doc: &MapDocument) -> Result<BTreeSet<(u16, [u16; 2])>> {
    let ids = scene
        .palette
        .tile_ids
        .context("missing theater tile IDs")?
        .cliffs;
    let mut heads = BTreeSet::new();
    for c in &scene.cells {
        let at = [c.rx, c.ry];
        let v = value(doc, scene, at);
        if v.sub != 0 {
            continue;
        }
        let Some(&id) = scene.palette.raw_ids.get(&v.tile) else {
            continue;
        };
        if [ids.bridge_set, ids.wood_bridge_set]
            .into_iter()
            .flatten()
            .any(|b| (b..b + 16).contains(&id))
            && bridge_tools::erase_head(doc, scene, at)?.is_some()
        {
            heads.insert((id, at));
        }
    }
    Ok(heads)
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let game = PathBuf::from(args.next().context("GAME required")?);
    let source = PathBuf::from(args.next().context("MAP required")?);
    let output = PathBuf::from(args.next().context("OUTPUT required")?);
    ensure!(args.next().is_none(), "usage: GAME MAP OUTPUT");
    let mut install = Install::open_with_resources(&game, None, &|| false)?;
    let bytes = std::fs::read(&source)?;
    let scene = load_scene_bytes(
        &mut install,
        "source.yrm",
        source.display().to_string(),
        bytes,
        Instant::now(),
    )?;
    let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let out = output.as_path();
    std::fs::create_dir_all(out)?;
    let heads = bridgeheads(&scene, &doc)?;
    ensure!(!heads.is_empty(), "no bridgeheads found");
    let before = doc.snapshot().bytes()?;
    let mut reports = Vec::new();
    let mut region = [u16::MAX, 0, u16::MAX, 0];
    for &(_, at) in &heads {
        region[0] = region[0].min(at[0].saturating_sub(8));
        region[1] = region[1].max(at[0] + 12);
        region[2] = region[2].min(at[1].saturating_sub(8));
        region[3] = region[3].max(at[1] + 12);
    }
    render(&mut install, &doc, out, "before", region)?;
    for &(id, at) in &heads {
        let p = bridge_tools::erase_head(&doc, &scene, at)?.context("not a head")?;
        let cliffs: Vec<_> = p
            .cliffs
            .iter()
            .map(|s| serde_json::json!({"tile":s.tile,"origin":s.origin,"base":s.base}))
            .collect();
        reports.push(serde_json::json!({
            "tile":id, "origin":at, "terrain_cells":p.edits.len(), "cliffs":cliffs,
        }));
        p.apply(&mut doc)?;
    }
    for c in &scene.cells {
        let at = [c.rx, c.ry];
        if high_bridge_stamp_for_overlay(doc.overlay(at).0).is_some() {
            doc.set(Target::Overlay(at), Some(Value::Overlay(NO_OVERLAY_ID, 0)))?;
        }
    }
    doc.commit("erase bridgeheads and deck");
    let after = doc.snapshot().bytes()?;
    doc.undo();
    ensure!(
        doc.snapshot().bytes()? == before,
        "undo differs from source"
    );
    doc.redo();
    ensure!(
        doc.snapshot().bytes()? == after,
        "redo differs from erased map"
    );
    render(&mut install, &doc, out, "after", region)?;
    let reloaded = load_scene_bytes(
        &mut install,
        "after.yrm",
        "reload".into(),
        after,
        Instant::now(),
    )?;
    let reopened = MapDocument::new(reloaded.source.edit_base.as_ref().unwrap().clone());
    ensure!(
        bridgeheads(&reloaded, &reopened)?.is_empty(),
        "bridgeheads survived reload"
    );
    let report =
        serde_json::json!({"source":source,"heads":reports,"engine_reload":true,"undo_redo":true});
    std::fs::write(out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
