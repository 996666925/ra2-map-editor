use super::{BuildingAppearanceSelection, authored_building_hp};
use crate::{catalog::Catalog, mission_resources::scenario_registries, test_support::Fixture};
use std::fs;
use vera20k_core::rules::{ini_parser::IniFile, ini_value::crt_atoi};

fn fixture() -> Fixture {
    let fixture = Fixture::with_startup_archives();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[AudioVisual]\nConditionYellow=50%\nConditionRed=25%\n\
          [BuildingTypes]\n0=PLANT\n1=GATEA\n2=GATEB\n3=BUNKER\n4=CIVBUNKER\n5=FENCE\n\
          [VehicleTypes]\n0=TANK\n\
          [PLANT]\nStrength=101\n\
          [GATEA]\nImage=GATEART\nStrength=256\nGate=yes\n\
          [GATEB]\nImage=GATEBAD\nStrength=256\nGate=yes\n\
          [BUNKER]\nStrength=256\nCanBeOccupied=yes\nTechLevel=1\n\
          [CIVBUNKER]\nStrength=256\nCanBeOccupied=yes\nTechLevel=-1\n\
          [FENCE]\nStrength=256\nLaserFence=yes\n\
          [TANK]\nStrength=256\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[GATEART]\nGateStages=4\n[GATEBAD]\nGateStages=-2\n",
    )
    .unwrap();
    fixture
}

#[test]
fn yard_pad_requires_enabled_rules_and_default_depth_on_a_four_by_four_yard() {
    let fixture = fixture();
    fs::write(
        fixture.0.join("rulesmd.ini"),
        b"[BuildingTypes]\n0=YARD\n1=OTHER\n2=SMALL\n3=MOVED\n4=DEPTH\n\
          [YARD]\nConstructionYard=yes\n[OTHER]\nStrength=100\n\
          [SMALL]\nConstructionYard=yes\n[MOVED]\nConstructionYard=yes\n\
          [DEPTH]\nConstructionYard=yes\n",
    )
    .unwrap();
    fs::write(
        fixture.0.join("artmd.ini"),
        b"[YARD]\nFoundation=4x4\n[OTHER]\nFoundation=4x4\n[SMALL]\nFoundation=3x3\n\
          [MOVED]\nFoundation=4x4\nZShapePointMove=30,15\n\
          [DEPTH]\nFoundation=4x4\nNormalZAdjust=-10\n",
    )
    .unwrap();
    let install = fixture.install();
    for (setting, enabled) in [("no", false), ("yes", true)] {
        let map = IniFile::from_str(&format!("[General]\nFixOriginalBugs={setting}\n"));
        let projected = scenario_registries(&install.manager, &map, false, None).unwrap();
        let buildings = projected.building_appearances;
        assert_eq!(buildings["YARD"].fix_yard_pad, enabled);
        for id in ["OTHER", "SMALL", "MOVED", "DEPTH"] {
            assert!(!buildings[id].fix_yard_pad, "{id}");
        }
    }
}

#[test]
fn authored_building_health_keeps_sign_and_snaps_near_full() {
    for (authored, strength, expected) in [
        (-129, 101, -50),
        (0, 101, 0),
        (129, 101, 50),
        (130, 101, 51),
        (253, 256, 253),
        (254, 256, 256),
        (257, 256, 256),
        (i32::MAX, 256, 256),
        (0, 1, 1),
    ] {
        assert_eq!(authored_building_hp(authored, strength), expected);
    }
}

#[test]
fn catalog_building_selects_damage_from_truncated_hp() {
    let fixture = fixture();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let plant = catalog.building_appearance("pLaNt").unwrap();
    assert_eq!(plant.strength(), 101);
    assert!(!plant.can_be_occupied());
    assert!(catalog.building_appearance("TANK").is_none());
    assert!(catalog.building_appearance("MISSING").is_none());

    assert_eq!(
        plant.select(crt_atoi("  +129 native suffix")),
        BuildingAppearanceSelection {
            current_hp: 50,
            body_frame: 1,
            damaged: true,
        },
    );
    assert_eq!(
        plant.select(130),
        BuildingAppearanceSelection {
            current_hp: 51,
            body_frame: 0,
            damaged: false,
        },
    );
}

#[test]
fn closed_gate_uses_signed_art_stages_and_laser_fence_keeps_body_zero() {
    let fixture = fixture();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let gate = catalog.building_appearance("GATEA").unwrap();
    assert_eq!(gate.select(129).body_frame, 0);
    assert_eq!(
        gate.select(128),
        BuildingAppearanceSelection {
            current_hp: 128,
            body_frame: 5,
            damaged: true,
        },
    );
    let invalid_gate = catalog.building_appearance("GATEB").unwrap();
    assert_eq!(invalid_gate.select(128).body_frame, -1);
    let fence = catalog.building_appearance("FENCE").unwrap();
    assert_eq!(fence.select(128).body_frame, 0);
    assert!(fence.select(128).damaged);
}

#[test]
fn empty_occupiable_body_uses_tech_level_and_red_independently_of_slots() {
    let fixture = fixture();
    let install = fixture.install();
    let catalog = Catalog::load(&install.manager, &install.theater);
    let bunker = catalog.building_appearance("BUNKER").unwrap();
    let civilian = catalog.building_appearance("CIVBUNKER").unwrap();
    assert!(bunker.can_be_occupied() && civilian.can_be_occupied());
    assert_eq!(bunker.select(128).body_frame, 1);
    assert_eq!(bunker.select(129).body_frame, 0);
    assert_eq!(civilian.select(65).body_frame, 0);
    assert!(civilian.select(65).damaged);
    assert_eq!(civilian.select(64).body_frame, 1);
}

#[test]
fn scenario_projection_uses_effective_health_rules_and_keeps_installation_snapshot() {
    let fixture = fixture();
    let install = fixture.install();
    let base = Catalog::load(&install.manager, &install.theater);
    assert!(
        base.building_appearance("PLANT")
            .unwrap()
            .select(100)
            .damaged
    );
    let civilian = base.building_appearance("CIVBUNKER").unwrap();
    assert_eq!(civilian.select(80).body_frame, 0);

    // This override has no type sections. It still reaches the production Rules owner.
    let audio_only =
        IniFile::from_str("[AudioVisual]\nConditionYellow=37.5%\nConditionRed=37.5%\n");
    let projected = scenario_registries(&install.manager, &audio_only, false, None).unwrap();
    let plant = &projected.building_appearances["PLANT"];
    assert_eq!(plant.strength(), 101);
    assert!(!plant.select(100).damaged);
    assert_eq!(
        projected.building_appearances["CIVBUNKER"]
            .select(80)
            .body_frame,
        1,
    );

    let type_override = IniFile::from_str("[PLANT]\nStrength=256\n[CIVBUNKER]\nTechLevel=1\n");
    let projected = scenario_registries(&install.manager, &type_override, false, None).unwrap();
    assert_eq!(
        projected.building_appearances["PLANT"].select(128),
        BuildingAppearanceSelection {
            current_hp: 128,
            body_frame: 1,
            damaged: true,
        },
    );
    assert_eq!(
        projected.building_appearances["CIVBUNKER"]
            .select(80)
            .body_frame,
        1,
    );
    assert_eq!(base.building_appearance("PLANT").unwrap().strength(), 101);
    assert_eq!(civilian.select(80).body_frame, 0);
}
