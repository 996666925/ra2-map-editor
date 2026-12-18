//! Author and verify a continuous preview terrain patch through production tools.
//! Usage: preview_continuous_terrain_audit GAME_DIR INPUT_MAP OUTPUT_DIR
//! No resolved-grid injection or TMP alpha/palette modification.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{assets::Install, map_resources::MapResources};
use ra2_map_document::document::{Cell, MapDocument};
use ra2_map_scene::{
    map::{MapScene, load_scene},
    terrain_tools::{self, HeightChange, TerrainMode},
    visual::ViewOptions,
};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};
use vera20k_core::map::{
    corner_heights::{CornerCells, CornerGrid},
    rmg::phases::hills_corners::RMG_HEIGHTS,
};
use vera20k_core::rules::overlay_types::NO_OVERLAY_ID;

struct Patch<'a> {
    scene: &'a MapScene,
}
impl CornerCells for Patch<'_> {
    fn in_diamond(&self, x: i32, y: i32) -> bool {
        u16::try_from(x)
            .ok()
            .zip(u16::try_from(y).ok())
            .is_some_and(|(x, y)| {
                self.scene
                    .resolved_terrain()
                    .is_some_and(|g| g.cell(x, y).is_some())
            })
    }
    fn level_slope(&self, x: i32, y: i32) -> (i32, u8) {
        self.scene
            .resolved_terrain()
            .and_then(|g| {
                g.cell(x as u16, y as u16)
                    .map(|c| (i32::from(c.level), c.slope_type))
            })
            .unwrap_or((0, 0))
    }
    fn editable(&self, _x: i32, _y: i32) -> bool {
        true
    }
}
fn document(scene: &MapScene) -> Result<MapDocument> {
    Ok(MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|e| anyhow::anyhow!(e.clone()))?
            .clone(),
    ))
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 3,
        "usage: preview_continuous_terrain_audit GAME_DIR INPUT_MAP OUTPUT_DIR"
    );
    let input = PathBuf::from(&args[1]).canonicalize()?;
    let out = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&out)?;
    let output = out.canonicalize()?.join("continuous-terrain.map");
    ensure!(input != output, "must not replace input");
    let resources = MapResources::read(&input)?.unwrap_or_default();
    let mut install =
        Install::open_with_resources(&PathBuf::from(&args[0]), Some(resources.clone()), &|| false)?;
    let scene = load_scene(&mut install, input.to_str().context("input UTF-8")?)?;
    let baseline = document(&scene)?;
    let terrain = scene.resolved_terrain().context("resolved terrain")?;
    let occupied: BTreeSet<_> = baseline
        .record_iter()
        .filter_map(|(_, r)| r.cell())
        .collect();
    let ids = scene.palette.tile_ids.context("height palette")?;
    let mut chosen = None;
    // A 17x17 clear apron bounds all propagation for a three-level 3x3 hill.
    for c in &scene.cells {
        let center = [c.rx, c.ry];
        if center.iter().any(|&v| !(10..=u16::MAX - 10).contains(&v)) {
            continue;
        }
        let apron: BTreeSet<Cell> = (-8_i32..=8)
            .flat_map(|dx| {
                (-8_i32..=8).map(move |dy| {
                    [
                        (i32::from(center[0]) + dx) as u16,
                        (i32::from(center[1]) + dy) as u16,
                    ]
                })
            })
            .collect();
        let base = terrain.cell(c.rx, c.ry).context("candidate cell")?.level;
        if base > 6
            || !apron.iter().all(|&at| {
                !occupied.contains(&at)
                    && baseline.overlay(at).0 == NO_OVERLAY_ID
                    && baseline.check_cell(at).is_ok()
                    && scene
                        .playfield
                        .contains_geometry_packed(i32::from(at[0]), i32::from(at[1]))
                    && terrain.cell(at[0], at[1]).is_some_and(|r| {
                        r.slope_type == 0
                            && r.level == base
                            && r.final_tile_index == ids.clear
                            && r.bridge_facts.raw_flags == 0
                    })
            })
        {
            continue;
        }
        let selected: BTreeSet<_> = (-1_i32..=1)
            .flat_map(|dx| {
                (-1_i32..=1).map(move |dy| {
                    [
                        (i32::from(center[0]) + dx) as u16,
                        (i32::from(center[1]) + dy) as u16,
                    ]
                })
            })
            .collect();
        let mut doc = document(&scene)?;
        let Ok(changed) = terrain_tools::height_with_change(
            &mut doc,
            &scene,
            &selected,
            TerrainMode::Raise,
            0,
            true,
            HeightChange::Step(3),
        ) else {
            continue;
        };
        if changed.is_empty() || !changed.iter().all(|at| apron.contains(at)) {
            continue;
        }
        doc.commit("Continuous preview terrain through public smooth height tool");
        chosen = Some((center, apron, changed, doc));
        break;
    }
    let (center, apron, changed, doc) =
        chosen.context("no safe clear 17x17 site for bounded continuous hill")?;
    std::fs::write(&output, doc.snapshot().bytes()?)?;
    resources.write(&output)?;
    let reopened = MapResources::read(&output)?.context("saved resources")?;
    let mut install =
        Install::open_with_resources(&PathBuf::from(&args[0]), Some(reopened), &|| false)?;
    let reloaded = load_scene(&mut install, output.to_str().context("output UTF-8")?)?;
    let rdoc = document(&reloaded)?;
    let grid = reloaded.resolved_terrain().context("reloaded grid")?;
    let corners = CornerGrid::build(
        &Patch { scene: &reloaded },
        (1, 1),
        i32::try_from(reloaded.source.header.width)?
            + i32::try_from(reloaded.source.header.height)?,
        RMG_HEIGHTS,
    );
    let changed_set: BTreeSet<_> = changed.iter().copied().collect();
    let mut unchanged_cells = 0usize;
    for old in &scene.cells {
        let at = [old.rx, old.ry];
        if !changed_set.contains(&at) {
            ensure!(
                baseline.terrain(at) == rdoc.terrain(at),
                "unselected terrain changed at {at:?}"
            );
            let a = terrain.cell(at[0], at[1]).context("old resolved cell")?;
            let b = grid.cell(at[0], at[1]).context("new resolved cell")?;
            ensure!(
                a.bridge_facts == b.bridge_facts,
                "bridge facts changed at {at:?}"
            );
            unchanged_cells += 1;
        }
    }
    let mut slopes = BTreeMap::new();
    let mut evidence = Vec::new();
    for at in &changed {
        ensure!(
            doc.terrain(*at) == rdoc.terrain(*at),
            "authored cell changed on save/reload: {at:?}"
        );
        let c = grid.cell(at[0], at[1]).context("changed resolved cell")?;
        let hs = corners.cell_heights(i32::from(at[0]), i32::from(at[1]));
        let min = *hs.iter().min().unwrap();
        ensure!(
            i32::from(c.level) == min / 15,
            "resolved base does not match shared corner heights at {at:?}"
        );
        // Independent pattern check: slope1..4 must form a plane joining shared corners.
        let expected = match c.slope_type {
            0 => Some([0, 0, 0, 0]),
            1 => Some([0, 15, 15, 0]),
            2 => Some([0, 0, 15, 15]),
            3 => Some([15, 0, 0, 15]),
            4 => Some([15, 15, 0, 0]),
            5 => Some([0, 0, 15, 0]),
            6 => Some([0, 0, 0, 15]),
            7 => Some([15, 0, 0, 0]),
            8 => Some([0, 15, 0, 0]),
            _ => None,
        };
        if let Some(pattern) = expected {
            ensure!(
                hs.map(|v| v - min) == pattern,
                "discontinuous plane at {at:?}"
            );
        }
        *slopes.entry(c.slope_type).or_insert(0usize) += 1;
        evidence.push(json!({"cell":at,"level":c.level,"slope":c.slope_type,"corners":hs}));
    }
    ensure!(
        (1..=4).all(|s| slopes.get(&s).copied().unwrap_or(0) >= 3),
        "need multiple connected cells in all four planar directions"
    );
    let points: Vec<_> = reloaded
        .cells
        .iter()
        .filter(|c| apron.contains(&[c.rx, c.ry]))
        .collect();
    let mut rect = egui::Rect::NOTHING;
    for c in points {
        rect.extend_with(egui::pos2(c.screen_x, c.screen_y - 90.));
        rect.extend_with(egui::pos2(c.screen_x + 60., c.screen_y + 60.));
    }
    let size = [rect.width().ceil() as u32, rect.height().ceil() as u32];
    ensure!(
        size.into_iter().all(|v| v > 0 && v <= 2048),
        "bounded raster dimensions"
    );
    let pixels = reloaded.visual.raster(rect, size, ViewOptions::default())?;
    let blue = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| {
            p[3] > 0
                && p[2] > 80
                && u16::from(p[2]) > u16::from(p[0]) * 2
                && u16::from(p[2]) > u16::from(p[1]) * 2
        })
        .count();
    image::save_buffer(
        out.join("continuous-terrain.png"),
        &pixels,
        size[0],
        size[1],
        image::ColorType::Rgba8,
    )?;
    let report = json!({"scope":"Public smooth height authoring + pristine resources + save/reload + shared-corner consistency; not original-game or native window parity", "input":input,"output":output,"center":center,"changed_cells":changed.len(),"unchanged_cells_verified":unchanged_cells,"slope_counts":slopes,"cells":evidence,"raster_size":size,"blue_pixels":blue});
    std::fs::write(out.join("report.json"), serde_json::to_vec_pretty(&report)?)?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}
