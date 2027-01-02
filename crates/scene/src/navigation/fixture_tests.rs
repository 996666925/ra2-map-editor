//! Exercise map serialization, resource lookup, graph construction and search together.
use super::*;
use ra2_map_assets::{assets::Install, catalog::Catalog, test_support::Fixture};
use ra2_map_document::{
    document::{MapDocument, Target, TerrainValue, Value},
    new_map::NewMapOptions,
    source::SourceMap,
};

const fn ground(x: u16, y: u16) -> Endpoint {
    Endpoint {
        cell: [x, y],
        deck: false,
    }
}

const WEST: Endpoint = ground(18, 20);
const EAST: Endpoint = ground(22, 20);
const MID: Endpoint = ground(20, 20);

fn setup() -> (Fixture, Install, MapDocument) {
    let fixture = Fixture::with_water_vehicle();
    std::fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[VehicleTypes]
0=TANK
1=BOAT
2=FERRY
[BuildingTypes]
0=BLOCK
[BLOCK]
Strength=500
[TANK]
Strength=200
Speed=6
SpeedType=Track
MovementZone=Normal
Locomotor={4A582741-9839-11D1-B709-00A024DDAFD1}
[BOAT]
Strength=200
Speed=6
Naval=yes
SpeedType=Float
MovementZone=Water
Locomotor={2BEA74E1-7CCA-11D3-BE14-00104B62A16C}
[FERRY]
Strength=200
Speed=6
SpeedType=Hover
MovementZone=Amphibious
Locomotor={4A582742-9839-11D1-B709-00A024DDAFD1}
[Clear]
Foot=100%
Track=100%
Wheel=100%
Hover=100%
Float=0%
[Water]
Foot=0%
Track=0%
Wheel=0%
Hover=100%
Float=100%
",
    )
    .unwrap();
    std::fs::write(fixture.0.join("artmd.ini"), b"[BLOCK]\nFoundation=2x2\n").unwrap();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let (source, _) = SourceMap::parse("navigation.map".into(), "fixture".into(), bytes).unwrap();
    (
        fixture,
        install,
        MapDocument::new(source.edit_base.unwrap()),
    )
}

fn river(doc: &mut MapDocument, rows: std::ops::RangeInclusive<u16>) {
    for y in rows {
        let cell = [20, y];
        if let Some(old) = doc.terrain(cell) {
            doc.set(
                Target::Terrain(cell),
                Some(Value::Terrain(TerrainValue {
                    tile: 1,
                    sub: 0,
                    ..old
                })),
            )
            .unwrap();
        }
    }
    assert!(doc.commit("river"));
}

fn tracks(install: &mut Install, doc: &MapDocument) -> Grid {
    build(
        install,
        "navigation.map",
        "fixture".into(),
        doc.snapshot().bytes().unwrap(),
        &Options::default(),
        &|| false,
    )
    .unwrap()
}

fn snapshot_world(install: &mut Install, doc: &MapDocument) -> World {
    prepare(
        install,
        "navigation.map",
        "fixture".into(),
        doc.snapshot().bytes().unwrap(),
        &|| false,
    )
    .unwrap()
}

fn route(grid: &Grid, from: Endpoint, to: Endpoint) -> Route {
    Search::compute(grid, from, &|| false)
        .unwrap()
        .route(grid, to)
}

#[test]
#[ignore = "requires stock YR assets in RA2_DIR and downtown.map in RA2_NAV_MAP"]
fn retail_downtown_bridge_distinguishes_tanks_and_ships() {
    let root = std::env::var_os("RA2_DIR").expect("RA2_DIR");
    let map = std::env::var("RA2_NAV_MAP").expect("RA2_NAV_MAP");
    let mut install = Install::open(std::path::Path::new(&root)).unwrap();
    let world = prepare(
        &mut install,
        "downtown.map",
        map.clone(),
        std::fs::read(&map).unwrap(),
        &|| false,
    )
    .unwrap();
    let grid = world.project(&Options::default(), &|| false).unwrap();
    assert!(!grid.incomplete);
    assert_eq!(grid.unit_id.as_deref(), Some("MTNK"));
    let start = ground(87, 12);
    let span = Endpoint {
        cell: [95, 142],
        deck: true,
    };
    let trip = route(&grid, start, span);
    assert_eq!(trip.outcome, Outcome::Reached);
    assert!(
        trip.points
            .windows(2)
            .all(|p| edge(&grid, p[0], p[1]) == Reason::Open)
    );
    assert!(trip.points.windows(2).any(|p| !p[0].deck && p[1].deck));
    let naval = world
        .project(
            &Options {
                profile: Profile::Naval,
                ..Default::default()
            },
            &|| false,
        )
        .unwrap();
    assert_eq!(naval.unit_id.as_deref(), Some("DEST"));
    assert_eq!(naval.node(span).unwrap().reason, Reason::Bridge);
    eprintln!(
        "MTNK: {:?} thousandths of a cell, {} deck cells",
        trip.length,
        grid.iter().filter(|(at, _)| at.deck).count()
    );
}

