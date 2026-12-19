//! Scene rendering, depth, materials, and incremental updates.
use super::*;

fn turret_scene(
    fixture: &ra2_map_assets::test_support::Fixture,
    y_sort: i32,
    z_adjust: i32,
    level: u8,
    neighbor: Option<(&str, &str)>,
) -> (Install, crate::map::MapScene, u64) {
    let rules_path = fixture.0.join("rulesmd.ini");
    let rules = std::fs::read_to_string(&rules_path)
        .unwrap()
        .replace("TurretAnimYSort=512", &format!("TurretAnimYSort={y_sort}"))
        .replace(
            "TurretAnimZAdjust=-30",
            &format!("TurretAnimZAdjust={z_adjust}"),
        );
    std::fs::write(rules_path, rules).unwrap();
    let bytes = ra2_map_document::new_map::NewMapOptions {
        width: if level > 20 { 40 } else { 20 },
        height: if level > 20 { 40 } else { 20 },
        level,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) =
        ra2_map_document::source::SourceMap::parse("turret.map".into(), "test".into(), bytes)
            .unwrap();
    let mut doc = MapDocument::new(source.edit_base.as_ref().unwrap().clone());
    let at = if level > 20 { [40, 40] } else { [20, 20] };
    doc.add_record("Structures", at, "Neutral", "GUN").unwrap();
    if let Some((section, kind)) = neighbor {
        doc.add_record(section, at, "Neutral", kind).unwrap();
    }
    doc.commit("place");
    let mut install = fixture.install();
    install.catalog = ra2_map_assets::catalog::Catalog::load(&install.manager, &install.theater);
    let scene = crate::map::load_scene_bytes(
        &mut install,
        "turret.map",
        "test".into(),
        doc.snapshot().bytes().unwrap(),
        std::time::Instant::now(),
    )
    .unwrap();
    let reopened = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    let id = reopened
        .records()
        .into_iter()
        .find(|(_, record)| record.type_id() == "GUN")
        .unwrap()
        .0;
    let sprite = &scene.sprites.objects[&("Structures".into(), "GUN".into())];
    assert!(sprite.shp_turret.is_some() || sprite.voxel_turret.is_some());
    (install, scene, id)
}

fn unlit() -> ViewOptions {
    ViewOptions {
        lighting: false,
        remap: false,
        ..Default::default()
    }
}

fn fixture() -> VisualScene {
    let mut s = VisualScene::default();
    s.surfaces.push(std::sync::Arc::new(Surface {
        size: [2, 1],
        rgba: vec![50, 100, 150, 255, 60, 120, 180, 255],
        original: Vec::new(),
        framework: vec![220, 180, 200, 255, 200, 160, 180, 255],
        mip_mask: Vec::new(),
        unlit: Vec::new(),
        depth: vec![200, 200],
        blend: 0,
    }));
    s.surfaces.push(std::sync::Arc::new(Surface {
        size: [2, 1],
        rgba: vec![255, 0, 0, 255, 0, 255, 0, 255],
        original: vec![0, 0, 255, 255, 0, 0, 255, 255],
        framework: Vec::new(),
        mip_mask: Vec::new(),
        unlit: Vec::new(),
        depth: vec![201, 199],
        blend: 0,
    }));
    s.draws.push(Draw {
        light_level: None,
        surface: 0,
        position: [0., 0.],
        base: 0,
        tint: [1.; 3],
        layer: 0,
        writes: true,
        owner: None,
    });
    s.draws.push(Draw {
        light_level: None,
        surface: 1,
        position: [0., 0.],
        base: 0,
        tint: [0.5; 3],
        layer: 2,
        writes: false,
        owner: Some(9),
    });
    s.index();
    s
}

mod blending;
mod building_health;
mod depth;
mod framework;
mod lighting;
mod turrets;

mod aircraft_context;
mod object_preview;
