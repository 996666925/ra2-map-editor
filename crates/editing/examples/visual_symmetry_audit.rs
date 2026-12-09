//! Temporary real-asset symmetry rendering audit.
use anyhow::{Context, Result};
use eframe::egui;
use ra2_map_assets::assets::Install;
use ra2_map_document::{
    document::{Target, Value},
    new_map::NewMapOptions,
};
use ra2_map_editing::{
    Tool,
    editing::{Editor, SymmetryMode},
};
use ra2_map_scene::{
    bridge_tools::{self, BridgeKind},
    cliff_tools,
    map::{MapScene, load_scene_bytes},
    shore_tools,
    terrain_tools::TerrainMode,
    visual::ViewOptions,
};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

fn write_ppm(path: &Path, rgba: &[u8], size: [u32; 2]) -> Result<()> {
    let mut out = Vec::with_capacity(32 + (size[0] * size[1] * 3) as usize);
    out.extend_from_slice(format!("P6\n{} {}\n255\n", size[0], size[1]).as_bytes());
    for px in rgba.chunks_exact(4) {
        out.extend_from_slice(&px[..3]);
    }
    std::fs::write(path, out)?;
    Ok(())
}
fn render(install: &mut Install, bytes: Vec<u8>, path: &Path, name: &str) -> Result<()> {
    let scene = load_scene_bytes(install, "audit.map", "audit".into(), bytes, Instant::now())?;
    let mut bounds = egui::Rect::NOTHING;
    for cell in &scene.cells {
        if (40..=120).contains(&cell.rx) && (40..=120).contains(&cell.ry) {
            if let Some(r) = scene.cell_rect(cell) {
                bounds = bounds.union(r);
            }
        }
    }
    bounds = bounds.expand(60.);
    let scale = (1200. / bounds.width().max(bounds.height())).min(1.);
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
    write_ppm(&path.join(format!("{name}.ppm")), &rgba, size)
}
fn spatial_diff(install: &mut Install, left: Vec<u8>, right: Vec<u8>) -> Result<Vec<String>> {
    let left_scene = load_scene_bytes(install, "left.map", "audit".into(), left, Instant::now())?;
    let right_scene =
        load_scene_bytes(install, "right.map", "audit".into(), right, Instant::now())?;
    let left = ra2_map_document::document::MapDocument::new(
        left_scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .clone(),
    );
    let right = ra2_map_document::document::MapDocument::new(
        right_scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .clone(),
    );
    let mut diff = Vec::new();
    for x in 0..left.base.header.cell_grid().side() {
        for y in 0..left.base.header.cell_grid().side() {
            let at = [x, y];
            if left.check_cell(at).is_err() {
                continue;
            }
            let a = left.terrain(at);
            let b = right.terrain(at);
            let oa = left.overlay(at);
            let ob = right.overlay(at);
            if a != b || oa != ob {
                if diff.len() < 40 {
                    diff.push(format!(
                        "{at:?}: terrain {a:?} != {b:?}; overlay {oa:?} != {ob:?}"
                    ));
                }
            }
        }
    }
    Ok(diff)
}
fn assert_height_levels_equal(install: &mut Install, left: Vec<u8>, right: Vec<u8>) -> Result<()> {
    let left_scene = load_scene_bytes(
        install,
        "height-left.map",
        "audit".into(),
        left,
        Instant::now(),
    )?;
    let right_scene = load_scene_bytes(
        install,
        "height-right.map",
        "audit".into(),
        right,
        Instant::now(),
    )?;
    let left = ra2_map_document::document::MapDocument::new(
        left_scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .clone(),
    );
    let right = ra2_map_document::document::MapDocument::new(
        right_scene
            .source
            .edit_base
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?
            .clone(),
    );
    let mut differences = Vec::new();
    for x in 0..left.base.header.cell_grid().side() {
        for y in 0..left.base.header.cell_grid().side() {
            let at = [x, y];
            if left.check_cell(at).is_ok() {
                let a = left.terrain(at).map(|value| value.level);
                let b = right.terrain(at).map(|value| value.level);
                if a != b && differences.len() < 20 {
                    differences.push(format!("{at:?}: {a:?} != {b:?}"));
                }
            }
        }
    }
    anyhow::ensure!(
        differences.is_empty(),
        "height levels differ: {}",
        differences.join(" | ")
    );
    println!("height brush: every cell height matches separately applied mirrored strokes");
    Ok(())
}
fn assert_spatial_equal(
    install: &mut Install,
    left: Vec<u8>,
    right: Vec<u8>,
    label: &str,
) -> Result<()> {
    if left != right {
        let diff = spatial_diff(install, left, right)?;
        anyhow::ensure!(diff.is_empty(), "{label} differs: {}", diff.join(" | "));
    }
    println!("{label}: mirrored spatial state matches independent edits");
    Ok(())
}
fn mirror_builtin(scene: &MapScene, at: [u16; 2], horizontal: bool) -> Option<[u16; 2]> {
    let (x, y) = vera20k_core::map::terrain::iso_to_screen(at[0], at[1], 0);
    let point = egui::pos2(x + 30., y + 15.);
    let center_y =
        (scene.source.header.width as f32 + scene.source.header.height as f32) * 15. + 30.;
    let reflected = if horizontal {
        egui::pos2(point.x, 2. * center_y - point.y)
    } else {
        egui::pos2(-point.x, point.y)
    };
    let (x, y) = vera20k_core::map::terrain::screen_to_iso(reflected.x, reflected.y);
    let (x, y) = (x.round() as u16, y.round() as u16);
    vera20k_core::map::playfield::size_diamond_contains(
        scene.source.header.width as i32,
        scene.source.header.height as i32,
        (x as i16, y as i16),
    )
    .then_some([x, y])
}
fn editor(scene: &MapScene, out: &Path) -> Result<Editor> {
    let mut e = Editor::new(egui::Context::default(), out.to_path_buf())?;
    e.attach(scene);
    Ok(e)
}