#[test]
fn unsaved_river_splits_tracks_but_admits_ships_and_hovercraft_until_undo() {
    let (_fixture, mut install, mut doc) = setup();
    let clear = tracks(&mut install, &doc);
    let initial = route(&clear, WEST, EAST);
    assert_eq!(initial.length, Some(4000));

    river(&mut doc, 1..=40);
    let world = snapshot_world(&mut install, &doc);
    let tank = world.project(&Options::default(), &|| false).unwrap();
    assert_eq!(tank.unit_id.as_deref(), Some("TANK"));
    let search = Search::compute(&tank, WEST, &|| false).unwrap();
    assert_eq!(search.status(&tank, MID), Outcome::BlockedGoal);
    assert_eq!(search.status(&tank, EAST), Outcome::Disconnected);
    assert_eq!(search.barrier(&tank, EAST), Some((MID, Reason::Water)));

    let ship = world
        .project(
            &Options {
                profile: Profile::Naval,
                ..Default::default()
            },
            &|| false,
        )
        .unwrap();
    assert_eq!(ship.unit_id.as_deref(), Some("BOAT"));
    assert_eq!(
        route(&ship, ground(20, 17), ground(20, 23)).length,
        Some(6000)
    );
    assert_eq!(route(&ship, MID, EAST).outcome, Outcome::BlockedGoal);

    let hover = world
        .project(
            &Options {
                profile: Profile::Amphibious,
                unit: Some("FERRY".into()),
                ..Default::default()
            },
            &|| false,
        )
        .unwrap();
    assert_eq!(hover.unit_id.as_deref(), Some("FERRY"));
    assert_eq!(route(&hover, WEST, EAST), initial);

    assert!(doc.undo());
    let restored = tracks(&mut install, &doc);
    assert_eq!(route(&restored, WEST, EAST), initial);
}

#[test]
fn only_full_map_can_detour_beyond_local_size() {
    let (_fixture, mut install, mut doc) = setup();
    river(&mut doc, 6..=32);
    let world = snapshot_world(&mut install, &doc);
    let local = world.project(&Options::default(), &|| false).unwrap();
    assert_eq!(route(&local, WEST, EAST).outcome, Outcome::Disconnected);
    let full = world
        .project(
            &Options {
                full_map: true,
                ..Default::default()
            },
            &|| false,
        )
        .unwrap();
    let detour = route(&full, WEST, EAST);
    assert_eq!(detour.outcome, Outcome::Reached);
    assert!(
        detour
            .points
            .iter()
            .any(|p| p.cell[0] == 20 && !(6..=32).contains(&p.cell[1]))
    );
}

#[test]
fn map_specific_speed_override_is_confined_to_its_snapshot() {
    let (_fixture, mut install, mut doc) = setup();
    doc.set_ini("Clear", "Track", Some(b"0%".to_vec())).unwrap();
    assert!(doc.commit("disable tracks"));
    let world = snapshot_world(&mut install, &doc);
    assert!(world.project(&Options::default(), &|| true).is_err());
    let blocked = world.project(&Options::default(), &|| false).unwrap();
    assert_eq!(blocked.node(MID).unwrap().reason, Reason::Terrain);
    assert!(doc.undo());
    let original = tracks(&mut install, &doc);
    assert_eq!(original.node(MID).unwrap().reason, Reason::Open);
    assert_eq!(blocked.node(MID).unwrap().reason, Reason::Terrain);
}

#[test]
fn one_way_tunnel_needs_an_explicit_return_record() {
    let (_fixture, mut install, mut doc) = setup();
    river(&mut doc, 1..=40);
    doc.set_ini("Tubes", "0", Some(b"19,20,2,21,20,2,2,-1".to_vec()))
        .unwrap();
    assert!(doc.commit("eastbound"));
    let one = tracks(&mut install, &doc);
    let trip = route(&one, WEST, EAST);
    assert_eq!(trip.points, [WEST, ground(19, 20), ground(21, 20), EAST]);
    assert_eq!(trip.length, Some(4000));
    assert_eq!(route(&one, EAST, WEST).outcome, Outcome::Disconnected);

    doc.set_ini("Tubes", "1", Some(b"21,20,6,19,20,6,6,-1".to_vec()))
        .unwrap();
    assert!(doc.commit("westbound"));
    let both = tracks(&mut install, &doc);
    assert_eq!(route(&both, EAST, WEST).outcome, Outcome::Reached);
    assert_eq!(route(&both, WEST, EAST), trip);
}

#[test]
fn building_blocks_its_entire_foundation_while_mobile_units_are_ignored() {
    let (_fixture, mut install, mut doc) = setup();
    doc.add_record("Units", [19, 20], "Neutral", "TANK")
        .unwrap();
    doc.add_record("Structures", MID.cell, "Neutral", "BLOCK")
        .unwrap();
    assert!(doc.commit("obstacles"));
    let grid = tracks(&mut install, &doc);
    assert_eq!(grid.node(ground(19, 20)).unwrap().reason, Reason::Open);
    for x in 20..=21 {
        for y in 20..=21 {
            assert_eq!(grid.node(ground(x, y)).unwrap().reason, Reason::Building);
        }
    }
    let detour = route(&grid, WEST, EAST);
    assert!(detour.length.unwrap() > 4000);
    for pair in detour.points.windows(2) {
        assert_eq!(edge(&grid, pair[0], pair[1]), Reason::Open);
    }
}
