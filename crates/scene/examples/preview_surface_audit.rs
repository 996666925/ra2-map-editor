//! Bounded pixel-source attribution for authored preview fixtures.
//! Usage: preview_surface_audit GAME_DIR MAP OUTPUT_DIR
//! This inspects published source materials, not original-game parity.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{assets::Install, map_resources::MapResources};
use ra2_map_scene::{map::load_scene, visual::ViewOptions};
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf};
use vera20k_core::assets::tmp_file::TmpFile;

fn blue(rgba: &[u8]) -> (usize, BTreeMap<[u8; 4], usize>) {
    let mut colors = BTreeMap::new();
    for p in rgba.as_chunks::<4>().0.iter() {
        if p[3] != 0
            && p[2] > 80
            && u16::from(p[2]) > u16::from(p[0]) * 2
            && u16::from(p[2]) > u16::from(p[1]) * 2
        {
            *colors.entry([p[0], p[1], p[2], p[3]]).or_default() += 1;
        }
    }
    (colors.values().sum(), colors)
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        (3..=4).contains(&args.len()),
        "usage: preview_surface_audit GAME_DIR MAP OUTPUT_DIR"
    );
    let map = PathBuf::from(&args[1]).canonicalize()?;
    let out = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&out)?;
    let resources = MapResources::read(&map)?.unwrap_or_default();
    let mut install =
        Install::open_with_resources(&PathBuf::from(&args[0]), Some(resources), &|| false)?;
    let scene = load_scene(&mut install, map.to_str().context("map path UTF-8")?)?;
    let mut surfaces = Vec::new();
    for (slot, surface) in scene.visual.surfaces.iter().enumerate() {
        let (count, colors) = blue(&surface.rgba);
        if count == 0 {
            continue;
        }
        ensure!(
            surface.size.into_iter().all(|n| n <= 8192),
            "unbounded source material"
        );
        let filename = format!("surface-{slot}.png");
        image::save_buffer(
            out.join(&filename),
            &surface.rgba,
            surface.size[0],
            surface.size[1],
            image::ColorType::Rgba8,
        )?;
        let draws: Vec<_> = scene.visual.draws.iter().enumerate().filter(|(_, d)| d.surface == slot)
            .take(128).map(|(i,d)| json!({"index":i,"position":d.position,"base":d.base,"layer":d.layer,"owner":d.owner,"tint":d.tint})).collect();
        let cells: Vec<_> = scene.cells.iter().filter(|c| scene.image(c).is_some_and(|i| i.rgba == surface.rgba))
            .take(128).filter_map(|c| {
                let r = scene.resolved_terrain()?.cell(c.rx,c.ry)?;
                let filename = install.theater.lookup.filename_for_variant(u16::try_from(r.final_tile_index).ok()?, c.variant)?;
                let (bytes, source) = install.manager.get_with_source_ref(filename)?;
                let tmp = TmpFile::from_bytes(bytes).ok()?;
                let tile = tmp.tiles.get(usize::from(r.final_sub_tile))?.as_ref()?;
                let word = |at: usize| u32::from_le_bytes(bytes[at..at+4].try_into().unwrap());
                let offset = word(16 + usize::from(r.final_sub_tile)*4) as usize;
                let diamond_size = (tmp.tile_width * tmp.tile_height / 2) as usize;
                let raw_main = bytes.get(offset+52..offset+52+diamond_size)?;
                let decoded = tmp.tile_to_rgba(usize::from(r.final_sub_tile), &install.theater.iso_palette).ok()?;
                let zero = install.theater.iso_palette.color(0);
                Some(json!({"palette_zero_rgba":[zero.r,zero.g,zero.b,zero.a],
                    "raw_rgba_matches_published_surface":decoded == surface.rgba,"cell":[c.rx,c.ry],"slope":r.slope_type,"filename":filename,"source":source,
                    "sub":r.final_sub_tile,"variant":c.variant,"tile_width":tmp.tile_width,"tile_height":tmp.tile_height,
                    "offset":[tile.offset_x,tile.offset_y],"extra_y_relative":tile.relative_extra_y,
                    "index_zero_decoded":tile.pixels.iter().filter(|&&p| p==0).count(),
                    "index_zero_main":raw_main.iter().filter(|&&p| p==0).count(),
                    "raw_main_bytes":raw_main.len(),"flags":word(offset+36),
                    "extra":[word(offset+20) as i32,word(offset+24) as i32,word(offset+28) as i32,word(offset+32) as i32]}))
            }).collect();
        surfaces.push(json!({"cells":cells,"original_available":!surface.original.is_empty(),"slot":slot,"size":surface.size,"rgba_blue":count,"original_blue":blue(&surface.original).0,
            "colors":colors.into_iter().map(|(c,n)| json!({"rgba":c,"count":n})).collect::<Vec<_>>(),"draws":draws,"png":filename}));
        ensure!(
            surfaces.len() <= 256,
            "too many blue materials for bounded audit"
        );
    }
    let slopes: Vec<_> = scene.cells.iter().filter_map(|c| {
        let r = scene.resolved_terrain()?.cell(c.rx,c.ry)?;
        (r.slope_type > 0).then(|| json!({"cell":[c.rx,c.ry],"level":c.z,"slope":r.slope_type,"tile":r.final_tile_index,"sub":r.final_sub_tile,"filename":install.theater.lookup.filename(r.final_tile_index)}))
    }).collect();
    let comparison = if let Some(report_path) = args.get(3) {
        let report_path = PathBuf::from(report_path);
        let report: serde_json::Value = serde_json::from_slice(&std::fs::read(&report_path)?)?;
        let stage = report["stages"]
            .as_array()
            .context("missing stages")?
            .iter()
            .find(|s| s["stage"] == "terrain-ramp-high")
            .context("missing high ramp")?;
        let capture = &stage["probe"]["framing"]["capture_state"];
        let bounds = capture["world_bounds"]
            .as_array()
            .context("missing bounds")?;
        let values: Vec<_> = bounds
            .iter()
            .map(|n| n.as_f64().map(|n| n as f32).context("invalid bounds"))
            .collect::<Result<_>>()?;
        ensure!(values.len() == 4, "invalid bounds length");
        let size = [
            capture["size"][0].as_u64().context("width")? as u32,
            capture["size"][1].as_u64().context("height")? as u32,
        ];
        ensure!(
            size.into_iter().all(|n| n > 0 && n <= 2048),
            "unbounded baseline capture"
        );
        let baseline = scene.visual.raster(
            egui::Rect::from_min_max(
                egui::pos2(values[0], values[1]),
                egui::pos2(values[2], values[3]),
            ),
            size,
            ViewOptions {
                objects: false,
                ..Default::default()
            },
        )?;
        image::save_buffer(
            out.join("terrain-without-aircraft.png"),
            &baseline,
            size[0],
            size[1],
            image::ColorType::Rgba8,
        )?;
        let rendered = image::open(
            report_path.parent().context("report parent")?.join(
                stage["probe"]["framing"]["production_png"]
                    .as_str()
                    .context("missing PNG")?,
            ),
        )?
        .to_rgba8();
        ensure!(
            rendered.dimensions() == (size[0], size[1]),
            "capture size mismatch"
        );
        let mut in_both = 0;
        let mut exact = 0;
        for (a, b) in rendered
            .as_raw()
            .as_chunks::<4>()
            .0
            .iter()
            .zip(baseline.as_chunks::<4>().0.iter())
        {
            if blue(a).0 > 0 && blue(b).0 > 0 {
                in_both += 1;
                if a == b {
                    exact += 1;
                }
            }
        }
        json!({"context_blue_pixels":blue(rendered.as_raw()).0,"terrain_without_objects_blue_pixels":blue(&baseline).0,"overlap":in_both,"exact_rgba_overlap":exact,"scope":"same published terrain and crop, all objects omitted; this attributes blue pixels without an Aircraft or replacement shadow"})
    } else {
        serde_json::Value::Null
    };
    std::fs::write(
        out.join("report.json"),
        serde_json::to_vec_pretty(
            &json!({"map":map,"blue_source_surfaces":surfaces,"slopes":slopes,"baseline_comparison":comparison}),
        )?,
    )?;
    println!("{}", out.join("report.json").display());
    Ok(())
}
