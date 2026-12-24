//! A separate bounded image worker; atlas reads never reload or edit a map.
use super::*;
use ra2_map_scene::terrain_catalog::AtlasSnapshot;
use std::collections::VecDeque;

pub(super) struct Request {
    pub snapshot: AtlasSnapshot,
    pub call: Call,
    pub reply: mpsc::SyncSender<Value>,
}
pub(super) type Worker = (mpsc::SyncSender<Request>, mpsc::Receiver<Rendered>);
const PANEL: [u32; 2] = [256, 220];
const MAX_PNG: usize = 1024 * 1024;

pub(super) fn start(wake: egui::Context) -> Result<Worker> {
    let (send, receive) = mpsc::sync_channel::<Request>(2);
    let (done, results) = mpsc::channel();
    std::thread::Builder::new()
        .name("agent-terrain-atlas".into())
        .spawn(move || {
            // Cache only encoded results, not palettes. Four 1 MiB PNGs at most.
            let mut cache: VecDeque<(String, Value)> = VecDeque::new();
            while let Ok(job) = receive.recv() {
                let key = format!(
                    "atlas-v2:{}:{}:{}",
                    job.snapshot.geometry,
                    job.snapshot.catalog_ref,
                    job.snapshot
                        .entries
                        .iter()
                        .map(|e| e.reference.as_str())
                        .collect::<Vec<_>>()
                        .join("|")
                );
                let mut result = if let Some((_, value)) = cache.iter().find(|(k, _)| *k == key) {
                    value.clone()
                } else {
                    match render(&job.snapshot) {
                        Ok(result) => {
                            if cache.len() == 4 {
                                cache.pop_front();
                            }
                            cache.push_back((key, result.clone()));
                            result
                        }
                        Err(error) => ra2_map_scene::terrain_catalog::failure(error),
                    }
                };
                result["candidate"] = job.call.arguments["candidate"].clone();
                if done
                    .send(Rendered {
                        call: job.call,
                        result,
                        reply: job.reply,
                    })
                    .is_err()
                {
                    break;
                }
                wake.request_repaint();
            }
        })?;
    Ok((send, results))
}

