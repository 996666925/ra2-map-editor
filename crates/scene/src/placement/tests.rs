use super::*;
use ra2_map_assets::{catalog::Catalog, test_support::Fixture};
use ra2_map_document::new_map::NewMapOptions;
use std::{sync::Arc, time::Instant};
use vera20k_core::rules::{art_data::ArtRegistry, ini_parser::IniFile};

fn setup() -> (MapDocument, MapScene) {
    let fixture = Fixture::new();
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let mut scene = crate::map::load_scene_bytes(
        &mut install,
        "place.map",
        "fixture".into(),
        NewMapOptions {
            width: 20,
            height: 20,
            ..Default::default()
        }
        .bytes()
        .unwrap(),
        Instant::now(),
    )
    .unwrap();
    Arc::make_mut(&mut scene.catalog).art = Arc::new(ArtRegistry::from_ini(&IniFile::from_str(
        "[BUILDING]\nFoundation=3x2\n",
    )));
    let doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    (doc, scene)
}
fn building(at: Cell) -> Record {
    Record {
        section: "Structures".into(),
        key: "0".into(),
        value: format!("Neutral,BUILDING,256,{},{},0,None,0,0,1", at[0], at[1]).into_bytes(),
        coordinate_radix: 1000,
        derelict: false,
    }
}
#[test]
fn foundation_checks_interior_occupants_and_explicit_overlap() {
    let (mut doc, scene) = setup();
    doc.add_record("Units", [22, 21], "Neutral", "HTNK")
        .unwrap();
    let r = building([20, 20]);
    assert_eq!(footprint(&scene, &r).unwrap().len(), 6);
    assert!(
        validate(
            &doc,
            &scene,
            std::slice::from_ref(&r),
            &BTreeSet::new(),
            false,
            &BTreeMap::new()
        )
        .is_err()
    );
    assert!(validate(&doc, &scene, &[r], &BTreeSet::new(), true, &BTreeMap::new()).is_ok());
    assert!(
        validate(
            &doc,
            &scene,
            &[building([20, 39])],
            &BTreeSet::new(),
            true,
            &BTreeMap::new()
        )
        .is_err(),
        "overlap override cannot bypass bounds"
    );
}
#[test]
fn infantry_subcells_coexist_but_same_subcell_is_occupied() {
    let (mut doc, scene) = setup();
    let id = doc
        .add_record("Infantry", [20, 20], "Neutral", "E1")
        .unwrap();
    let r = doc.records()[&id].clone();
    let different = r.patched(&[(5, "1".into())]).unwrap();
    assert!(
        validate(
            &doc,
            &scene,
            &[different],
            &BTreeSet::new(),
            false,
            &BTreeMap::new()
        )
        .is_ok()
    );
    assert!(
        validate(
            &doc,
            &scene,
            std::slice::from_ref(&r),
            &BTreeSet::new(),
            false,
            &BTreeMap::new()
        )
        .is_err()
    );
    assert!(
        validate(
            &doc,
            &scene,
            &[r],
            &BTreeSet::from([id]),
            false,
            &BTreeMap::new()
        )
        .is_ok(),
        "moving excludes original occupant"
    );
}
#[test]
fn pasted_terrain_heights_are_checked_instead_of_stale_destination_levels() {
    let (doc, scene) = setup();
    let r = building([20, 20]);
    let ground = BTreeMap::from([(
        [21, 20],
        TerrainValue {
            tile: 0,
            sub: 0,
            level: 1,
            ice: 0,
        },
    )]);
    assert!(
        validate(
            &doc,
            &scene,
            std::slice::from_ref(&r),
            &BTreeSet::new(),
            false,
            &ground
        )
        .is_err()
    );
    assert!(
        validate(
            &doc,
            &scene,
            &[r],
            &BTreeSet::new(),
            false,
            &BTreeMap::new()
        )
        .is_ok()
    );
}
#[test]
fn collision_checks_include_objects_within_the_same_proposed_batch() {
    let (doc, scene) = setup();
    let a = building([20, 20]);
    let b = building([22, 21]);
    assert!(
        validate(
            &doc,
            &scene,
            &[a, b],
            &BTreeSet::new(),
            false,
            &BTreeMap::new()
        )
        .is_err()
    );
}

#[test]
fn overlap_override_cannot_create_duplicate_terrain_coordinate_keys() {
    let (mut doc, scene) = setup();
    let id = doc
        .add_record("Terrain", [20, 20], "Neutral", "TREE01")
        .unwrap();
    let r = doc.records()[&id].clone();
    assert!(validate(&doc, &scene, &[r], &BTreeSet::new(), true, &BTreeMap::new()).is_err());
}

#[test]
fn frozen_occupancy_preserves_bridge_layers_subcells_and_failed_batches() {
    let (mut doc, scene) = setup();
    let infantry = doc
        .add_record("Infantry", [20, 20], "Neutral", "E1")
        .unwrap();
    let original = doc.record(infantry).unwrap().clone();
    let high = original.patched(&[(11, "1".into())]).unwrap();
    let other_subcell = original.patched(&[(5, "1".into())]).unwrap();
    let occupancy = Occupancy::new(&doc, &scene, &BTreeSet::new());
    let check = |records: &[Record], overlap| {
        occupancy.validate(&doc, &scene, records, overlap, &BTreeMap::new())
    };
    assert!(check(std::slice::from_ref(&original), false).is_err());
    assert!(check(std::slice::from_ref(&original), true).is_ok());
    assert!(check(std::slice::from_ref(&other_subcell), false).is_ok());
    assert!(check(std::slice::from_ref(&high), false).is_ok());
    let free = building([23, 20]);
    assert!(check(&[free.clone(), free.clone()], false).is_err());
    assert!(
        check(std::slice::from_ref(&free), false).is_ok(),
        "failed batch cannot leave provisional occupancy"
    );
    assert!(
        Occupancy::new(&doc, &scene, &BTreeSet::from([infantry]))
            .validate(&doc, &scene, &[original], false, &BTreeMap::new())
            .is_ok()
    );
}

