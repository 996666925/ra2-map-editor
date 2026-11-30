//! Generate native desert bridgehead art overrides from the selected installation.
//! Usage: cargo run -p ra2-map-scene --example desert_bridge_bases -- GAME_DIR OUTPUT_DIR
//! Normal editor loading also provides these overrides automatically.
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use vera20k_core::assets::asset_manager::{AssetManager, MediaArchiveMode};

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let game = PathBuf::from(args.next().context("game directory required")?);
    let out = PathBuf::from(args.next().context("output directory required")?);
    ensure!(args.next().is_none(), "unexpected extra argument");
    let mut manager = AssetManager::new(&game, MediaArchiveMode::STOCK_DIGITAL)?;
    vera20k_core::map::theater::load_theater(&mut manager, "DESERT")
        .context("missing desert theater")?;
    let products = ra2_map_assets::desert_bridge::overrides(&manager)?;
    ensure!(
        !products.is_empty(),
        "selected art contains no grassy bridge bases"
    );
    std::fs::create_dir_all(&out)?;
    ensure!(
        !out.canonicalize()?.starts_with(game.canonicalize()?),
        "output must be outside the original game installation"
    );
    for product in &products {
        let name = &product.name;
        ensure!(
            !out.join(name).exists(),
            "output already exists: {}",
            out.join(name).display()
        );
    }
    let mut report = Vec::new();
    for product in &products {
        let (name, bytes, changed, source) = (
            &product.name,
            &product.bytes,
            product.changed_pixels,
            &product.source,
        );
        std::fs::write(out.join(name), bytes)?;
        report
            .push(serde_json::json!({"file":name,"changed_color_pixels":changed,"source":source}));
    }
    let report_path = out.with_extension("report.json");
    std::fs::write(report_path, serde_json::to_vec_pretty(&report)?)?;
    println!(
        "Generated {} native TMP files in {}",
        products.len(),
        out.display()
    );
    println!("Attach this directory as map resources; installed game files were not changed.");
    Ok(())
}
