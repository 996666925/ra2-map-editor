//! CPU-only staged map loader benchmark against a real installation.
//! Usage: cargo run --locked -p ra2-map-scene --example map_loading_bench -- GAME_DIR MAP
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_scene::map::load_scene_interactive_controlled;
use std::{env, time::Instant};

fn main() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    ensure!(args.len() == 2, "usage: map_loading_bench GAME_DIR MAP");
    let game = std::path::PathBuf::from(&args[0]);
    let map = std::path::PathBuf::from(&args[1]);
    let map_name = map.to_string_lossy();
    let cancelled = || false;
    let opening = Instant::now();
    let mut install = Install::open(&game).context("open game resources")?;
    let install_open_ms = opening.elapsed().as_secs_f64() * 1000.;
    println!(
        "game={} map={} install_open_ms={install_open_ms:.1}",
        game.display(),
        map.display()
    );

    for run in 1..=2 {
        let started = Instant::now();
        let scene = load_scene_interactive_controlled(&mut install, &map_name, &cancelled)
            .context("prepare interactive map scene")?;
        let first_stage_ms = started.elapsed().as_secs_f64() * 1000.;
        // The Install is reused for later requests, as in the interactive worker.
        let resources_ms = if run == 1 { install_open_ms } else { 0. };
        let first_scene_cpu_total_ms = resources_ms + first_stage_ms;
        let map_palette = scene.sprites.clone();
        let completion_started = Instant::now();
        let complete =
            install.complete_sprite_palette_controlled(&scene.catalog, &map_palette, &cancelled)?;
        let completion_ms = completion_started.elapsed().as_secs_f64() * 1000.;
        println!(
            "run={run} resources_ms={resources_ms:.1} scene_cpu_ms={first_stage_ms:.1} first_scene_cpu_total_ms={first_scene_cpu_total_ms:.1} scene_elapsed_ms={} scenario_cache_reused={} first_palette_complete={} first_sprite_prepare_ms={:.1} planned_objects={} planned_overlay_frames={} full_library_ms={completion_ms:.1} complete_previews={} complete_overlay_frames={} complete_objects={} visual_draws={} complete={}",
            scene.elapsed_ms,
            scene.refresh_metrics.scenario_catalog_reused,
            scene.sprites.complete,
            scene.refresh_metrics.sprite_prepare_ms,
            scene.refresh_metrics.planned_object_types,
            scene.refresh_metrics.planned_overlay_frames,
            complete.entries.len(),
            complete.overlay_frames.len(),
            complete.objects.len(),
            scene.visual.draws.len(),
            complete.complete,
        );
        ensure!(complete.complete, "full material library did not complete");
    }
    Ok(())
}
