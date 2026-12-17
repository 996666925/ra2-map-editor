use super::*;
use crate::{
    editing::{Editor, SymmetryMode, Tool},
    new_map::NewMapOptions,
    test_support::editor,
};
use ra2_map_assets::{terrain_library::TerrainCategory, test_support::Fixture};
use ra2_map_document::document::{Target, TerrainValue, Value};
use std::time::Instant;

fn facing_record(section: &str, facing: u8) -> crate::document::Record {
    crate::document::Record {
        section: section.into(),
        key: "7".into(),
        value: if section == "Infantry" {
            format!("Neutral,TEST,256,40,25,1,Guard,{facing},opaque").into_bytes()
        } else {
            format!("Neutral,TEST,256,40,25,{facing},Guard,opaque").into_bytes()
        },
        coordinate_radix: 1000,
        derelict: section == "Structures",
    }
}

#[test]
fn mirrored_object_facings_follow_native_compass_and_are_exact_involutions() {
    use crate::editing::symmetry::mirror_record;
    use vera20k_core::util::direction::{DIRECTION_DELTAS, direction_from_delta};
    // Check the actual native cell directions, including all four diagonals.
    for (mode, transform) in [(SymmetryMode::Horizontal, 0), (SymmetryMode::Vertical, 1)] {
        for (direction, &(dx, dy)) in DIRECTION_DELTAS.iter().enumerate() {
            let reflected = if transform == 0 { (-dy, -dx) } else { (dy, dx) };
            let expected = direction_from_delta(reflected.0, reflected.1).unwrap() * 32;
            for section in ["Units", "Structures", "Aircraft", "Infantry"] {
                let record = facing_record(section, direction as u8 * 32);
                let mirrored = mirror_record(&record, [25, 40], mode).unwrap();
                let column = if section == "Infantry" { 7 } else { 5 };
                assert_eq!(mirrored.fields()[column], expected.to_string());
            }
        }
        for facing in 0..=u8::MAX {
            for section in ["Units", "Structures", "Aircraft", "Infantry"] {
                let mut record = facing_record(section, facing);
                // Opaque legacy bytes after the facing are not rewritten.
                record.value.extend([b',', 0x81, 0xfe]);
                let mirrored = mirror_record(&record, [25, 40], mode).unwrap();
                assert_eq!(mirror_record(&mirrored, [40, 25], mode).unwrap(), record);
                let opposite = mirror_record(
                    &mirrored,
                    [40, 25],
                    if mode == SymmetryMode::Horizontal {
                        SymmetryMode::Vertical
                    } else {
                        SymmetryMode::Horizontal
                    },
                )
                .unwrap();
                let column = if section == "Infantry" { 7 } else { 5 };
                assert_eq!(
                    opposite.fields()[column],
                    facing.wrapping_add(128).to_string()
                );
            }
        }
    }
}

#[test]
fn mirrored_records_without_facing_keep_their_payload() {
    use crate::editing::symmetry::mirror_record;
    for (section, key, value) in [
        ("Terrain", "25040", "TREE,opaque"),
        ("Smudge", "7", "CRATER,40,25,opaque"),
        ("Waypoints", "7", "25040"),
    ] {
        let record = crate::document::Record {
            section: section.into(),
            key: key.into(),
            value: value.as_bytes().to_vec(),
            coordinate_radix: 1000,
            derelict: false,
        };
        for mode in [SymmetryMode::Horizontal, SymmetryMode::Vertical] {
            assert_eq!(
                mirror_record(&record, [25, 40], mode).unwrap(),
                record.moved([25, 40]).unwrap()
            );
        }
    }
}

