//! Compare cliff refresh latency and pixels with the complete reload path.
use anyhow::{Context, Result, ensure};
use ra2_map_assets::assets::Install;
use ra2_map_document::{document::MapDocument, lighting::Profile, new_map::NewMapOptions};
use ra2_map_render::terrain_gpu::TerrainGpu;
use ra2_map_scene::{
    cliff_authoring, cliff_tools, map::load_scene_bytes, work::update_records_planned,
};
use std::{path::PathBuf, sync::Arc, time::Instant};

fn assert_scene_matches_full(
    incremental: &ra2_map_scene::map::MapScene,
    full: &ra2_map_scene::map::MapScene,
) -> Result<()> {
    ensure!(
        incremental.source.bytes() == full.source.bytes(),
        "source bytes changed"
    );
    ensure!(incremental.bounds == full.bounds, "terrain bounds changed");
    ensure!(
        incremental.cells.len() == full.cells.len(),
        "terrain cell count changed"
    );
    for (index, (a, b)) in incremental.cells.iter().zip(&full.cells).enumerate() {
        ensure!(
            (a.rx, a.ry, a.z, a.tile_id, a.sub_tile, a.variant)
                == (b.rx, b.ry, b.z, b.tile_id, b.sub_tile, b.variant),
            "terrain identity differs at cell {index}"
        );
        ensure!(
            a.screen_x.to_bits() == b.screen_x.to_bits()
                && a.screen_y.to_bits() == b.screen_y.to_bits()
                && a.tint.map(f32::to_bits) == b.tint.map(f32::to_bits)
                && a.radar_left == b.radar_left
                && a.radar_right == b.radar_right,
            "terrain projection differs at cell {index}"
        );
        for point in [
            egui::pos2(a.screen_x + 2., a.screen_y + 0.5),
            egui::pos2(a.screen_x + 30., a.screen_y + 15.),
        ] {
            ensure!(
                incremental.pick(point) == full.pick(point),
                "terrain picking differs at cell {index}"
            );
        }
    }
    Ok(())
}

fn assert_gpu_readbacks_match(
    incremental: &serde_json::Value,
    full: &serde_json::Value,
    incremental_dir: &std::path::Path,
    full_dir: &std::path::Path,
) -> Result<usize> {
    let incremental_checks = incremental["checks"]
        .as_array()
        .context("incremental GPU readback checks missing")?;
    let full_checks = full["checks"]
        .as_array()
        .context("full GPU readback checks missing")?;
    ensure!(
        incremental_checks.len() == full_checks.len(),
        "incremental/full GPU probe counts differ"
    );
    for (index, (a, b)) in incremental_checks.iter().zip(full_checks).enumerate() {
        ensure!(
            a["probe"] == b["probe"] && a["mode"] == b["mode"],
            "incremental/full GPU probe order differs at {index}"
        );
        let probe = a["probe"].as_u64().context("probe index missing")?;
        let mode = a["mode"].as_str().context("probe mode missing")?;
        let relative = format!("scene-{probe}-{mode}.png");
        let incremental_pixels = image::open(incremental_dir.join(&relative))?.to_rgba8();
        let full_pixels = image::open(full_dir.join(&relative))?.to_rgba8();
        ensure!(
            incremental_pixels.as_raw() == full_pixels.as_raw(),
            "incremental/full GPU pixels differ at probe {probe} ({mode})"
        );
    }
    Ok(incremental_checks.len())
}

