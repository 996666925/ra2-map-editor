//! Author a Picture/APNG GAPOWR fixture from installed SHP pixels without editing the installation.
//! Usage: building_picture_fixture GAME_DIR INPUT_BUILDING_MAP OUTPUT_DIR
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{
    assets::{Install, read_art_ini},
    map_resources::{MapResources, ResourcePath},
    resource_view::encode_ini,
};
use ra2_map_scene::map::load_scene;
use serde_json::json;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};
use vera20k_core::{
    assets::{picture_file::encode_frames, shp_file::ShpFile},
    rules::{art_data, ini_parser::IniFile},
};

fn convert(install: &Install, source: &str, target: &str, out: &Path) -> Result<[u16; 2]> {
    let data = install
        .manager
        .resolve_ref_bounded(source, 8 << 20)?
        .context("SHP source missing")?;
    let [width, height] = ShpFile::canvas_size_from_bytes(data.bytes)?;
    let count = ShpFile::frame_count_from_bytes(data.bytes)?;
    let pixels = usize::from(width)
        .checked_mul(usize::from(height))
        .context("canvas overflow")?;
    ensure!(
        pixels
            .checked_mul(usize::from(count))
            .and_then(|n| n.checked_mul(8))
            .is_some_and(|n| n <= 32 << 20),
        "fixture picture/mask exceeds 32 MiB"
    );
    let shp = ShpFile::from_bytes_bounded(data.bytes, 8 << 20)?;
    let mut frames = Vec::new();
    let mut masks = Vec::new();
    for (index, frame) in shp.frames.iter().enumerate() {
        ensure!(
            u32::from(frame.frame_x) + u32::from(frame.frame_width) <= u32::from(width)
                && u32::from(frame.frame_y) + u32::from(frame.frame_height) <= u32::from(height),
            "source frame exceeds canvas"
        );
        let colors = shp.frame_to_rgba(index, &install.theater.unit_palette)?;
        let mut rgba = vec![0; pixels * 4];
        let mut mask = vec![0; pixels * 4];
        for y in 0..usize::from(frame.frame_height) {
            for x in 0..usize::from(frame.frame_width) {
                let pixel = y * usize::from(frame.frame_width) + x;
                let at = ((y + usize::from(frame.frame_y)) * usize::from(width)
                    + x
                    + usize::from(frame.frame_x))
                    * 4;
                rgba[at..at + 4].copy_from_slice(&colors[pixel * 4..pixel * 4 + 4]);
                let color = match frame.pixels[pixel] {
                    16..=31 => [255, 0, 0, 255],
                    240..=255 => [0, 255, 0, 255],
                    _ => [0, 0, 0, 255],
                };
                mask[at..at + 4].copy_from_slice(&color);
            }
        }
        frames.push(rgba);
        masks.push(mask);
    }
    std::fs::write(
        out.join(format!("{target}.png")),
        encode_frames(u32::from(width), u32::from(height), &frames)?,
    )?;
    std::fs::write(
        out.join(format!("{target}.mask.png")),
        encode_frames(u32::from(width), u32::from(height), &masks)?,
    )?;
    Ok([width, height])
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 3,
        "usage: building_picture_fixture GAME_DIR INPUT_BUILDING_MAP OUTPUT_DIR"
    );
    let game = PathBuf::from(&args[0]).canonicalize()?;
    let input = PathBuf::from(&args[1]).canonicalize()?;
    let out = PathBuf::from(&args[2]);
    std::fs::create_dir_all(&out)?;
    let out = out.canonicalize()?;
    let map = out.join("building-activity.map");
    ensure!(map != input, "cannot overwrite input fixture");
    let resources = MapResources::read(&input)?.unwrap_or_default();
    let mut install = Install::open_with_resources(&game, Some(resources.clone()), &|| false)?;
    let scene = load_scene(&mut install, input.to_str().context("map UTF8")?)?;
    let catalog = &scene.catalog;
    let id = "GAPOWR";
    let rules_image = catalog
        .rules
        .section_or_empty(id)
        .read_name("Image", 256)
        .unwrap_or(id);
    let image = catalog.art.resolve_effective_image_id(id, rules_image);
    let entry = catalog.art.get(&image).context("GAPOWR art")?;
    let body = art_data::building_body_shp_candidates(
        Some(&catalog.art),
        rules_image,
        &image,
        install.theater.extension,
        &install.theater_name,
    )
    .into_iter()
    .find(|name| install.manager.contains(name))
    .context("body SHP")?;
    let assets = out.join("assets");
    std::fs::create_dir_all(&assets)?;
    let mut art = read_art_ini(&install.manager)?;
    let size = convert(&install, &body, "preview-gapowr-body", &assets)?;
    art.merge(&IniFile::from_str(&format!(
        "[{image}]\nPicture=preview-gapowr-body.png\nPictureSize={},{}\n",
        size[0], size[1]
    )));
    let mut converted = vec![json!({"section":image,"source":body,"size":size})];
    ensure!(
        entry.bib_shape.is_none(),
        "fixture expects GAPOWR without Bib; named Bib covered by unit tests"
    );
    let mut roots = BTreeSet::new();
    for slot in &entry.building_anims {
        for name in std::iter::once(slot.anim_type.as_str())
            .chain(slot.damaged_variant.as_ref().map(|v| v.anim_type.as_str()))
        {
            if !name.is_empty() {
                roots.insert(name.to_owned());
            }
        }
    }
    for name in roots {
        let image = catalog.art.resolve_anim_image_id(&name);
        let Some(source) = art_data::effect_shp_candidates(
            art_data::EffectImageKind::Animation,
            Some(&catalog.art),
            &name,
            &image,
            install.theater.extension,
            &install.theater_name,
        )
        .into_iter()
        .find(|file| install.manager.contains(file)) else {
            continue;
        };
        let target = format!("preview-{}", name.to_ascii_lowercase());
        let size = convert(&install, &source, &target, &assets)?;
        art.merge(&IniFile::from_str(&format!(
            "[{name}]\nPicture={target}.png\nPictureSize={},{}\n",
            size[0], size[1]
        )));
        converted.push(json!({"section":name,"source":source,"size":size}));
    }
    ensure!(converted.len() > 1, "no activity art converted");
    std::fs::write(assets.join("building-picture-art.ini"), encode_ini(&art))?;
    std::fs::copy(&input, &map)?;
    let mut configured = resources;
    configured
        .high_priority
        .insert(0, ResourcePath::map(&assets));
    configured
        .ini
        .insert("art".into(), "building-picture-art.ini".into());
    configured.incremental_ini.remove("art");
    configured.write(&map)?;
    let reopened = MapResources::read(&map)?.context("sidecar missing")?;
    let mut installed = Install::open_with_resources(&game, Some(reopened), &|| false)?;
    let published = load_scene(&mut installed, map.to_str().context("output map UTF8")?)?;
    ensure!(
        published.catalog.art.declares_picture(&image),
        "final scene did not bind Picture body"
    );
    std::fs::write(
        out.join("manifest.json"),
        serde_json::to_vec_pretty(&json!({
            "scope":"authored APNG/mask from installed SHP colors; not original-game picture parity", "input":input,"map":map,"converted":converted
        }))?,
    )?;
    println!("{}", map.display());
    Ok(())
}