#[test]
fn gui_and_region_mirror_share_facings_on_shifted_axes() {
    use ra2_map_document::region::{Clipboard, RegionLayers};
    use ra2_map_mcp::contracts::SymmetryAxis;
    let scene = cliff_scene();
    for (mode, axis, offset) in [
        (SymmetryMode::Horizontal, SymmetryAxis::Horizontal, 5),
        (SymmetryMode::Vertical, SymmetryAxis::Vertical, -7),
    ] {
        let (mut editor, _, root) = editor();
        editor.attach(&scene);
        let mut source_cells = BTreeSet::new();
        for (index, section) in ["Units", "Structures", "Aircraft", "Infantry"]
            .into_iter()
            .enumerate()
        {
            let at = [40 + index as u16, 25];
            source_cells.insert(at);
            let record = facing_record(section, 11 + index as u8 * 32)
                .moved(at)
                .unwrap();
            editor
                .session
                .document
                .as_mut()
                .unwrap()
                .insert_record(record)
                .unwrap();
        }
        let clipboard = Clipboard::capture(
            editor.session.document.as_ref().unwrap(),
            &source_cells,
            RegionLayers {
                terrain: false,
                overlays: false,
                objects: [true; 6],
                waypoints: false,
                cell_tags: false,
            },
        )
        .unwrap();
        let planned =
            crate::editing::symmetry::mirror_region(&scene, &clipboard, axis, offset).unwrap();
        assert_eq!(planned.records.len(), 4);
        editor.gesture.pending_symmetry = Some((mode, offset, Tool::Place));
        editor.apply_pending_symmetry(&scene);
        let document = editor.session.document.as_ref().unwrap();
        for (_, expected) in &planned.records {
            let actual = document
                .record_iter()
                .find(|(_, record)| {
                    record.section == expected.section && record.cell() == expected.cell()
                })
                .unwrap()
                .1;
            assert_eq!(actual.value, expected.value);
            assert_eq!(actual.derelict, expected.derelict);
        }
        for (_, record) in &clipboard.records {
            let at = record.cell().unwrap();
            let target = Editor::mirror_cell(&scene, at, mode, offset).unwrap();
            // The translated axis is a reflection through its actual midpoint.
            assert_eq!(Editor::mirror_cell(&scene, target, mode, offset), Some(at));
            let twice = crate::editing::symmetry::mirror_record(
                &crate::editing::symmetry::mirror_record(record, target, mode).unwrap(),
                at,
                mode,
            )
            .unwrap();
            assert_eq!(twice, *record);
        }
        drop(editor);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn moving_an_existing_mirror_pair_reflects_the_source_facing_only_once() {
    let scene = cliff_scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    let original = facing_record("Units", 11);
    let source = editor
        .session
        .document
        .as_mut()
        .unwrap()
        .insert_record(original.clone())
        .unwrap();
    let counterpart = crate::editing::symmetry::mirror_record(
        &original,
        Editor::mirror_cell(&scene, [40, 25], SymmetryMode::Horizontal, 0).unwrap(),
        SymmetryMode::Horizontal,
    )
    .unwrap()
    .patched(&[(2, "100".into())])
    .unwrap();
    let pair = editor
        .session
        .document
        .as_mut()
        .unwrap()
        .insert_record(counterpart)
        .unwrap();
    editor.commit(&scene, "pair");
    for at in [[41, 25], [42, 25]] {
        let moved = editor
            .session
            .document
            .as_ref()
            .unwrap()
            .record(source)
            .unwrap()
            .moved(at)
            .unwrap();
        editor
            .session
            .document
            .as_mut()
            .unwrap()
            .set(Target::Record(source), Some(Value::Record(moved)))
            .unwrap();
        editor.gesture.pending_symmetry = Some((SymmetryMode::Horizontal, 0, Tool::Move));
        editor.apply_pending_symmetry(&scene);
        let mirrored = editor
            .session
            .document
            .as_ref()
            .unwrap()
            .record(pair)
            .unwrap();
        assert_eq!(
            mirrored.cell(),
            Editor::mirror_cell(&scene, at, SymmetryMode::Horizontal, 0)
        );
        assert_eq!(mirrored.fields()[5], "53");
        assert_eq!(
            mirrored.fields()[2],
            "100",
            "counterpart properties survive movement"
        );
        editor.commit(&scene, "move pair");
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn write_tunnel_template(path: &std::path::Path, width: u32, height: u32) {
    let count = (width * height) as usize;
    let mut bytes = Vec::new();
    for dimension in [width, height, 4, 2] {
        bytes.extend(dimension.to_le_bytes());
    }
    bytes.resize(16 + count * 4, 0);
    for sub in 0..count {
        let offset = bytes.len();
        bytes[16 + sub * 4..20 + sub * 4].copy_from_slice(&(offset as u32).to_le_bytes());
        bytes.resize(offset + 52, 0);
        bytes.extend([0, 1, 1, 0]);
    }
    std::fs::write(path, bytes).unwrap();
}
fn cliff_scene() -> crate::map::MapScene {
    let fixture = Fixture::with_authoring();
    let ini_path = fixture.0.join("temperatmd.ini");
    let ini = std::fs::read_to_string(&ini_path)
        .unwrap()
        .replace("ClearTile=0", "ClearTile=0\nTunnels=5");
    std::fs::write(
        ini_path,
        format!("{ini}\n[TileSet0005]\nSetName=Tunnel Set\nFileName=tunnel\nTilesInSet=2\n"),
    )
    .unwrap();
    write_tunnel_template(&fixture.0.join("tunnel01.tem"), 4, 3);
    write_tunnel_template(&fixture.0.join("tunnel02.tem"), 3, 4);
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    crate::map::load_scene_bytes(
        &mut install,
        "symmetry.map",
        "test".into(),
        NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap()
}

#[test]
fn built_in_symmetry_mirrors_complete_cliff_and_tunnel_templates() {
    let scene = cliff_scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    for category in [TerrainCategory::Cliff, TerrainCategory::Tunnel] {
        for symmetry in [SymmetryMode::Horizontal, SymmetryMode::Vertical] {
            let origin: crate::document::Cell = match symmetry {
                SymmetryMode::Horizontal => [25, 25],
                SymmetryMode::Vertical => [30, 25],
                _ => unreachable!(),
            };
            let mut matching_stamp = None;
            for (&(tile, variant), template) in &scene.palette.templates {
                if variant != 0
                    || template.width == 0
                    || !scene
                        .palette
                        .groups
                        .get(&tile)
                        .is_some_and(|group| group.category == category)
                {
                    continue;
                }
                let Some(raw) = scene
                    .palette
                    .raw_ids
                    .iter()
                    .find_map(|(&raw, &mapped)| (mapped == tile).then_some(raw))
                else {
                    continue;
                };
                let width = usize::from(template.width);
                let mut edits = Vec::new();
                let mut destinations = BTreeSet::new();
                let mut valid = true;
                for (sub, part) in template.cells.iter().enumerate() {
                    let Some(part) = part else { continue };
                    let [Some(x), Some(y)] = [
                        origin[0].checked_add((sub % width) as u16),
                        origin[1].checked_add((sub / width) as u16),
                    ] else {
                        valid = false;
                        break;
                    };
                    let at = [x, y];
                    let Some(mirrored) = Editor::mirror_cell(&scene, at, symmetry, 0) else {
                        valid = false;
                        break;
                    };
                    let value = TerrainValue {
                        tile: raw,
                        sub: sub as u8,
                        level: 8 + part.height,
                        ice: 0,
                    };
                    let Some(mirrored_value) =
                        Editor::mirror_terrain_value(&scene, value, at, mirrored, symmetry, 0)
                    else {
                        valid = false;
                        break;
                    };
                    if !destinations.insert(mirrored) {
                        valid = false;
                        break;
                    }
                    edits.push((at, mirrored, value, mirrored_value));
                }
                if valid && !edits.is_empty() {
                    matching_stamp = Some(edits);
                    break;
                }
            }

            let edits = matching_stamp.unwrap_or_else(|| {
                panic!("fixture should contain a matching reflected template for {category:?}")
            });
            for (at, _, value, _) in &edits {
                editor
                    .session
                    .document
                    .as_mut()
                    .unwrap()
                    .set(Target::Terrain(*at), Some(Value::Terrain(*value)))
                    .unwrap();
            }
            editor.gesture.pending_symmetry = Some((symmetry, 0, Tool::Terrain));
            let clip = ra2_map_document::region::Clipboard::capture(
                editor.session.document.as_ref().unwrap(),
                &edits.iter().map(|(at, _, _, _)| *at).collect(),
                ra2_map_document::region::RegionLayers {
                    terrain: true,
                    overlays: false,
                    objects: [false; 6],
                    waypoints: false,
                    cell_tags: false,
                },
            )
            .unwrap();
            let axis = if symmetry == SymmetryMode::Horizontal {
                ra2_map_mcp::contracts::SymmetryAxis::Horizontal
            } else {
                ra2_map_mcp::contracts::SymmetryAxis::Vertical
            };
            let mapped = crate::editing::symmetry::mirror_region(&scene, &clip, axis, 0).unwrap();
            for (_, at, _, expected) in &edits {
                assert_eq!(
                    mapped.cells.iter().find(|c| c.at == *at).unwrap().terrain,
                    Some(*expected)
                );
            }
            if clip.cells.len() > 1 {
                let mut incomplete = clip.clone();
                incomplete.cells.pop();
                assert!(
                    crate::editing::symmetry::mirror_region(&scene, &incomplete, axis, 0).is_err()
                );
            }
            editor.apply_pending_symmetry(&scene);
            for (_, mirrored, _, expected) in edits {
                assert_eq!(
                    editor.session.document.as_ref().unwrap().terrain(mirrored),
                    Some(expected)
                );
            }
            editor.session.document.as_mut().unwrap().cancel();
        }
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn symmetry_copies_terrain_overlays_and_new_waypoints() {
    let scene = cliff_scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    let source = [24, 25];
    let symmetry = SymmetryMode::Horizontal;
    let mirrored = Editor::mirror_cell(&scene, source, symmetry, 0).unwrap();
    assert_ne!(source, mirrored);

    let original_terrain = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .terrain(source)
        .unwrap();
    let changed_terrain = TerrainValue {
        level: original_terrain.level.saturating_add(1),
        ..original_terrain
    };
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .set(
            Target::Terrain(source),
            Some(Value::Terrain(changed_terrain)),
        )
        .unwrap();
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .set(Target::Overlay(source), Some(Value::Overlay(1, 3)))
        .unwrap();
    editor
        .session
        .document
        .as_mut()
        .unwrap()
        .waypoint(120, source)
        .unwrap();
    editor.gesture.pending_symmetry = Some((symmetry, 0, Tool::Waypoint));
    editor.apply_pending_symmetry(&scene);

    assert_eq!(
        editor.session.document.as_ref().unwrap().terrain(mirrored),
        Some(changed_terrain)
    );
    assert_eq!(
        editor.session.document.as_ref().unwrap().overlay(mirrored),
        (1, 3)
    );
    assert!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .record_iter()
            .any(|(_, record)| {
                record.section == "Waypoints" && record.cell() == Some(mirrored)
            })
    );

    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn accepted_cell_mirrors_are_involutions_and_do_not_collide() {
    let scene = cliff_scene();
    for symmetry in [SymmetryMode::Horizontal, SymmetryMode::Vertical] {
        let mut destinations = BTreeMap::new();
        for x in 0..160u16 {
            for y in 0..160u16 {
                let at = [x, y];
                if !vera20k_core::map::playfield::size_diamond_contains(
                    scene.source.header.width as i32,
                    scene.source.header.height as i32,
                    (x as i16, y as i16),
                ) {
                    continue;
                }
                let Some(mirrored) = Editor::mirror_cell(&scene, at, symmetry, 0) else {
                    continue;
                };
                assert_eq!(
                    Editor::mirror_cell(&scene, mirrored, symmetry, 0),
                    Some(at),
                    "reflection must return to the original cell"
                );
                assert!(
                    destinations
                        .insert(mirrored, at)
                        .is_none_or(|old| old == at)
                );
            }
        }
    }
}

#[test]
fn shifted_axes_remember_offsets_and_draw_the_exact_mirror_midpoint() {
    let scene = shoreline_scene();
    let (mut e, ctx, root) = editor();
    e.attach(&scene);
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800., 600.));
    let camera = crate::camera::MapCamera {
        center: egui::pos2(0., 2430.),
        zoom: 0.5,
    };
    let world = camera.world_rect(rect);
    for (mode, offset, other, expected_coord) in [
        (SymmetryMode::Horizontal, -7, [81, 98], 153. * 15. + 30.),
        (SymmetryMode::Vertical, 9, [81, 46], 9. * 30.),
    ] {
        e.symmetry = mode;
        e.set_symmetry_offset(&scene, offset);
        let a = [55, 72];
        assert_eq!(Editor::mirror_cell(&scene, a, mode, offset), Some(other));
        assert_eq!(Editor::mirror_cell(&scene, other, mode, offset), Some(a));
        let expected = match mode {
            SymmetryMode::Horizontal => {
                let y = (expected_coord - world.top()) * camera.zoom;
                [egui::pos2(0., y), egui::pos2(800., y)]
            }
            _ => {
                let x = (expected_coord - world.left()) * camera.zoom;
                [egui::pos2(x, 0.), egui::pos2(x, 600.)]
            }
        };
        let output = crate::test_support::run_ui(&ctx, Default::default(), |ui| {
            e.paint_symmetry_axis(ui.painter(), &scene, rect, &camera);
        });
        assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::LineSegment { points, .. } if *points == expected)));
    }
    e.symmetry = SymmetryMode::Horizontal;
    assert_eq!(e.symmetry_offset(&scene), -7);
    e.set_symmetry_offset(&scene, 0);
    assert_eq!(e.symmetry_offset(&scene), 0);
    e.symmetry = SymmetryMode::Vertical;
    assert_eq!(e.symmetry_offset(&scene), 9);
    e.set_symmetry_offset(&scene, i16::MAX);
    assert_eq!(e.symmetry_offset(&scene), 79);
    assert_eq!(Editor::mirror_cell(&scene, [70, 70], e.symmetry, 79), None);
    drop(e);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mirrored_closed_cliff_plateau_matches_freshly_authored_contour() {
    let fixture = Fixture::with_cliffs();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "symmetry-cliff.map",
        "test".into(),
        NewMapOptions {
            width: 40,
            height: 40,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    editor.activate_terrain_mode(TerrainMode::Plateau);
    editor.symmetry = SymmetryMode::Horizontal;
    editor.set_symmetry_offset(&scene, 5);
    let interior = ra2_map_scene::cliff_tools::rectangle([31, 20], [36, 25]);
    let plan = ra2_map_scene::cliff_authoring::reshape(
        editor.session.document.as_ref().unwrap(),
        &scene,
        interior.clone(),
        0,
        false,
    )
    .unwrap();
    let mirrored_interior: BTreeSet<_> = plan
        .interior
        .iter()
        .map(|&[x, y]| [85 - y, 85 - x])
        .collect();
    let mut expected = editor.session.document.as_ref().unwrap().fork();
    plan.apply(&mut expected).unwrap();
    ra2_map_scene::cliff_authoring::reshape(
        &expected,
        &scene,
        mirrored_interior.clone(),
        plan.base,
        false,
    )
    .unwrap()
    .apply(&mut expected)
    .unwrap();
    editor.pointer(&scene, Some([31, 20]), true, true, false, None);
    let preview = editor.plateau_preview_plan(&scene, [36, 25]).unwrap();
    assert!(preview.interior.is_superset(&mirrored_interior));
    editor.pointer(&scene, Some([36, 25]), false, false, true, None);
    let doc = editor.session.document.as_ref().unwrap();
    assert!(
        preview
            .edits
            .iter()
            .all(|(&at, &v)| doc.terrain(at) == Some(v))
    );
    for x in 0..scene.source.header.cell_grid().side() {
        for y in 0..scene.source.header.cell_grid().side() {
            let at = [x, y];
            if doc.check_cell(at).is_ok() {
                let actual = doc.terrain(at).unwrap();
                let wanted = expected.terrain(at).unwrap();
                assert_eq!(actual.level, wanted.level, "height mismatch at {at:?}");
                let is_cliff = |value: TerrainValue| {
                    scene
                        .palette
                        .raw_ids
                        .get(&value.tile)
                        .and_then(|tile| scene.palette.groups.get(tile))
                        .is_some_and(|group| group.category == TerrainCategory::Cliff)
                };
                assert_eq!(
                    is_cliff(actual),
                    is_cliff(wanted),
                    "cliff contour mismatch at {at:?}"
                );
                if is_cliff(wanted) {
                    let part_height = |value: TerrainValue| {
                        let tile = scene.palette.raw_ids[&value.tile];
                        scene.palette.templates[&(tile, 0)].cells[usize::from(value.sub)]
                            .unwrap()
                            .height
                    };
                    assert_eq!(
                        actual.level - part_height(actual),
                        wanted.level - part_height(wanted),
                        "cliff base mismatch at {at:?}"
                    );
                }
            }
        }
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn overlapping_mirrored_cliffs_reject_the_whole_stroke_without_partial_walls() {
    let fixture = Fixture::with_cliffs();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "symmetry-cliff-overlap.map",
        "test".into(),
        NewMapOptions {
            width: 80,
            height: 80,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    editor.activate_tool(Tool::Terrain);
    editor.terrain_mode = ra2_map_scene::terrain_tools::TerrainMode::Plateau;
    editor.symmetry = SymmetryMode::Vertical;
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    editor.pointer(&scene, Some([58, 64]), true, true, false, None);
    editor.pointer(&scene, Some([62, 69]), false, true, false, None);
    editor.pointer(&scene, Some([62, 69]), false, false, true, None);
    assert!(
        editor.status.contains("对称悬崖无法完整闭合"),
        "{}",
        editor.status
    );
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

fn shoreline_scene() -> crate::map::MapScene {
    let fixture = Fixture::with_joining();
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    crate::map::load_scene_bytes(
        &mut install,
        "symmetry-shore.map",
        "test".into(),
        NewMapOptions {
            width: 80,
            height: 80,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap()
}

#[test]
fn symmetric_water_preview_and_commit_use_complete_shores_on_both_sides() {
    use ra2_map_scene::{shore_tools, terrain_tools::TerrainMode};

    let scene = shoreline_scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    editor.symmetry = SymmetryMode::Vertical;
    let outline = &[[44, 72], [61, 72], [61, 83], [55, 83], [55, 91], [44, 91]];
    for (mode, path) in [
        (TerrainMode::Water, &[[48, 74], [59, 87]][..]),
        (TerrainMode::WaterOutline, &outline[..]),
        (TerrainMode::WaterPolyline, &outline[..]),
    ] {
        let before = editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        editor.activate_terrain_mode(mode);
        for (i, &at) in path.iter().enumerate() {
            let press = i == 0 || mode == TerrainMode::WaterPolyline;
            editor.pointer(&scene, Some(at), press, true, false, None);
        }
        let last = *path.last().unwrap();
        let preview = editor.plateau_preview_plan(&scene, last).unwrap();
        assert_eq!(
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        assert!(!preview.cliffs.is_empty());
        assert!(!preview.interior.is_empty());
        for &[x, y] in &preview.interior {
            assert!(preview.interior.contains(&[y, x]));
        }
        for p in [[50, 78], [78, 50]] {
            assert!(shore_tools::wet(&scene, preview.edits[&p]));
        }
        // Compare the preview and committed bytes to independent, normal
        // shoreline generation in the mirrored orientation, not to TMP copies.
        let mut expected = editor.session.document.as_ref().unwrap().fork();
        let source = preview
            .interior
            .iter()
            .copied()
            .filter(|[x, y]| x < y)
            .collect();
        let mirrored = preview
            .interior
            .iter()
            .copied()
            .filter(|[x, y]| x > y)
            .collect();
        for selection in [source, mirrored] {
            shore_tools::plan(&expected, &scene, selection, Some(true))
                .unwrap()
                .apply(&mut expected)
                .unwrap();
        }
        if mode == TerrainMode::WaterPolyline {
            editor.pointer(&scene, Some(path[0]), true, true, false, None);
        } else {
            editor.pointer(&scene, Some(last), false, false, true, None);
        }
        let after = editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap();
        assert!(
            after == expected.snapshot().bytes().unwrap(),
            "{mode:?}: {}",
            editor.status
        );
        editor.history(false, &scene);
        assert_eq!(
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
        editor.history(true, &scene);
        assert_eq!(
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            after
        );
        editor.history(false, &scene);
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn mirrored_shore_respects_destination_protection_without_writing_either_side() {
    use ra2_map_scene::terrain_tools::TerrainMode;
    let scene = shoreline_scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    let doc = editor.session.document.as_mut().unwrap();
    doc.set(Target::Overlay([78, 50]), Some(Value::Overlay(1, 0)))
        .unwrap();
    doc.commit("protect mirror only");
    let before = doc.snapshot().bytes().unwrap();

    editor.symmetry = SymmetryMode::Vertical;
    editor.activate_terrain_mode(TerrainMode::Water);
    editor.pointer(&scene, Some([48, 74]), true, true, false, None);
    editor.pointer(&scene, Some([59, 87]), false, true, false, None);
    assert!(editor.plateau_preview_plan(&scene, [59, 87]).is_err());
    editor.pointer(&scene, Some([59, 87]), false, false, true, None);
    assert!(editor.status.contains("78,50"), "{}", editor.status);
    assert_eq!(
        editor
            .session
            .document
            .as_ref()
            .unwrap()
            .snapshot()
            .bytes()
            .unwrap(),
        before
    );
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn water_touching_the_axis_builds_one_lake_without_an_internal_shore() {
    use ra2_map_scene::{shore_tools, terrain_tools::TerrainMode};

    let scene = shoreline_scene();
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    editor.symmetry = SymmetryMode::Vertical;
    editor.activate_terrain_mode(TerrainMode::Water);
    let (start, end) = ([60, 68], [77, 85]);
    editor.pointer(&scene, Some(start), true, true, false, None);
    editor.pointer(&scene, Some(end), false, true, false, None);
    let preview = editor.plateau_preview_plan(&scene, end).unwrap();
    editor.pointer(&scene, Some(end), false, false, true, None);
    let doc = editor.session.document.as_ref().unwrap();
    for at in [[70, 74], [71, 73], [72, 73], [73, 72], [73, 71], [74, 70]] {
        let terrain = doc.terrain(at).unwrap();
        let tile = scene.palette.raw_ids[&terrain.tile];
        assert!(shore_tools::wet(&scene, terrain), "dry seam at {at:?}");
        let water = scene.palette.tile_ids.unwrap().water_base;
        assert!(
            (water..water + 14).contains(&i32::from(tile)),
            "shore seam at {at:?}"
        );
        assert!(preview.interior.contains(&at));
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn crossing_the_axis_paints_both_halves_during_drag_and_undoes_once() {
    let mut scene = shoreline_scene();
    scene.brushes[0].raw = 1337; // Distinct saved value for the one-cell fixture brush.
    let (mut editor, _, root) = editor();
    editor.attach(&scene);
    editor.auto_walls = false;
    editor.auto_lat = false;
    // Horizontal axis in an 80x80 map is rx + ry = 160.
    let (a, b) = ([55, 72], [111, 72]);
    let expected: BTreeSet<_> = cell_line(a, b)
        .into_iter()
        .flat_map(|[x, y]| [[x, y], [160 - y, 160 - x]])
        .collect();
    assert_eq!(expected.len(), 113); // Shared cell on the axis is included just once.
    let before = editor
        .session
        .document
        .as_ref()
        .unwrap()
        .snapshot()
        .bytes()
        .unwrap();
    for (tool, mode) in [
        (Tool::Overlay, TerrainMode::Subtile),
        (Tool::Terrain, TerrainMode::Subtile),
        (Tool::Terrain, TerrainMode::Template),
    ] {
        editor.activate_tool(tool);
        editor.terrain_mode = mode;
        editor.brush = 0;
        editor.overlay_id = 1;
        editor.overlay_frame = 3;
        editor.symmetry = SymmetryMode::Horizontal;
        editor.pointer(&scene, Some(a), true, true, false, None);
        editor.pointer(&scene, Some(b), false, true, false, None);
        assert_eq!(editor.gesture.feedback, expected, "{tool:?}/{mode:?}");
        let doc = editor.session.document.as_ref().unwrap();
        assert!(expected.iter().all(|&at| match tool {
            Tool::Overlay => editor.overlays().get(&at) == Some(&(1, 3)),
            _ => doc.terrain(at).is_some_and(|v| v.tile == 1337),
        }));
        let live = doc.snapshot().bytes().unwrap();
        editor.pointer(&scene, Some(b), false, false, true, None);
        assert_eq!(
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            live
        );
        if tool == Tool::Overlay {
            editor.activate_tool(Tool::Erase);
            editor.erase_brush_size = 1;
            editor.pointer(&scene, Some(b), true, true, false, None);
            editor.pointer(&scene, Some(a), false, true, false, None);
            assert!(
                expected
                    .iter()
                    .all(|at| !editor.overlays().contains_key(at))
            );
            editor.pointer(&scene, Some(a), false, false, true, None);
            assert_eq!(
                editor
                    .session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                before
            );
            editor.history(false, &scene);
            assert_eq!(
                editor
                    .session
                    .document
                    .as_ref()
                    .unwrap()
                    .snapshot()
                    .bytes()
                    .unwrap(),
                live
            );
        }
        editor.history(false, &scene);
        assert_eq!(
            editor
                .session
                .document
                .as_ref()
                .unwrap()
                .snapshot()
                .bytes()
                .unwrap(),
            before
        );
    }
    drop(editor);
    std::fs::remove_dir_all(root).unwrap();
}