fn main() -> Result<()> {
    struct Wake(std::thread::Thread);
    impl std::task::Wake for Wake {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = std::task::Waker::from(Arc::new(Wake(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    let mut future = std::pin::pin!(run());
    loop {
        match future.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(result) => return result,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}

async fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let directory = PathBuf::from(args.next().context("game directory required")?);
    let output = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "target/cliff-refresh-audit".into()),
    );
    std::fs::create_dir_all(&output)?;
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let adapter = instance.request_adapter(&Default::default()).await?;
    let (device, queue) = adapter.request_device(&Default::default()).await?;
    let mut install = Install::open(&directory)?;
    let mut pipelines = None;
    let mut reports = Vec::new();
    for side in [80, 256] {
        let bytes = NewMapOptions {
            width: side,
            height: side,
            ..Default::default()
        }
        .bytes()?;
        let initial = load_scene_bytes(
            &mut install,
            "refresh.map",
            "audit".into(),
            bytes,
            Instant::now(),
        )?;
        let mut doc = MapDocument::new(
            initial
                .source
                .edit_base
                .as_ref()
                .map_err(|e| anyhow::anyhow!(e.clone()))?
                .clone(),
        );
        let started = Instant::now();
        let plan = cliff_authoring::reshape(
            &doc,
            &initial,
            cliff_tools::rectangle([side - 5, side - 5], [side + 5, side + 5]),
            0,
            false,
        )?;
        let plan_ms = started.elapsed().as_secs_f64() * 1000.;
        ensure!(!plan.cliffs.is_empty(), "missing cliff stamps");
        // Objects on the plateau exercise elevation and lighting invalidation.
        doc.add_record("Units", [side, side], "Neutral", "MTNK")?;
        doc.commit("object fixture");
        let initial = load_scene_bytes(
            &mut install,
            "refresh.map",
            "audit".into(),
            doc.snapshot().bytes()?,
            Instant::now(),
        )?;
        let gpu = TerrainGpu::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8Unorm,
            &initial,
            &mut pipelines,
        )?;
        let before = doc.snapshot();
        plan.apply(&mut doc)?;
        doc.commit("plateau");
        let after = doc.snapshot();
        let mut scene = initial.clone();
        let mut previous = before;
        let mut current_gpu = gpu;
        for step in 0..3 {
            if step == 1 {
                ensure!(doc.undo(), "undo");
            }
            if step == 2 {
                ensure!(doc.redo(), "redo");
            }
            let next = doc.snapshot();
            let started = Instant::now();
            let attempt = update_records_planned(
                &scene,
                &previous,
                &next,
                &install,
                Profile::Normal,
                &|| false,
            )?;
            let update_plan = attempt.plan;
            let updated = attempt.scene.context("incremental scene")?;
            let scene_ms = started.elapsed().as_secs_f64() * 1000.;
            let started = Instant::now();
            let replacement = TerrainGpu::new_cached(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8Unorm,
                &updated,
                &mut pipelines,
                Some(&current_gpu),
            )?;
            queue.submit([]);
            ensure!(
                replacement.update_stats()["incremental"] == true,
                "GPU atlas was rebuilt"
            );
            let gpu_ms = started.elapsed().as_secs_f64() * 1000.;
            let started = Instant::now();
            let full = load_scene_bytes(
                &mut install,
                "refresh.map",
                "full".into(),
                next.bytes()?,
                Instant::now(),
            )?;
            let full_scene_ms = started.elapsed().as_secs_f64() * 1000.;
            let started = Instant::now();
            let full_gpu = TerrainGpu::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8Unorm,
                &full,
                &mut pipelines,
            )?;
            queue.submit([]);
            let full_gpu_ms = started.elapsed().as_secs_f64() * 1000.;
            assert_scene_matches_full(&updated, &full)?;
            let rect =
                egui::Rect::from_center_size(full.bounds.center().floor(), egui::vec2(800., 600.));
            for options in [
                Default::default(),
                ra2_map_scene::visual::ViewOptions {
                    framework: true,
                    ..Default::default()
                },
            ] {
                ensure!(
                    updated.visual.raster(rect, [800, 600], options)?
                        == full.visual.raster(rect, [800, 600], options)?,
                    "CPU pixels changed"
                );
            }
            let incremental_dir = output.join(format!("{side}-{step}"));
            let full_dir = output.join(format!("{side}-{step}-full"));
            std::fs::create_dir_all(&incremental_dir)?;
            std::fs::create_dir_all(&full_dir)?;
            let incremental_pixels =
                replacement.verify_scene(&device, &queue, &updated, &incremental_dir)?;
            let full_pixels = full_gpu.verify_scene(&device, &queue, &full, &full_dir)?;
            let equal_gpu_probes = assert_gpu_readbacks_match(
                &incremental_pixels,
                &full_pixels,
                &incremental_dir,
                &full_dir,
            )?;
            let pixels = serde_json::json!({
                "passed": true,
                "exact_incremental_full_probes": equal_gpu_probes
            });
            // The old GPU must remain usable after appending atlas materials.
            if side == 80 && step == 0 {
                std::fs::create_dir_all(output.join("previous-scene"))?;
                current_gpu.verify_scene(
                    &device,
                    &queue,
                    &scene,
                    &output.join("previous-scene"),
                )?;
            }
            let report = serde_json::json!({
                "side": side,
                "step": step,
                "plan_ms": plan_ms,
                "scene_ms": scene_ms,
                "gpu_ms": gpu_ms,
                "total_ms": scene_ms + gpu_ms,
                "full_scene_ms": full_scene_ms,
                "full_gpu_ms": full_gpu_ms,
                "full_total_ms": full_scene_ms + full_gpu_ms,
                "update_plan": update_plan,
                "scene_refresh": updated.refresh_metrics,
                "gpu_update": replacement.update_stats(),
                "scene_equal": true,
                "gpu_pixels": pixels
            });
            println!(
                "{side}x{side} step {step}: cached {:.1} ms, full {:.1} ms",
                scene_ms + gpu_ms,
                full_scene_ms + full_gpu_ms
            );
            reports.push(report);
            previous = next;
            scene = updated;
            current_gpu = replacement;
        }
        ensure!(after.bytes()? == doc.snapshot().bytes()?, "redo bytes");
    }
    std::fs::write(
        output.join("report.json"),
        serde_json::to_vec_pretty(
            &serde_json::json!({"passed":true,"gpu":adapter.get_info().name,"samples":reports}),
        )?,
    )?;
    Ok(())
}