fn render(snapshot: &AtlasSnapshot) -> Result<Value> {
    ensure!(
        !snapshot.entries.is_empty() && snapshot.entries.len() <= 24,
        "Atlas requires 1..24 panels"
    );
    let columns = (snapshot.entries.len() as u32).min(4);
    let rows = (snapshot.entries.len() as u32).div_ceil(columns);
    let mut canvas = image::RgbaImage::from_pixel(
        columns * PANEL[0],
        rows * PANEL[1],
        image::Rgba([24, 28, 32, 255]),
    );
    let mut result = snapshot.manifest();
    for (index, entry) in snapshot.entries.iter().enumerate() {
        let left = index as u32 % columns * PANEL[0];
        let top = index as u32 / columns * PANEL[1];
        for y in top + 4..top + PANEL[1] - 4 {
            for x in left + 4..left + PANEL[0] - 4 {
                canvas.put_pixel(x, y, image::Rgba([44, 50, 56, 255]));
            }
        }
        number(&mut canvas, index as u32 + 1, left + 14, top + 12);
        // Dimensions below the panel number; names/references live in the mapping.
        number(
            &mut canvas,
            u32::from(entry.dimensions[0]),
            left + 72,
            top + 12,
        );
        number(
            &mut canvas,
            u32::from(entry.dimensions[1]),
            left + 120,
            top + 12,
        );
        if snapshot.geometry {
            geometry(&mut canvas, snapshot, index, left, top, &mut result)?;
            result["items"][index]["panel_rectangle"] =
                json!([left, top, left + PANEL[0], top + PANEL[1]]);
            continue;
        }
        let decoded = snapshot
            .palette
            .previews
            .get(&(entry.tile, entry.variant))
            .context("Atlas image missing")?;
        ensure!(
            decoded.info.width > 0 && decoded.info.height > 0,
            "Empty atlas appearance image"
        );
        let scale = (228.0 / decoded.info.width as f64)
            .min(164.0 / decoded.info.height as f64)
            .min(2.0);
        let width = (decoded.info.width as f64 * scale).round().max(1.0) as u32;
        let height = (decoded.info.height as f64 * scale).round().max(1.0) as u32;
        let source = image::RgbaImage::from_raw(
            decoded.info.width,
            decoded.info.height,
            decoded.rgba.clone(),
        )
        .context("Invalid atlas RGBA image")?;
        let appearance =
            image::imageops::resize(&source, width, height, image::imageops::FilterType::Nearest);
        image::imageops::overlay(
            &mut canvas,
            &appearance,
            i64::from(left + (PANEL[0] - width) / 2),
            i64::from(top + 42 + (164 - height) / 2),
        );
        result["items"][index]["panel_rectangle"] =
            json!([left, top, left + PANEL[0], top + PANEL[1]]);
    }
    let mut png = Cursor::new(Vec::new());
    canvas.write_to(&mut png, image::ImageFormat::Png)?;
    ensure!(
        png.get_ref().len() <= MAX_PNG,
        "Atlas PNG exceeds 1 MiB; request fewer references"
    );
    result["image"] = json!({"data":base64::engine::general_purpose::STANDARD.encode(png.into_inner()),
        "mimeType":"image/png","width":canvas.width(),"height":canvas.height()});
    result["legend"] = json!(
        "Header: panel ID, width, height. Geometry: +x right, +y down; yellow anchor, crossed holes, cell numbers are relative heights, cyan corner marks a slope. Small cells omit numbers: read terrain_details. Names and editing references are in items."
    );
    Ok(result)
}
fn geometry(
    canvas: &mut image::RgbaImage,
    snapshot: &AtlasSnapshot,
    index: usize,
    left: u32,
    top: u32,
    result: &mut Value,
) -> Result<()> {
    let entry = &snapshot.entries[index];
    let t = snapshot
        .palette
        .templates
        .get(&(entry.tile, entry.variant))
        .context("Geometry unavailable")?;
    ensure!(
        t.width > 0
            && t.height > 0
            && t.cells.len() == usize::from(t.width) * usize::from(t.height),
        "Invalid template geometry"
    );
    let step = (228.0 / f64::from(t.width))
        .min(154.0 / f64::from(t.height))
        .min(40.0);
    let width = (f64::from(t.width) * step) as u32;
    let height = (f64::from(t.height) * step) as u32;
    let x = left + (PANEL[0] - width) / 2;
    let y = top + 46 + (154 - height) / 2;
    for (sub, cell) in t.cells.iter().enumerate() {
        let col = sub % usize::from(t.width);
        let row = sub / usize::from(t.width);
        let x0 = x + (col as f64 * step) as u32;
        let y0 = y + (row as f64 * step) as u32;
        let x1 = x + ((col + 1) as f64 * step) as u32;
        let y1 = y + ((row + 1) as f64 * step) as u32;
        let anchor = entry.anchor.map(usize::from) == Some(sub);
        for py in y0..y1 {
            for px in x0..x1 {
                let edge = px < x0 + 2 || py < y0 + 2 || px + 2 >= x1 || py + 2 >= y1;
                let crossed = cell.is_none()
                    && ((px - x0).abs_diff(py - y0) <= 1
                        || (px - x0 + py - y0).abs_diff(x1 - x0) <= 1);
                let color = if edge && anchor {
                    [255, 210, 60, 255]
                } else if edge || crossed {
                    [105, 115, 125, 255]
                } else if cell.is_some() {
                    [61, 82, 70, 255]
                } else {
                    [28, 32, 36, 255]
                };
                canvas.put_pixel(px, py, image::Rgba(color));
            }
        }
        if let Some(cell) = cell {
            let digits = cell.height.to_string().len() as u32;
            if x1 - x0 >= digits * 12 + 4 && y1 - y0 >= 21 {
                number(canvas, u32::from(cell.height), x0 + 4, y0 + 3);
            }
            if cell.slope != 0 && x1 - x0 >= 8 && y1 - y0 >= 8 {
                for dy in 0..4 {
                    for dx in 0..4 - dy {
                        canvas.put_pixel(
                            x1 - 3 - dx,
                            y1 - 3 - dy,
                            image::Rgba([70, 220, 240, 255]),
                        );
                    }
                }
            }
        }
    }
    result["items"][index]["logical_grid_rectangle"] = json!([x, y, x + width, y + height]);
    result["items"][index]["height_labels_complete"] =
        json!(t.cells.iter().flatten().all(|c| step
            >= f64::from(c.height.to_string().len() as u32 * 12 + 4)
            && step >= 21.0));
    Ok(())
}
// Tiny fixed digit glyphs avoid depending on the UI font atlas on this worker.
fn number(canvas: &mut image::RgbaImage, value: u32, left: u32, top: u32) {
    const DIGITS: [[u8; 5]; 10] = [
        [7, 5, 5, 5, 7],
        [2, 6, 2, 2, 7],
        [7, 1, 7, 4, 7],
        [7, 1, 7, 1, 7],
        [5, 5, 7, 1, 1],
        [7, 4, 7, 1, 7],
        [7, 4, 7, 5, 7],
        [7, 1, 1, 1, 1],
        [7, 5, 7, 5, 7],
        [7, 5, 7, 1, 7],
    ];
    for (i, digit) in value.to_string().bytes().enumerate() {
        for (y, row) in DIGITS[usize::from(digit - b'0')].iter().enumerate() {
            for x in 0..3 {
                if row & (1 << (2 - x)) != 0 {
                    for dy in 0..3 {
                        for dx in 0..3 {
                            let px = left + i as u32 * 12 + x * 3 + dx;
                            let py = top + y as u32 * 3 + dy;
                            if px < canvas.width() && py < canvas.height() {
                                canvas.put_pixel(px, py, image::Rgba([236, 240, 244, 255]));
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn snapshot(count: usize) -> AtlasSnapshot {
        let fixture = ra2_map_assets::test_support::Fixture::with_joining();
        let mut install = fixture.install();
        install.catalog =
            ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
        let scene = ra2_map_scene::map::load_scene_bytes(
            &mut install,
            "atlas.map",
            "test".into(),
            ra2_map_document::new_map::NewMapOptions {
                width: 20,
                height: 20,
                ..Default::default()
            }
            .bytes()
            .unwrap(),
            Instant::now(),
        )
        .unwrap();
        let catalog = ra2_map_scene::terrain_catalog::catalog(
            &scene,
            ra2_map_scene::terrain_catalog::CatalogOptions {
                view: "templates",
                limit: 24,
                ..Default::default()
            },
        )
        .unwrap();
        let refs: Vec<String> = catalog["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["template_ref"].as_str().unwrap().into())
            .collect();
        AtlasSnapshot::capture(
            &scene,
            &refs.iter().cycle().take(count).cloned().collect::<Vec<_>>(),
        )
        .unwrap()
    }
    #[test]
    fn atlas_png_and_panel_mapping_remain_usable_after_scene_and_install_are_dropped() {
        for count in [1, 12, 24] {
            let snapshot = snapshot(count);
            let result = render(&snapshot).unwrap();
            assert_eq!(result["total"], count);
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(result["image"]["data"].as_str().unwrap())
                .unwrap();
            assert!(bytes.len() <= MAX_PNG);
            let decoded = image::load_from_memory(&bytes).unwrap();
            assert!(decoded.width() <= 1536 && decoded.height() <= 1536);
            if count == 24 {
                assert!(
                    snapshot
                        .entries
                        .iter()
                        .map(|e| e.tile)
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        > 1
                );
                if let Some(path) = std::env::var_os("RA2_TERRAIN_ATLAS_EVIDENCE") {
                    std::fs::create_dir_all(&path).unwrap();
                    std::fs::write(
                        std::path::Path::new(&path).join("mixed-appearance.png"),
                        &bytes,
                    )
                    .unwrap();
                }
            }
            for (i, entry) in snapshot.entries.iter().enumerate() {
                assert_eq!(result["items"][i]["panel_id"], i + 1);
                assert_eq!(result["items"][i]["reference"], entry.reference);
                assert!(
                    result["items"][i]["panel_rectangle"][2].as_u64().unwrap()
                        <= u64::from(decoded.width())
                );
            }
        }
    }
    #[test]
    fn geometry_renders_sparse_anchor_heights_and_slope_without_appearance() {
        use ra2_map_assets::catalog::{TerrainSubtile, TerrainTemplate};
        let mut snapshot = snapshot(1);
        snapshot.geometry = true;
        snapshot.entries[0].dimensions = [2, 2];
        snapshot.entries[0].anchor = Some(1);
        let tile = snapshot.entries[0].tile;
        let palette = std::sync::Arc::get_mut(&mut snapshot.palette).unwrap();
        palette.previews.clear();
        palette.templates.insert(
            (tile, 0),
            TerrainTemplate {
                width: 2,
                height: 2,
                cells: vec![
                    None,
                    Some(TerrainSubtile {
                        height: 4,
                        slope: 1,
                        terrain: 0,
                    }),
                    Some(TerrainSubtile {
                        height: 0,
                        slope: 0,
                        terrain: 0,
                    }),
                    Some(TerrainSubtile {
                        height: 2,
                        slope: 0,
                        terrain: 0,
                    }),
                ],
            },
        );
        let result = render(&snapshot).unwrap();
        assert_eq!(result["mode"], "geometry");
        assert_eq!(result["items"][0]["default_anchor_subtile"], 1);
        assert_eq!(result["items"][0]["height_labels_complete"], true);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(result["image"]["data"].as_str().unwrap())
            .unwrap();
        let pixels = image::load_from_memory(&bytes).unwrap().to_rgba8();
        let rect = &result["items"][0]["logical_grid_rectangle"];
        let x = rect[0].as_u64().unwrap() as u32;
        let y = rect[1].as_u64().unwrap() as u32;
        assert_eq!(
            pixels.get_pixel(x + 40, y),
            &image::Rgba([255, 210, 60, 255])
        );
        assert_eq!(
            pixels.get_pixel(x + 20, y + 20),
            &image::Rgba([105, 115, 125, 255])
        );
        assert_eq!(
            pixels.get_pixel(x + 77, y + 37),
            &image::Rgba([70, 220, 240, 255])
        );
        if let Some(path) = std::env::var_os("RA2_TERRAIN_ATLAS_EVIDENCE") {
            std::fs::create_dir_all(&path).unwrap();
            std::fs::write(
                std::path::Path::new(&path).join("sparse-geometry.png"),
                bytes,
            )
            .unwrap();
        }
    }
    #[test]
    fn atlas_worker_returns_png_without_editing_or_publishing_a_document() {
        let (send, receive) = start(egui::Context::default()).unwrap();
        let (reply, _unused) = mpsc::sync_channel(1);
        send.send(Request {
            snapshot: snapshot(2),
            call: Call {
                client: "atlas-test".into(),
                tool: "editor_terrain_atlas".into(),
                arguments: json!({"candidate":{"plan_id":"snapshot-owner","generation":1}}),
            },
            reply,
        })
        .unwrap_or_else(|_| panic!("Atlas worker exited"));
        let result = receive
            .recv_timeout(Duration::from_secs(10))
            .unwrap()
            .result;
        assert_eq!(result["image"]["mimeType"], "image/png");
        assert_eq!(result["candidate"]["plan_id"], "snapshot-owner");
        assert_eq!(result["placement_checked"], false);
        assert!(result.get("applied").is_none());
    }
}
