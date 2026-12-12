//! Authored Vehicle GLB identity fixture built with production Rules and map loaders.
//! Usage: vehicle_preview_fixture GAME_DIR INPUT_MAP GLB OUTPUT_DIR
//! The GLB is supplied by the caller; the fixture never patches engine decode data.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::{
    assets::{Install, read_art_ini, read_ini},
    map_resources::{MapResources, ResourcePath},
    resource_view::encode_ini,
};
use ra2_map_document::document::MapDocument;
use ra2_map_scene::map::load_scene;
use serde_json::json;
use std::{collections::BTreeSet, io::Read, path::PathBuf};
use vera20k_core::rules::ini_parser::IniFile;
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    ensure!(
        args.len() == 4,
        "usage: vehicle_preview_fixture GAME_DIR INPUT_MAP GLB OUTPUT_DIR"
    );
    let game = PathBuf::from(&args[0]).canonicalize()?;
    let input = PathBuf::from(&args[1]).canonicalize()?;
    let glb = PathBuf::from(&args[2]).canonicalize()?;
    let out = PathBuf::from(&args[3]);
    std::fs::create_dir_all(&out)?;
    let out = out.canonicalize()?;
    let map = out.join("vehicle-preview.map");
    ensure!(map != input, "cannot replace input");
    let resources = MapResources::read(&input)?.unwrap_or_default();
    let mut install = Install::open_with_resources(&game, Some(resources.clone()), &|| false)?;
    let scene = load_scene(&mut install, input.to_str().context("map UTF8")?)?;
    let mut rules = read_ini(&install.manager, install.manager.ini_roots().rules())?;
    let mut art = read_art_ini(&install.manager)?;
    let used: BTreeSet<_> = rules
        .section_or_empty("VehicleTypes")
        .raw_entries()
        .map(|(k, _)| k.to_owned())
        .collect();
    let mut keys = (0..100_000)
        .map(|i| i.to_string())
        .filter(|k| !used.contains(k));
    for (id, image, size, offset, no_shadow) in [
        ("VPREVSMALL", "VPREVARTSMALL", 96, 4, "no"),
        ("VPREVLARGE", "VPREVARTLARGE", 192, 12, "yes"),
    ] {
        ensure!(
            rules.section(id).is_none() && art.section(image).is_none(),
            "fixture name collides with published resources"
        );
        rules.merge(&IniFile::from_str(&format!("[VehicleTypes]\n{}={id}\n[{id}]\nImage={image}\nVoxel=yes\nStrength=300\nTurret=yes\nSpeed=4\nOwner=Americans\nMovementZone=Normal\nLocomotor={{4A582741-9839-11d1-B709-00A024DDAFD1}}\nNoShadow={no_shadow}\n",keys.next().context("VehicleTypes keys")?)));
        art.merge(&IniFile::from_str(&format!("[{image}]\nVoxel=yes\nModel=vehicle-preview.glb\nModelSize={size}\nModelVoxels=8,16\nTurretOffset={offset}\n")));
    }
    let overlay = out.join("assets");
    std::fs::create_dir_all(&overlay)?;
    let mut bytes = Vec::new();
    std::fs::File::open(&glb)?
        .take((8 << 20) + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 8 << 20 && bytes.starts_with(b"glTF"),
        "GLB limit/header"
    );
    let decoded = vera20k_core::assets::model_file::Model::from_glb(&bytes)
        .context("authored Vehicle GLB must pass the locked engine decoder")?;
    ensure!(decoded.body_bounds().is_some(), "fixture needs body bounds");
    std::fs::write(overlay.join("vehicle-preview.glb"), &bytes)?;
    std::fs::write(overlay.join("vehicle-rules.ini"), encode_ini(&rules))?;
    std::fs::write(overlay.join("vehicle-art.ini"), encode_ini(&art))?;
    let mut configured = resources;
    configured
        .high_priority
        .insert(0, ResourcePath::map(&overlay));
    configured
        .ini
        .retain(|k, _| !k.eq_ignore_ascii_case("rules") && !k.eq_ignore_ascii_case("art"));
    configured
        .ini
        .insert("rules".into(), "vehicle-rules.ini".into());
    configured
        .ini
        .insert("art".into(), "vehicle-art.ini".into());
    let mut doc = MapDocument::new(
        scene
            .source
            .edit_base
            .as_ref()
            .map_err(|e| anyhow::anyhow!(e.clone()))?
            .clone(),
    );
    let occupied: BTreeSet<_> = doc.record_iter().filter_map(|(_, r)| r.cell()).collect();
    let mut sites: Vec<_> = scene
        .cells
        .iter()
        .filter(|c| {
            doc.check_cell([c.rx, c.ry]).is_ok()
                && !occupied.contains(&[c.rx, c.ry])
                && scene.resolved_terrain().is_some_and(|g| {
                    g.cell(c.rx, c.ry).is_some_and(|c| {
                        c.slope_type == 0 && !c.ground_walk_blocked && c.bridge_facts.raw_flags == 0
                    })
                })
        })
        .map(|c| [c.rx, c.ry])
        .collect();
    let middle = |axis: usize| {
        let min = sites.iter().map(|cell| cell[axis]).min().unwrap_or(0);
        let max = sites.iter().map(|cell| cell[axis]).max().unwrap_or(0);
        (u32::from(min) + u32::from(max)) / 2
    };
    let center = [middle(0), middle(1)];
    sites.sort_by_key(|cell| {
        u32::from(cell[0]).abs_diff(center[0]) + u32::from(cell[1]).abs_diff(center[1])
    });
    sites.truncate(2);
    ensure!(sites.len() == 2, "need two free flat map cells");
    for (id, at) in ["VPREVSMALL", "VPREVLARGE"].into_iter().zip(&sites) {
        doc.add_record("Units", *at, "Neutral", id)?;
    }
    doc.commit("Authored Vehicle GLB Rules identity fixture");
    std::fs::write(&map, doc.snapshot().bytes()?)?;
    configured.write(&map)?;
    let reopened = MapResources::read(&map)?.context("sidecar missing")?;
    let mut install = Install::open_with_resources(&game, Some(reopened), &|| false)?;
    vera20k_core::rules::art_problems::begin();
    let loaded = load_scene(&mut install, map.to_str().context("map UTF8")?)?;
    let problems = vera20k_core::rules::art_problems::take();
    std::fs::write(
        out.join("art-problems.json"),
        serde_json::to_vec_pretty(&problems)?,
    )?;
    for id in ["VPREVSMALL", "VPREVLARGE"] {
        ensure!(
            loaded.catalog.vehicle_appearance(id).is_some(),
            "final scene missing {id}; ART problems: {problems:?}"
        );
    }
    std::fs::write(
        out.join("manifest.json"),
        serde_json::to_vec_pretty(
            &json!({"scope":"authored same-GLB Vehicle Rules fixture, not retail/original-game parity","input":input,"glb_source":glb,"glb_bytes":bytes.len(),"decoded_nodes":decoded.nodes.len(),"animation_clips":decoded.animations.len(),"output":map,"sites":sites,"rules_ids":["VPREVSMALL","VPREVLARGE"]}),
        )?,
    )?;
    println!("{}", map.display());
    Ok(())
}