fn draw_water(e: &mut Editor, scene: &MapScene, mode: TerrainMode, path: &[[u16; 2]]) {
    e.activate_terrain_mode(mode);
    for (i, &at) in path.iter().enumerate() {
        e.pointer(
            scene,
            Some(at),
            i == 0 || mode == TerrainMode::WaterPolyline,
            true,
            false,
            None,
        );
    }
    let at = if mode == TerrainMode::WaterPolyline {
        e.pointer(scene, Some(path[0]), true, true, false, None);
        path[0]
    } else {
        *path.last().unwrap()
    };
    e.pointer(scene, Some(at), false, false, true, None);
}

fn audit_water(
    install: &mut Install,
    scene: &MapScene,
    out: &Path,
    filter: Option<&str>,
) -> Result<()> {
    let mut failed = Vec::new();
    for (name, mode, horizontal, path) in [
        (
            "water-rectangle-horizontal",
            TerrainMode::Water,
            true,
            vec![[54, 54], [66, 66]],
        ),
        (
            "water-outline-vertical",
            TerrainMode::WaterOutline,
            false,
            vec![[44, 72], [61, 72], [61, 83], [55, 83], [55, 91], [44, 91]],
        ),
        (
            "water-polyline-vertical",
            TerrainMode::WaterPolyline,
            false,
            vec![[44, 72], [61, 72], [61, 83], [55, 83], [55, 91], [44, 91]],
        ),
        (
            "water-vertical-offset",
            TerrainMode::Water,
            false,
            vec![[48, 74], [59, 87]],
        ),
        (
            "land-fill-vertical",
            TerrainMode::LandFill,
            false,
            vec![[56, 70], [63, 91]],
        ),
        (
            "shore-repair-vertical",
            TerrainMode::ShoreRepair,
            false,
            vec![[48, 74]],
        ),
    ] {
        if filter.is_some_and(|filter| !name.contains(filter)) {
            continue;
        }
        let shifted = name == "water-vertical-offset";
        let mirror_cell = |at| {
            let [x, y] = mirror_builtin(scene, at, horizontal).context("water mirror cell")?;
            Ok(if shifted { [x + 4, y - 4] } else { [x, y] })
        };
        let mut actual = editor(scene, out)?;
        let mut expected = editor(scene, out)?;
        let mirror: Vec<_> = path
            .iter()
            .copied()
            .map(mirror_cell)
            .collect::<Result<_>>()?;
        if matches!(mode, TerrainMode::LandFill | TerrainMode::ShoreRepair) {
            for editor in [&mut actual, &mut expected] {
                let seed = [[48, 74], [59, 87]];
                let reflected = [mirror_cell(seed[0])?, mirror_cell(seed[1])?];
                draw_water(editor, scene, TerrainMode::Water, &seed);
                draw_water(editor, scene, TerrainMode::Water, &reflected);
                if mode == TerrainMode::ShoreRepair {
                    // Replace one wet corner subtile on each bank with open
                    // water to create broken templates without changing extent.
                    let doc = editor.doc.as_mut().unwrap();
                    let water = doc.terrain([54, 80]).context("water seed")?;
                    for at in [seed[0], reflected[0]] {
                        let old = doc.terrain(at).context("shore corner")?;
                        anyhow::ensure!(
                            old != water && ra2_map_scene::shore_tools::wet(scene, old)
                        );
                        doc.set(Target::Terrain(at), Some(Value::Terrain(water)))?;
                    }
                    doc.commit("damage shore corners");
                }
            }
        }
        let before = actual.doc.as_ref().unwrap().snapshot().bytes()?;
        actual.symmetry = if horizontal {
            SymmetryMode::Horizontal
        } else {
            SymmetryMode::Vertical
        };
        if shifted {
            actual.set_symmetry_offset(scene, 4);
        }
        draw_water(&mut actual, scene, mode, &path);
        println!("{name}: {}", actual.status);
        let actual_bytes = actual.doc.as_ref().unwrap().snapshot().bytes()?;
        draw_water(&mut expected, scene, mode, &path);
        draw_water(&mut expected, scene, mode, &mirror);
        let expected_bytes = expected.doc.as_ref().unwrap().snapshot().bytes()?;
        if actual_bytes == before || expected_bytes == before {
            eprintln!("{name} produced no edits (reference: {})", expected.status);
            failed.push(name);
            continue;
        }
        render(install, actual_bytes.clone(), out, name)?;
        render(
            install,
            expected_bytes.clone(),
            out,
            &format!("{name}-reference"),
        )?;
        if let Err(error) = assert_spatial_equal(install, actual_bytes, expected_bytes, name) {
            eprintln!("{error}");
            failed.push(name);
        }
    }
    anyhow::ensure!(failed.is_empty(), "water cases failed: {failed:?}");
    Ok(())
}

