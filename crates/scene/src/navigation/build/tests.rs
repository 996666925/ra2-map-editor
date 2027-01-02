use super::*;
use ra2_map_assets::{
    map_resources::{AresMode, MapResources},
    test_support::Fixture,
};
use ra2_map_document::{
    document::{MapDocument, Target, Value},
    new_map::NewMapOptions,
};
use vera20k_core::map::resolved_terrain::zone_class;

const GROUND: Endpoint = Endpoint {
    cell: [1, 1],
    deck: false,
};
const DECK: Endpoint = Endpoint {
    deck: true,
    ..GROUND
};

fn single(land: LandType, zone: u8) -> World {
    World {
        width: 2,
        height: 2,
        cells: vec![Cell {
            at: GROUND.cell,
            level: -1,
            slope: 0,
            transition: false,
            deck: None,
            outside: false,
            land: Some(land),
            zone,
            speeds: Speeds {
                known: u8::MAX,
                positive: u8::MAX,
            },
        }],
        objects: HashMap::new(),
        units: Vec::new(),
        tubes: HashMap::new(),
        incomplete: false,
    }
}

fn project(w: &World, profile: Profile) -> Grid {
    w.project(
        &Options {
            profile,
            ..Default::default()
        },
        &|| false,
    )
    .unwrap()
}

#[test]
fn partial_occupation_leaves_infantry_space_only() {
    let mut world = single(LandType::Clear, zone_class::GROUND);
    world
        .objects
        .insert(GROUND.cell, vec![(Obstacle::Tree(3), "TREE".to_owned())]);
    let vehicle = project(&world, Profile::Track);
    assert_eq!(vehicle.node(GROUND).unwrap().reason, Reason::Tree);
    assert_eq!(vehicle.sources[&GROUND], "TREE");
    let infantry = project(&world, Profile::Infantry);
    assert_eq!(infantry.node(GROUND).unwrap().reason, Reason::Open);
    assert!(!infantry.sources.contains_key(&GROUND));
    world
        .objects
        .get_mut(&GROUND.cell)
        .unwrap()
        .push((Obstacle::Tree(4), "TREE2".to_owned()));
    assert_eq!(
        project(&world, Profile::Infantry)
            .node(GROUND)
            .unwrap()
            .reason,
        Reason::Tree
    );
}

#[test]
fn water_and_deck_are_distinct_surfaces() {
    let mut world = single(LandType::Water, zone_class::WATER);
    world.cells[0].deck = Some(3);
    world.cells[0].transition = true;
    let ship = project(&world, Profile::Naval);
    let tank = project(&world, Profile::Track);
    assert_eq!(ship.node(GROUND).unwrap().reason, Reason::Open);
    assert_eq!(ship.node(DECK).unwrap().reason, Reason::Bridge);
    assert_eq!(tank.node(GROUND).unwrap().reason, Reason::Water);
    assert_eq!(tank.node(GROUND).unwrap().height, -1);
    assert_eq!(
        tank.node(DECK).unwrap(),
        &Node {
            height: 3,
            transition: true,
            ..Default::default()
        }
    );
}

#[test]
fn unknown_unit_or_speed_never_looks_open() {
    let mut world = single(LandType::Clear, zone_class::GROUND);
    let opts = Options {
        unit: Some("missing".into()),
        ..Default::default()
    };
    let grid = world.project(&opts, &|| false).unwrap();
    assert!(grid.incomplete);
    assert_eq!(grid.node(GROUND).unwrap().reason, Reason::Unknown);
    world.cells[0].speeds.known = 0;
    assert_eq!(
        project(&world, Profile::Track).node(GROUND).unwrap().reason,
        Reason::Unknown
    );
    world.cells[0].speeds.known = u8::MAX;
    world.cells[0].speeds.positive = 0;
    assert_eq!(
        project(&world, Profile::Track).node(GROUND).unwrap().reason,
        Reason::Terrain
    );
}

#[test]
fn tube_length_requires_an_exact_valid_chain() {
    assert_eq!(tube_length((2, 2), (4, 3), &[2, 3]), Some(2414));
    assert_eq!(tube_length((2, 2), (4, 3), &[2, 8]), None);
    assert_eq!(tube_length((2, 2), (4, 3), &[2, 2]), None);
    assert_eq!(tube_length((2, 2), (2, 2), &[]), None);
}