fn included_setup() -> (MapDocument, MapScene, Fixture) {
    let fixture = Fixture::new();
    std::fs::write(fixture.0.join("placement-include.ini"),
        b"[Structures]\n77=Neutral,BUILDING,256,20,20,0,None,0,0,1\n[Infantry]\n88=Neutral,E1,256,25,20,1,Guard,0,None,0,-1,0,1,1\n").unwrap();
    let mut bytes = NewMapOptions {
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    bytes.extend_from_slice(b"\n[$Include]\n0=placement-include.ini\n");
    let mut install = fixture.install();
    install.catalog = Catalog::load(&install.manager, &install.theater);
    let mut scene = crate::map::load_scene_bytes(
        &mut install,
        "include-placement.map",
        "fixture".into(),
        bytes,
        Instant::now(),
    )
    .unwrap();
    Arc::make_mut(&mut scene.catalog).art = Arc::new(ArtRegistry::from_ini(&IniFile::from_str(
        "[BUILDING]\nFoundation=3x2\n",
    )));
    assert_eq!(scene.included_records().count(), 2);
    let doc = MapDocument::new(scene.source.edit_base.as_ref().unwrap().clone());
    (doc, scene, fixture)
}

#[test]
fn included_foundations_occupy_every_cell_and_local_ignore_ids_never_hide_them() {
    let (doc, scene, fixture) = included_setup();
    let before = doc.snapshot().bytes().unwrap();
    let source = std::fs::read(fixture.0.join("placement-include.ini")).unwrap();
    let mut proposal = doc.fork();
    let id = proposal
        .add_record("Units", [22, 21], "Neutral", "HTNK")
        .unwrap();
    let record = proposal.record(id).unwrap().clone();
    let ignored = scene.included_record_entries().map(|(id, _)| id).collect();
    let occupancy = Occupancy::new(&doc, &scene, &ignored);
    assert!(
        occupancy
            .validate(
                &doc,
                &scene,
                std::slice::from_ref(&record),
                false,
                &BTreeMap::new()
            )
            .is_err()
    );
    assert!(
        validate(
            &doc,
            &scene,
            std::slice::from_ref(&record),
            &ignored,
            false,
            &BTreeMap::new()
        )
        .is_err()
    );
    assert!(
        validate(&doc, &scene, &[record], &ignored, true, &BTreeMap::new()).is_ok(),
        "explicit overlap retains existing placement semantics"
    );
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(
        std::fs::read(fixture.0.join("placement-include.ini")).unwrap(),
        source
    );
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| r.section == "Structures")
            .count(),
        0
    );
}

#[test]
fn included_infantry_preserves_subcell_and_bridge_layer_rules() {
    let (doc, scene, _fixture) = included_setup();
    let record = scene
        .included_records()
        .find(|r| r.section == "Infantry")
        .unwrap();
    let occupancy = Occupancy::new(&doc, &scene, &BTreeSet::new());
    assert!(
        occupancy
            .validate(
                &doc,
                &scene,
                std::slice::from_ref(record),
                false,
                &BTreeMap::new()
            )
            .is_err()
    );
    let other_subcell = record.patched(&[(5, "2".into())]).unwrap();
    assert!(
        occupancy
            .validate(&doc, &scene, &[other_subcell], false, &BTreeMap::new())
            .is_ok()
    );
    let bridge = record.patched(&[(11, "1".into())]).unwrap();
    assert!(
        occupancy
            .validate(&doc, &scene, &[bridge], false, &BTreeMap::new())
            .is_ok()
    );
}

#[test]
fn shore_protection_includes_foundation_interiors_without_materializing_records() {
    let (doc, scene, fixture) = included_setup();
    let before = doc.snapshot().bytes().unwrap();
    let source = std::fs::read(fixture.0.join("placement-include.ini")).unwrap();
    let at = [22, 21];
    let old = crate::terrain_tools::value(&doc, &scene, at);
    let changed = TerrainValue {
        level: old.level + 1,
        ..old
    };
    let error =
        crate::shore_tools::protect(&doc, &scene, &BTreeMap::from([(at, changed)])).unwrap_err();
    assert!(error.to_string().contains("有对象或建筑占地"), "{error}");
    assert!(crate::shore_tools::protect(&doc, &scene, &BTreeMap::from([(at, old)])).is_ok());
    let free = [24, 21];
    let old = crate::terrain_tools::value(&doc, &scene, free);
    assert!(
        crate::shore_tools::protect(
            &doc,
            &scene,
            &BTreeMap::from([(
                free,
                TerrainValue {
                    level: old.level + 1,
                    ..old
                }
            )])
        )
        .is_ok()
    );
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert_eq!(
        std::fs::read(fixture.0.join("placement-include.ini")).unwrap(),
        source
    );
    assert_eq!(
        doc.record_iter()
            .filter(|(_, r)| matches!(r.section.as_str(), "Structures" | "Infantry"))
            .count(),
        0
    );
}