fn drag(e: &mut Editor, scene: &MapScene, mode: TerrainMode, a: [u16; 2], b: [u16; 2]) {
    e.activate_terrain_mode(mode);
    e.pointer(scene, Some(a), true, true, false, None);
    e.pointer(scene, Some(b), false, true, false, None);
    e.pointer(scene, Some(b), false, false, true, None);
}

fn audit_shifted_plateau(install: &mut Install, scene: &MapScene, out: &Path) -> Result<()> {
    let mut actual = editor(scene, out)?;
    let mut expected = editor(scene, out)?;
    actual.symmetry = SymmetryMode::Horizontal;
    actual.set_symmetry_offset(scene, -9);
    let (a, b) = ([48, 67], [55, 74]);
    let reflected = |[x, y]: [u16; 2]| [151 - y, 151 - x];
    drag(&mut actual, scene, TerrainMode::Plateau, a, b);
    println!("plateau-horizontal-offset: {}", actual.status);
    for (a, b) in [(a, b), (reflected(a), reflected(b))] {
        drag(&mut expected, scene, TerrainMode::Plateau, a, b);
    }
    let doc = actual.doc.as_ref().unwrap();
    anyhow::ensure!(
        doc.terrain(a).is_some_and(|v| v.level == 4)
            && doc.terrain(reflected(a)).is_some_and(|v| v.level == 4)
    );
    let a = doc.snapshot().bytes()?;
    let b = expected.doc.as_ref().unwrap().snapshot().bytes()?;
    let name = "plateau-horizontal-offset";
    render(install, a.clone(), out, name)?;
    render(install, b.clone(), out, &format!("{name}-reference"))?;
    assert_spatial_equal(install, a, b, name)
}

