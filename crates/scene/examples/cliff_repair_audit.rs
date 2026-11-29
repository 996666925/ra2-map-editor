//! Actual-TMP regression images for repaired cliff seams.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::{
    document::{MapDocument, Target, TerrainValue, Value},
    new_map::NewMapOptions,
};
use ra2_map_scene::{
    cliff_authoring, cliff_tools, map::load_scene_bytes, terrain_tools::value, visual::ViewOptions,
};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    time::Instant,
};

fn render(install: &mut Install, doc: &MapDocument, out: &Path, name: &str) -> Result<()> {
    render_region(install, doc, out, name, [58, 96, 58, 94])
}

fn render_region(
    install: &mut Install,
    doc: &MapDocument,
    out: &Path,
    name: &str,
    cells: [u16; 4],
) -> Result<()> {
    let bytes = doc.snapshot().bytes()?;
    std::fs::write(out.join(format!("{name}.map")), &bytes)?;
    let scene = load_scene_bytes(
        install,
        name,
        "cliff seams audit".into(),
        bytes,
        Instant::now(),
    )?;
    let mut bounds = egui::Rect::NOTHING;
    for c in &scene.cells {
        if (cells[0]..=cells[1]).contains(&c.rx) && (cells[2]..=cells[3]).contains(&c.ry) {
            if let Some(r) = scene.cell_rect(c) {
                bounds = bounds.union(r);
            }
        }
    }
    bounds = bounds.expand(60.);
    let scale = (1400. / bounds.width().max(bounds.height())).min(1.);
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

// Optional third argument audits a real hand-assembled open line without
// writing to the source map. Generated maps and images stay in the output dir.
fn audit_manual_map(install: &mut Install, path: &Path, out: &Path) -> Result<serde_json::Value> {
    let source = std::fs::read(path)?;
    let scene = load_scene_bytes(
        install,
        "manual-source.yrm",
        path.display().to_string(),
        source.clone(),
        Instant::now(),
    )?;
    let original = MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|e| anyhow::anyhow!("map edit base: {e}"))?
            .clone(),
    );
    let set = scene
        .palette
        .tile_ids
        .context("tile IDs")?
        .cliffs
        .cliff_set
        .context("CliffSet")?;
    let old_cells: BTreeSet<_> = scene
        .cells
        .iter()
        .filter(|c| (set..set + 40).contains(&c.tile_id))
        .map(|c| [c.rx, c.ry])
        .collect();
    ensure!(
        !old_cells.is_empty(),
        "manual map contains no standard cliff cells"
    );
    let min = [0, 1].map(|axis| old_cells.iter().map(|at| at[axis]).min().unwrap());
    let max = [0, 1].map(|axis| old_cells.iter().map(|at| at[axis]).max().unwrap());
    let bounds = [
        min[0].saturating_sub(6),
        max[0].saturating_add(6),
        min[1].saturating_sub(6),
        max[1].saturating_add(6),
    ];
    let mut selection = cliff_tools::rectangle([bounds[0], bounds[2]], [bounds[1], bounds[3]]);
    selection.retain(|&at| original.contains_cell(at));
    let before = original.snapshot().bytes()?;
    render_region(install, &original, out, "manual-before", bounds)?;
    let repaired = cliff_authoring::repair(&original, &scene, &selection)?;
    ensure!(
        original.snapshot().bytes()? == before,
        "repair preview changed the document"
    );
    ensure!(
        !repaired.edits.is_empty(),
        "manual line repair made no changes"
    );
    ensure!(repaired.interior.is_empty(), "manual repair grew a plateau");
    ensure!(
        repaired.cliffs.len() <= old_cells.len() * 2,
        "manual repair grew a surrounding wall"
    );
    let max_distance = repaired
        .edits
        .keys()
        .map(|at| {
            old_cells
                .iter()
                .map(|old| at[0].abs_diff(old[0]).max(at[1].abs_diff(old[1])))
                .min()
                .unwrap()
        })
        .max()
        .unwrap_or(0);
    ensure!(max_distance <= 3, "repair spread beyond the original line");
    let center = [0, 1].map(|axis| (u32::from(min[axis]) + u32::from(max[axis])) / 2);
    let touched = repaired
        .edits
        .keys()
        .filter(|at| old_cells.contains(*at))
        .min_by_key(|at| {
            (i64::from(at[0]) - i64::from(center[0])).abs()
                + (i64::from(at[1]) - i64::from(center[1])).abs()
        })
        .copied()
        .context("repair did not replace misplaced joins")?;
    let small = cliff_authoring::repair(&original, &scene, &BTreeSet::from([touched]))?;
    ensure!(
        small.edits == repaired.edits,
        "a one-cell brush missed part of the connected manual run"
    );
    let mut after = original.fork();
    repaired.apply(&mut after)?;
    let mut occupied = BTreeSet::new();
    for stamp in &repaired.cliffs {
        let template = &scene.palette.templates[&(stamp.tile, 0)];
        for (sub, metadata) in template.cells.iter().enumerate() {
            let Some(metadata) = metadata else {
                continue;
            };
            let at = [
                stamp.origin[0] + sub as u16 % template.width,
                stamp.origin[1] + sub as u16 / template.width,
            ];
            if !after.contains_cell(at) {
                continue;
            }
            ensure!(occupied.insert(at), "repaired templates overlap at {at:?}");
            let actual = value(&after, &scene, at);
            ensure!(
                actual.tile == scene.catalog.raw_tiles[&stamp.tile]
                    && usize::from(actual.sub) == sub
                    && actual.level == stamp.base + metadata.height,
                "incomplete repaired template at {at:?}"
            );
        }
    }
    let mut reached = BTreeSet::new();
    let mut queue: std::collections::VecDeque<_> = occupied.first().copied().into_iter().collect();
    while let Some(at) = queue.pop_front() {
        if !reached.insert(at) {
            continue;
        }
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let (Some(x), Some(y)) =
                    (at[0].checked_add_signed(dx), at[1].checked_add_signed(dy))
                {
                    let p = [x, y];
                    if occupied.contains(&p) && !reached.contains(&p) {
                        queue.push_back(p);
                    }
                }
            }
        }
    }
    ensure!(reached == occupied, "repaired manual line is disconnected");
    after.commit("repair manual cliff joins");
    ensure!(
        cliff_authoring::repair(&after, &scene, &selection)?
            .edits
            .is_empty(),
        "repeated repair changed the manual line"
    );
    let saved = after.snapshot().bytes()?;
    let (reopened, _) = ra2_map_document::source::SourceMap::parse(
        "repaired.yrm".into(),
        "audit".into(),
        saved.clone(),
    )?;
    let reopened = MapDocument::new(
        reopened
            .edit_base
            .map_err(|e| anyhow::anyhow!("reopen repaired map: {e}"))?,
    );
    ensure!(
        cliff_authoring::repair(&reopened, &scene, &selection)?
            .edits
            .is_empty(),
        "reopened map needs further repair"
    );
    after.undo();
    ensure!(
        after.snapshot().bytes()? == before,
        "undo did not restore the manual map"
    );
    after.redo();
    ensure!(
        after.snapshot().bytes()? == saved,
        "redo did not restore the repair"
    );
    render_region(install, &after, out, "manual-after", bounds)?;
    ensure!(
        std::fs::read(path)? == source,
        "audit modified the source map"
    );
    Ok(
        serde_json::json!({"case":"manual-map","source":path.display().to_string(),"changes":repaired.edits.len(),"stamps":repaired.cliffs.len(),"interior":repaired.interior.len(),"max_distance":max_distance,"single_cell_brush":touched,"idempotent":true,"reopened":true,"undo_redo":true,"passed":true}),
    )
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let game = PathBuf::from(args.next().context("game directory required")?);
    let out = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "target/cliff-repair-seams-audit".into()),
    );
    std::fs::create_dir_all(&out)?;
    let manual_map = args.next().map(PathBuf::from);
    let mut install = Install::open(&game)?;
    let scene = load_scene_bytes(
        &mut install,
        "seams.map",
        "seams audit".into(),
        NewMapOptions {
            width: 80,
            height: 80,
            level: 0,
            ..Default::default()
        }
        .bytes()?,
        Instant::now(),
    )?;
    let mut reports = vec![];
    for flat in [false, true] {
        for left in [false, true] {
            let name = format!("flat-{flat}-left-{left}");
            let mut doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
            let original =
                cliff_authoring::polyline(&doc, &scene, &[[60, 80], [80, 80], [92, 68]], 0, left)?;
            original.apply(&mut doc)?;
            doc.commit("intact outline");
            render(&mut install, &doc, &out, &format!("{name}-expected"))?;
            if flat {
                for (&at, &v) in &original.edits {
                    doc.set(
                        Target::Terrain(at),
                        Some(Value::Terrain(TerrainValue { level: 0, ..v })),
                    )?;
                }
                doc.commit("manual flat subtiles");
            }
            let missing: BTreeSet<_> = original
                .cliffs
                .iter()
                .filter(|s| s.origin[0].abs_diff(80) <= 3 && s.origin[1].abs_diff(80) <= 3)
                .flat_map(|s| {
                    let t = &scene.palette.templates[&(s.tile, 0)];
                    t.cells.iter().enumerate().filter_map(move |(sub, c)| {
                        c.map(|_| {
                            [
                                s.origin[0] + sub as u16 % t.width,
                                s.origin[1] + sub as u16 / t.width,
                            ]
                        })
                    })
                })
                .collect();
            let clear = scene.catalog.raw_tiles[&(scene.palette.tile_ids.unwrap().clear as u16)];
            for &at in &missing {
                doc.set(
                    Target::Terrain(at),
                    Some(Value::Terrain(TerrainValue {
                        tile: clear,
                        sub: 0,
                        level: 0,
                        ice: 0,
                    })),
                )?;
            }
            doc.commit("manual erase");
            render(&mut install, &doc, &out, &format!("{name}-before"))?;
            let selected = cliff_tools::rectangle([56, 56], [96, 94]);
            let result = cliff_authoring::repair(&doc, &scene, &selected);
            let report = match result {
                Ok(plan) => {
                    let changed = plan.edits.len();
                    plan.apply(&mut doc)?;
                    doc.commit("repair");
                    render(&mut install, &doc, &out, &format!("{name}-after"))?;
                    let unfilled: Vec<_> = missing
                        .iter()
                        .filter(|&&at| {
                            let v = value(&doc, &scene, at);
                            !scene.palette.raw_ids.get(&v.tile).is_some_and(|id| {
                                scene
                                    .palette
                                    .tile_ids
                                    .unwrap()
                                    .cliffs
                                    .cliff_set
                                    .is_some_and(|base| (*id >= base) && (*id < base + 40))
                            })
                        })
                        .copied()
                        .collect();
                    let expected_image =
                        image::open(out.join(format!("{name}-expected.png")))?.into_rgba8();
                    let actual_image =
                        image::open(out.join(format!("{name}-after.png")))?.into_rgba8();
                    ensure!(
                        expected_image.dimensions() == actual_image.dimensions(),
                        "audit image bounds changed"
                    );
                    let new_holes = expected_image
                        .pixels()
                        .zip(actual_image.pixels())
                        .filter(|(before, after)| {
                            before.0 != [11, 15, 20, 255] && after.0 == [11, 15, 20, 255]
                        })
                        .count();
                    let incorrect: Vec<_> = original
                        .edits
                        .iter()
                        .filter_map(|(&at, &v)| {
                            (!missing.contains(&at) && value(&doc, &scene, at) != v).then_some(at)
                        })
                        .collect();
                    serde_json::json!({"case":name,"changes":changed,"incorrect_survivors":incorrect,"unfilled":unfilled,"new_background_pixels":new_holes,"passed":changed>0 && incorrect.is_empty() && unfilled.is_empty() && new_holes==0})
                }
                Err(e) => serde_json::json!({"case":name,"error":e.to_string(),"passed":false}),
            };
            println!("{report}");
            reports.push(report);
        }
    }
    // Release the synthetic scene and its theater cache before loading a
    // second full map. Actual TMP scenes are large even without a GPU.
    drop(scene);
    drop(install);
    if let Some(path) = manual_map {
        let mut install = Install::open(&game)?;
        let report = audit_manual_map(&mut install, &path, &out)?;
        println!("{report}");
        reports.push(report);
    }
    std::fs::write(
        out.join("report.json"),
        serde_json::to_vec_pretty(&reports)?,
    )?;
    ensure!(
        reports.iter().all(|r| r["passed"] == true),
        "cliff seam audit failed; see {}",
        out.display()
    );
    Ok(())
}