#[test]
fn overlapping_objects_keep_the_known_blocker_and_its_id() {
    let mut world = single(LandType::Clear, zone_class::GROUND);
    world.objects.insert(
        GROUND.cell,
        vec![
            (Obstacle::Fixed(Reason::Conditional), "GATE".into()),
            (Obstacle::Fixed(Reason::Wall), "WALL".into()),
            (Obstacle::Tree(2), "TREE".into()),
        ],
    );
    for profile in [Profile::Infantry, Profile::Track] {
        let grid = project(&world, profile);
        assert_eq!(grid.node(GROUND).unwrap().reason, Reason::Wall);
        assert_eq!(grid.sources[&GROUND], "WALL");
    }
}

#[test]
fn a_closed_gate_cannot_make_water_passable_to_a_tank() {
    let mut world = single(LandType::Water, zone_class::WATER);
    world.objects.insert(
        GROUND.cell,
        vec![(Obstacle::Fixed(Reason::Conditional), "GATE".into())],
    );
    let tank = project(&world, Profile::Track);
    assert_eq!(tank.node(GROUND).unwrap().reason, Reason::Water);
    assert!(!tank.sources.contains_key(&GROUND));
    let ship = project(&world, Profile::Naval);
    assert_eq!(ship.node(GROUND).unwrap().reason, Reason::Conditional);
    assert_eq!(ship.sources[&GROUND], "GATE");
}

fn fixture_map() -> MapDocument {
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("objects.map".into(), "fixture".into(), bytes).unwrap();
    MapDocument::new(source.edit_base.unwrap())
}

#[test]
fn invisible_buildings_are_skipped_and_ares_overrides_depend_on_the_switch() {
    let mut doc = fixture_map();
    for (x, id) in [(18, "HIDDEN"), (20, "WALKWAY"), (22, "BARRIER")] {
        doc.add_record("Structures", [x, 20], "Neutral", id)
            .unwrap();
    }
    assert!(doc.commit("buildings"));
    for active in [false, true] {
        let fixture = Fixture::with_startup_archives();
        std::fs::write(fixture.0.join("rulesmd.ini"),
            "[BuildingTypes]\n0=HIDDEN\n1=WALKWAY\n2=BARRIER\n\
             [HIDDEN]\nStrength=100\nInvisibleInGame=yes\n[WALKWAY]\nStrength=100\nIsPassable=yes\n\
             [BARRIER]\nStrength=100\nFirestorm.Wall=yes\n[Clear]\nFoot=100%\nTrack=100%\nWheel=100%\n"
        ).unwrap();
        std::fs::write(
            fixture.0.join("artmd.ini"),
            "[HIDDEN]\nFoundation=1x1\n[WALKWAY]\nFoundation=1x1\n[BARRIER]\nFoundation=1x1\n",
        )
        .unwrap();
        let resources = MapResources {
            ares: if active { AresMode::On } else { AresMode::Off },
            ..Default::default()
        };
        let mut install =
            Install::open_with_resources(&fixture.0, Some(resources), &|| false).unwrap();
        assert_eq!(install.manager.ships_ares(), active);
        let world = prepare(
            &mut install,
            "objects.map",
            "fixture".into(),
            doc.snapshot().bytes().unwrap(),
            &|| false,
        )
        .unwrap();
        for profile in [Profile::Track, Profile::Infantry] {
            let grid = project(&world, profile);
            let reason = |x| {
                grid.node(Endpoint {
                    cell: [x, 20],
                    deck: false,
                })
                .unwrap()
                .reason
            };
            assert_eq!(reason(18), Reason::Open);
            assert_eq!(
                reason(20),
                if active {
                    Reason::Open
                } else {
                    Reason::Building
                }
            );
            assert_eq!(
                reason(22),
                if active {
                    Reason::Conditional
                } else {
                    Reason::Building
                }
            );
        }
    }
}

#[test]
fn missing_high_bridge_assets_leave_unresolved_connections() {
    let fixture = Fixture::new();
    std::fs::write(fixture.0.join("artmd.ini"), "[General]\n").unwrap();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        "[Clear]\nWheel=100%\nTrack=100%\n",
    )
    .unwrap();
    let mut install = fixture.install();
    for (id, incomplete) in [(26, false), (24, true)] {
        let mut doc = fixture_map();
        doc.set(Target::Overlay([20, 20]), Some(Value::Overlay(id, 0)))
            .unwrap();
        assert!(doc.commit("bridge"));
        let grid = build(
            &mut install,
            "objects.map",
            "fixture".into(),
            doc.snapshot().bytes().unwrap(),
            &Options::default(),
            &|| false,
        )
        .unwrap();
        assert_eq!(grid.incomplete, incomplete);
        assert!(
            grid.node(Endpoint {
                cell: [20, 20],
                deck: true
            })
            .is_none()
        );
    }
}