fn audit_transport(install: &mut Install, scene: &MapScene, out: &Path) -> Result<()> {
    let swap = |[x, y]: [u16; 2]| [y, x];
    let mut failures = Vec::new();
    for kind in BridgeKind::ALL {
        let name = format!("bridge-{kind:?}");
        let mut actual = editor(scene, out)?;
        let mut expected = editor(scene, out)?;
        let (start, end) = if kind.high() {
            ([78, 55], [97, 55])
        } else {
            ([81, 53], [115, 53])
        };
        let banks = if kind.high() {
            vec![([66, 48], [80, 63]), ([94, 48], [110, 63])]
        } else {
            vec![([81, 41], [115, 66])]
        };
        for e in [&mut actual, &mut expected] {
            let doc = e.doc.as_mut().unwrap();
            for &(a, b) in &banks {
                for (a, b) in [(a, b), (swap(a), swap(b))] {
                    let cells = cliff_tools::rectangle(a, b);
                    let plan = if kind.high() {
                        cliff_tools::plan(doc, scene, cells, 0)?
                    } else {
                        shore_tools::plan(doc, scene, cells, Some(true))?
                    };
                    plan.apply(doc)?;
                }
            }
            e.commit(scene, "bridge banks");
            e.bridge_kind = kind;
        }
        let before = actual.doc.as_ref().unwrap().snapshot().bytes()?;
        actual.symmetry = SymmetryMode::Vertical;
        drag(&mut actual, scene, TerrainMode::Bridge, start, end);
        for (a, b) in [(start, end), (swap(start), swap(end))] {
            let doc = expected.doc.as_mut().unwrap();
            bridge_tools::plan(doc, scene, a, b, kind)?.apply(doc)?;
            expected.commit(scene, "reference bridge");
        }
        let actual_bytes = actual.doc.as_ref().unwrap().snapshot().bytes()?;
        let expected_bytes = expected.doc.as_ref().unwrap().snapshot().bytes()?;
        println!("{name}: {}", actual.status);
        render(install, actual_bytes.clone(), out, &name)?;
        render(
            install,
            expected_bytes.clone(),
            out,
            &format!("{name}-reference"),
        )?;
        if actual_bytes == before
            || assert_spatial_equal(install, actual_bytes, expected_bytes, &name).is_err()
        {
            failures.push(name);
        }
    }
    let mut actual = editor(scene, out)?;
    let mut expected = editor(scene, out)?;
    actual.symmetry = SymmetryMode::Vertical;
    for (name, mode, a, b) in [
        ("road-straight", TerrainMode::Road, [68, 52], [91, 52]),
        ("road-tee", TerrainMode::Road, [80, 52], [80, 64]),
        ("road-junction", TerrainMode::Road, [80, 52], [80, 44]),
        ("road-cut", TerrainMode::RoadCut, [85, 52], [89, 52]),
    ] {
        let before = actual.doc.as_ref().unwrap().snapshot().bytes()?;
        drag(&mut actual, scene, mode, a, b);
        drag(&mut expected, scene, mode, a, b);
        drag(&mut expected, scene, mode, swap(a), swap(b));
        let actual_bytes = actual.doc.as_ref().unwrap().snapshot().bytes()?;
        let expected_bytes = expected.doc.as_ref().unwrap().snapshot().bytes()?;
        println!("{name}: {}", actual.status);
        render(install, actual_bytes.clone(), out, name)?;
        render(
            install,
            expected_bytes.clone(),
            out,
            &format!("{name}-reference"),
        )?;
        if actual_bytes == before
            || assert_spatial_equal(install, actual_bytes, expected_bytes, name).is_err()
        {
            failures.push(name.to_string());
        }
    }
    let path = [[71, 54], [88, 54], [88, 65]];
    let ctx = egui::Context::default();
    let mut actual = Editor::new(ctx.clone(), out.to_path_buf())?;
    actual.attach(scene);
    actual.symmetry = SymmetryMode::Vertical;
    actual.activate_terrain_mode(TerrainMode::RoadPolyline);
    let before = actual.doc.as_ref().unwrap().snapshot().bytes()?;
    for at in path {
        actual.pointer(scene, Some(at), true, false, true, None);
    }
    let preview = actual.plateau_preview_plan(scene, path[2])?;
    anyhow::ensure!(
        preview.interior.contains(&swap(path[2])),
        "reflected route missing from preview"
    );
    let mut output = ctx.run_ui(
        egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        },
        |ui| actual.shortcuts(ui.ctx(), scene),
    );
    output.textures_delta.clear();
    let mut expected = editor(scene, out)?;
    let doc = expected.doc.as_mut().unwrap();
    for path in [path, path.map(swap)] {
        ra2_map_scene::road_tools::plan_polyline(doc, scene, &path, Default::default())?
            .apply(doc)?;
    }
    let a = actual.doc.as_ref().unwrap().snapshot().bytes()?;
    let b = doc.snapshot().bytes()?;
    anyhow::ensure!(a != before, "{}", actual.status);
    render(install, a.clone(), out, "road-polyline")?;
    render(install, b.clone(), out, "road-polyline-reference")?;
    assert_spatial_equal(install, a, b, "road-polyline")?;
    anyhow::ensure!(failures.is_empty(), "transport cases failed: {failures:?}");
    Ok(())
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let game = PathBuf::from(args.next().context("game dir")?);
    let out = PathBuf::from(
        args.next()
            .unwrap_or_else(|| "target/symmetry-audit".into()),
    );
    std::fs::create_dir_all(&out)?;
    let mut install = Install::open(&game)?;
    let bytes = NewMapOptions {
        title: "symmetry audit".into(),
        width: 80,
        height: 80,
        ..Default::default()
    }
    .bytes()?;
    let scene = load_scene_bytes(
        &mut install,
        "base.map",
        "audit".into(),
        bytes,
        Instant::now(),
    )?;
    let mode = args.next();
    if mode.as_deref().is_some_and(|arg| arg == "shifted-axes") {
        audit_shifted_plateau(&mut install, &scene, &out)?;
        return audit_water(&mut install, &scene, &out, Some("vertical-offset"));
    }
    if mode.as_deref().is_some_and(|arg| arg == "cross-axis") {
        let (a, b) = ([55, 72], [111, 72]);
        let ma = mirror_builtin(&scene, a, true).context("reflected brush start")?;
        let mb = mirror_builtin(&scene, b, true).context("reflected brush end")?;
        let base = editor(&scene, &out)?;
        for (name, tool) in [
            ("ore-cross-axis", Tool::Ore),
            ("template-cross-axis", Tool::Terrain),
        ] {
            let configure = |e: &mut Editor| {
                e.activate_tool(tool);
                e.terrain_mode = TerrainMode::Template;
                e.brush = 9;
                e.auto_lat = false;
            };
            let mut e = editor(&scene, &out)?;
            configure(&mut e);
            e.symmetry = SymmetryMode::Horizontal;
            e.pointer(&scene, Some(a), true, true, false, None);
            e.pointer(&scene, Some(b), false, true, false, None);
            let live = e.doc.as_ref().unwrap().snapshot().bytes()?;
            e.pointer(&scene, Some(b), false, false, true, None);
            let doc = e.doc.as_ref().unwrap();
            let saved = doc.snapshot().bytes()?;
            render(&mut install, saved.clone(), &out, name)?;
            for at in ra2_map_document::document::cell_line(a, b) {
                let mirror = mirror_builtin(&scene, at, true).context("reflected brush cell")?;
                let base = base.doc.as_ref().unwrap();
                let matched = if tool == Tool::Ore {
                    doc.overlay(at) != base.overlay(at) && doc.overlay(at) == doc.overlay(mirror)
                } else {
                    doc.terrain(at) != base.terrain(at) && doc.terrain(at) == doc.terrain(mirror)
                };
                anyhow::ensure!(matched, "{name}: missing stroke at {at:?} or {mirror:?}");
            }
            anyhow::ensure!(saved == live, "{name}: missing live edits");
            let mut reference = editor(&scene, &out)?;
            configure(&mut reference);
            for (a, b) in [(a, b), (ma, mb)] {
                reference.pointer(&scene, Some(a), true, true, false, None);
                reference.pointer(&scene, Some(b), false, true, false, None);
                reference.pointer(&scene, Some(b), false, false, true, None);
            }
            let expected = reference.doc.as_ref().unwrap().snapshot().bytes()?;
            render(
                &mut install,
                expected.clone(),
                &out,
                &format!("{name}-reference"),
            )?;
            assert_spatial_equal(&mut install, saved, expected, name)?;
        }
        return Ok(());
    }
    if mode.as_deref().is_some_and(|arg| arg == "transport") {
        return audit_transport(&mut install, &scene, &out);
    }
    if mode.as_deref().is_some_and(|arg| arg == "water") {
        let filter = args.next();
        return audit_water(
            &mut install,
            &scene,
            &out,
            filter.as_deref().and_then(std::ffi::OsStr::to_str),
        );
    }

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Terrain);
    e.terrain_mode = TerrainMode::Plateau;
    e.symmetry = SymmetryMode::Horizontal;
    e.pointer(&scene, Some([62, 62]), true, true, false, None);
    e.pointer(&scene, Some([66, 66]), false, true, false, None);
    e.pointer(&scene, Some([66, 66]), false, false, true, None);
    render(
        &mut install,
        e.doc.as_ref().unwrap().snapshot().bytes()?,
        &out,
        "cliff-plateau-horizontal",
    )?;

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Terrain);
    e.terrain_mode = TerrainMode::Plateau;
    e.symmetry = SymmetryMode::Vertical;
    e.pointer(&scene, Some([50, 70]), true, true, false, None);
    e.pointer(&scene, Some([54, 75]), false, true, false, None);
    e.pointer(&scene, Some([54, 75]), false, false, true, None);
    println!("vertical status: {}", e.status);
    render(
        &mut install,
        e.doc.as_ref().unwrap().snapshot().bytes()?,
        &out,
        "cliff-plateau-vertical",
    )?;

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Terrain);
    e.terrain_mode = TerrainMode::Template;
    e.brush = 9;
    e.symmetry = SymmetryMode::Horizontal;
    e.pointer(&scene, Some([62, 62]), true, true, false, None);
    e.pointer(&scene, Some([62, 62]), false, false, true, None);
    let stamped = e.doc.as_ref().unwrap().snapshot().bytes()?;
    let mut stamp_reference = editor(&scene, &out)?;
    stamp_reference.activate_tool(Tool::Terrain);
    stamp_reference.terrain_mode = TerrainMode::Template;
    stamp_reference.brush = 9;
    stamp_reference.pointer(&scene, Some([62, 62]), true, true, false, None);
    stamp_reference.pointer(&scene, Some([62, 62]), false, false, true, None);
    stamp_reference.pointer(&scene, Some([98, 98]), true, true, false, None);
    stamp_reference.pointer(&scene, Some([98, 98]), false, false, true, None);
    assert_eq!(
        stamped,
        stamp_reference.doc.as_ref().unwrap().snapshot().bytes()?,
        "terrain template mirror differs from independent placement"
    );
    render(&mut install, stamped, &out, "terrain-template-horizontal")?;

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Terrain);
    e.terrain_mode = TerrainMode::Raise;
    e.symmetry = SymmetryMode::Horizontal;
    e.pointer(&scene, Some([62, 62]), true, true, false, None);
    e.pointer(&scene, Some([65, 62]), false, true, false, None);
    e.pointer(&scene, Some([65, 62]), false, false, true, None);
    println!("height brush status: {}", e.status);
    let raised = e.doc.as_ref().unwrap().snapshot().bytes()?;
    let mut height_reference = editor(&scene, &out)?;
    height_reference.activate_terrain_mode(TerrainMode::Raise);
    height_reference.pointer(&scene, Some([62, 62]), true, true, false, None);
    height_reference.pointer(&scene, Some([65, 62]), false, true, false, None);
    height_reference.pointer(&scene, Some([65, 62]), false, false, true, None);
    let mirrored_start = mirror_builtin(&scene, [62, 62], true).context("height start mirror")?;
    let mirrored_end = mirror_builtin(&scene, [65, 62], true).context("height end mirror")?;
    height_reference.pointer(&scene, Some(mirrored_start), true, true, false, None);
    height_reference.pointer(&scene, Some(mirrored_end), false, true, false, None);
    height_reference.pointer(&scene, Some(mirrored_end), false, false, true, None);
    assert_height_levels_equal(
        &mut install,
        raised.clone(),
        height_reference.doc.as_ref().unwrap().snapshot().bytes()?,
    )?;
    render(&mut install, raised, &out, "height-horizontal")?;

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Place);
    e.section = "Structures".into();
    e.type_id = "GAPOWR".into();
    e.symmetry = SymmetryMode::Horizontal;
    e.pointer(&scene, Some([62, 72]), true, true, false, None);
    e.pointer(&scene, Some([62, 72]), false, false, true, None);
    let placed: Vec<_> = e
        .doc
        .as_ref()
        .unwrap()
        .record_iter()
        .filter(|(_, r)| r.section == "Structures")
        .map(|(_, r)| (r.type_id(), r.cell()))
        .collect();
    println!("building placement: {} {:?}", e.status, placed);
    let building_bytes = e.doc.as_ref().unwrap().snapshot().bytes()?;
    let mut building_reference = editor(&scene, &out)?;
    building_reference.activate_tool(Tool::Place);
    building_reference.section = "Structures".into();
    building_reference.type_id = "GAPOWR".into();
    for at in [[62, 72], [88, 98]] {
        building_reference.pointer(&scene, Some(at), true, true, false, None);
        building_reference.pointer(&scene, Some(at), false, false, true, None);
    }
    assert_eq!(
        building_bytes,
        building_reference
            .doc
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()?,
        "placed structure mirror differs from independent placement"
    );
    render(&mut install, building_bytes, &out, "building-horizontal")?;

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Waypoint);
    e.waypoint = 7;
    e.symmetry = SymmetryMode::Horizontal;
    e.pointer(&scene, Some([62, 78]), true, true, false, None);
    let waypoints: Vec<_> = e
        .doc
        .as_ref()
        .unwrap()
        .record_iter()
        .filter(|(_, r)| r.section == "Waypoints")
        .map(|(_, r)| (r.key.clone(), r.cell()))
        .collect();
    println!("waypoint placement: {} {:?}", e.status, waypoints);
    render(
        &mut install,
        e.doc.as_ref().unwrap().snapshot().bytes()?,
        &out,
        "waypoint-horizontal",
    )?;

    let mut e = editor(&scene, &out)?;
    e.activate_tool(Tool::Ore);
    e.symmetry = SymmetryMode::Horizontal;
    e.pointer(&scene, Some([62, 62]), true, true, false, None);
    e.pointer(&scene, Some([65, 62]), false, true, false, None);
    e.pointer(&scene, Some([65, 62]), false, false, true, None);
    println!("ore status: {}", e.status);
    let ore_bytes = e.doc.as_ref().unwrap().snapshot().bytes()?;
    let mut ore_reference = editor(&scene, &out)?;
    ore_reference.activate_tool(Tool::Ore);
    ore_reference.pointer(&scene, Some([62, 62]), true, true, false, None);
    ore_reference.pointer(&scene, Some([65, 62]), false, true, false, None);
    ore_reference.pointer(&scene, Some([65, 62]), false, false, true, None);
    for x in 62..=65 {
        let mirror = mirror_builtin(&scene, [x, 62], true).context("ore mirror cell")?;
        ore_reference.pointer(&scene, Some(mirror), true, true, false, None);
        ore_reference.pointer(&scene, Some(mirror), false, false, true, None);
    }
    assert_eq!(
        ore_bytes,
        ore_reference.doc.as_ref().unwrap().snapshot().bytes()?,
        "ore mirror differs from independent strokes"
    );
    render(&mut install, ore_bytes, &out, "ore-horizontal")?;

    Ok(())
}
