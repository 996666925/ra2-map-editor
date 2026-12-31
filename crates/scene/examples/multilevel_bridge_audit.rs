//! Render the VERA crossing before and after editing only the lower bridge.
//! Arguments: GAME_DIR multilevel-high-bridges.map NEW_OUTPUT_DIRECTORY
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::{
    bridge_layers::{Condition, Layers},
    document::MapDocument,
    lighting::Profile,
};
use ra2_map_scene::{map::load_scene_bytes_interactive_controlled, visual::ViewOptions};
use std::{fs, path::PathBuf, time::Instant};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let dir = PathBuf::from(args.next().context("game directory")?);
    let file = PathBuf::from(args.next().context("crossing map")?);
    let out = PathBuf::from(args.next().context("new output directory")?);
    fs::create_dir(&out)?;
    let mut install = Install::open_with_resources(&dir, None, &|| false)?;
    let mut bytes = fs::read(file)?;
    for (name, condition, next) in [
        ("gap", Condition::Missing, Condition::Damaged),
        ("damaged", Condition::Damaged, Condition::Intact),
        ("restored", Condition::Intact, Condition::Missing),
    ] {
        let scene = load_scene_bytes_interactive_controlled(
            &mut install,
            "crossing.map",
            "audit".into(),
            bytes.clone(),
            Instant::now(),
            Profile::Normal,
            &|| false,
        )?;
        let mut doc = MapDocument::new(
            scene
                .source
                .edit_base
                .as_ref()
                .map_err(|s| anyhow::anyhow!("{s}"))?
                .clone(),
        );
        let layers = Layers::read(&doc)?;
        layers.validate(&doc)?;
        ensure!(layers.spans.len() == 2 && layers.huts.len() == 4);
        ensure!(
            layers.condition(12, 11) == condition && layers.condition(27, 11) == Condition::Intact
        );
        for (&at, binding) in &layers.huts {
            ensure!(
                doc.record_iter()
                    .any(|(_, r)| r.cell() == Some(at) && r.type_id() == "CABHUT")
            );
            ensure!(layers.spans[&binding.id].near_bank(binding.far, at));
        }
        let projected = scene
            .visual
            .draws
            .iter()
            .filter(|draw| draw.layer == 1 && draw.writes)
            .count();
        ensure!(
            projected == layers.art().count(),
            "{projected} bridge rows rendered, {} expected",
            layers.art().count()
        );
        let rect = egui::Rect::from_min_size(egui::pos2(-840., 510.), egui::vec2(1680., 765.));
        let pixels = scene
            .visual
            .raster(rect, [1680, 765], ViewOptions::default())?;
        image::save_buffer(
            out.join(format!("{name}.png")),
            &pixels,
            1680,
            765,
            image::ColorType::Rgba8,
        )?;
        fs::write(out.join(format!("{name}.map")), &bytes)?;
        layers.set_condition(&mut doc, 12, 11, next)?;
        doc.commit("change lower deck");
        let after = doc.snapshot().bytes()?;
        doc.undo();
        ensure!(doc.snapshot().bytes()? == bytes);
        doc.redo();
        ensure!(doc.snapshot().bytes()? == after);
        println!("{name}: {projected} bridge rows, four bound huts, undo/redo OK");
        bytes = after;
    }
    fs::write(out.join("roundtrip.map"), bytes)?;
    author_crossing(&mut install, &out)?;
    Ok(())
}

// Exercise the same bridgehead fitter used by dragging on two pairs of
// plateaus. A hand-written span alone would not catch bad end offsets.
fn author_crossing(install: &mut Install, out: &std::path::Path) -> Result<()> {
    use ra2_map_document::new_map::NewMapOptions;
    use ra2_map_scene::{
        bridge_tools::{BridgeKind, plan_layers},
        cliff_tools,
    };
    let bytes = NewMapOptions {
        width: 80,
        height: 80,
        level: 4,
        ..Default::default()
    }
    .bytes()?;
    // Blank maps need the completed authoring palette before the bridge tool
    // can check bridgehead templates and the overlay frame registry.
    let scene = ra2_map_scene::map::load_scene_bytes(
        install,
        "banks.map",
        "audit".into(),
        bytes,
        Instant::now(),
    )?;
    let mut doc = MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|s| anyhow::anyhow!("{s}"))?
            .clone(),
    );
    for (a, b, base) in [
        ([51, 73], [67, 87], 4),
        ([93, 73], [109, 87], 4),
        ([68, 45], [92, 69], 4),
        ([68, 91], [92, 115], 4),
        ([73, 50], [87, 64], 8),
        ([73, 96], [87, 110], 8),
    ] {
        cliff_tools::plan(&doc, &scene, cliff_tools::rectangle(a, b), base)
            .with_context(|| format!("plateau {a:?} to {b:?}"))?
            .apply(&mut doc)?;
    }
    doc.commit("banks");
    for (a, b, kind) in [
        ([62, 80], [99, 80], BridgeKind::HighConcrete),
        ([80, 58], [80, 102], BridgeKind::HighWood),
    ] {
        let (preview, plan) = plan_layers(&doc, &scene, a, b, kind, true, None)
            .with_context(|| format!("bridge {a:?} to {b:?}"))?;
        plan.apply(&mut doc, &preview.plan)?;
        doc.commit("span");
    }
    let bytes = doc.snapshot().bytes()?;
    fs::write(out.join("authored.map"), &bytes)?;
    let scene = load_scene_bytes_interactive_controlled(
        install,
        "authored.map",
        "audit".into(),
        bytes,
        Instant::now(),
        Profile::Normal,
        &|| false,
    )?;
    let reopened = MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|s| anyhow::anyhow!("{s}"))?
            .clone(),
    );
    let layers = Layers::read(&reopened)?;
    layers.validate(&reopened)?;
    ensure!(layers.huts.len() == 4);
    let levels: Vec<_> = layers
        .art()
        .filter_map(|(p, _, _, z)| (p == [80, 80]).then_some(z))
        .collect();
    ensure!(levels == [8, 12]);
    let rect = egui::Rect::from_min_size(egui::pos2(-1080., 1660.), egui::vec2(2160., 1200.));
    let pixels = scene
        .visual
        .raster(rect, [2160, 1200], ViewOptions::default())?;
    image::save_buffer(
        out.join("authored.png"),
        &pixels,
        2160,
        1200,
        image::ColorType::Rgba8,
    )?;
    println!("authored: two fitted bridges at {levels:?}, four new huts");
    Ok(())
}
