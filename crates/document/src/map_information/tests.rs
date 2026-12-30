use super::*;
use crate::{document::Baseline, new_map::NewMapOptions};
use vera20k_core::{
    map::{basic, map_file},
    sim::game_options::GameOptions,
};

fn document() -> MapDocument {
    let mut bytes = NewMapOptions::default().bytes().unwrap();
    bytes.extend_from_slice(
        b"\r\n[SpecialFlags]\r\nInert=custom\r\n[ModData]\r\nOpaque=\x81\xfe ; keep\r\n",
    );
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
}

#[test]
fn bundled_ice_is_an_undoable_snow_map_option() {
    let mut wrong_theater = document();
    let mut draft = Draft::read(&wrong_theater);
    let field = ("Map", "VeraIce");
    draft.values.insert(field, "yes".into());
    assert!(draft.apply(&mut wrong_theater).is_err());

    let bytes = NewMapOptions {
        theater: "SNOW".into(),
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let make_doc = |bytes: Vec<u8>| {
        let map = map_file::load_from_bytes(bytes.clone()).unwrap();
        MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
    };
    let legacy = String::from_utf8(bytes.clone())
        .unwrap()
        .replace("NewINIFormat=4", "NewINIFormat=3");
    assert!(draft.apply(&mut make_doc(legacy.into_bytes())).is_err());
    let mut doc = make_doc(bytes.clone());
    let mut draft = Draft::read(&doc);
    draft.values.insert(field, "yes".into());
    draft
        .values
        .insert(("General", "VeraIceRisk"), "yes".into());
    draft
        .values
        .insert(("AudioVisual", "IceGrowthRate"), "2.0825".into());
    draft
        .values
        .insert(("AudioVisual", "IceSolidifyFrameTime"), "832".into());
    draft
        .values
        .insert(("General", "IceCrackingWeight"), "2".into());
    draft
        .values
        .insert(("General", "IceBreakingWeight"), "6".into());
    let thin = ("AudioVisual", "VeraThinIceFrames");
    draft.values.insert(thin, "-1".into());
    assert!(draft.validate(&Draft::read(&doc)).is_err());
    draft.values.insert(thin, "90".into());
    draft.apply(&mut doc).unwrap();
    assert!(doc.commit("enable ice"));
    let enabled = doc.snapshot().bytes().unwrap();
    let loaded = map_file::load_from_bytes(enabled.clone()).unwrap();
    assert!(vera20k_core::map::theater::map_requests_bundled_ice(
        &loaded.header.theater,
        &loaded.ini
    ));
    assert_eq!(Draft::read(&make_doc(enabled.clone())), draft);
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), enabled);

    let mut clear = Draft::read(&doc);
    clear.values.insert(field, String::new());
    clear.apply(&mut doc).unwrap();
    assert!(doc.commit("clear ice option"));
    let cleared = make_doc(doc.snapshot().bytes().unwrap());
    assert!(cleared.ini_value("Map", "VeraIce").is_none());
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), enabled);
}

#[test]
fn bundled_ice_cannot_be_disabled_until_every_referencing_tile_is_replaced() {
    use crate::document::{Target, TerrainValue, Value};

    let stock = NewMapOptions {
        theater: "SNOW".into(),
        width: 20,
        height: 20,
        ..Default::default()
    }
    .bytes()
    .unwrap();
    let open = |bytes: Vec<u8>| {
        let map = map_file::load_from_bytes(bytes.clone()).unwrap();
        MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
    };
    let mut doc = open(stock);
    doc.set_ini("Map", "VeraIce", Some(b"yes".to_vec()))
        .unwrap();
    for (at, tile) in [([20, 20], 4096), ([20, 21], 4287), ([21, 20], 4335)] {
        let ice = TerrainValue {
            tile,
            ..doc.terrain(at).unwrap()
        };
        doc.set(Target::Terrain(at), Some(Value::Terrain(ice)))
            .unwrap();
    }
    assert!(doc.set_ini("Map", "VeraIce", None).is_err());

    let mut doc = open(doc.snapshot().bytes().unwrap());
    let before = doc.snapshot().bytes().unwrap();
    for disabled in ["no", ""] {
        let mut draft = Draft::read(&doc);
        draft.values.insert(("Map", "VeraIce"), disabled.into());
        assert!(draft.apply(&mut doc).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    let replace = |doc: &mut MapDocument, at| {
        let stock = TerrainValue {
            tile: 0,
            ..doc.terrain(at).unwrap()
        };
        doc.set(Target::Terrain(at), Some(Value::Terrain(stock)))
            .unwrap();
    };
    replace(&mut doc, [20, 20]);
    replace(&mut doc, [20, 21]);
    assert!(doc.set_ini("Map", "VeraIce", None).is_err()); // IceShore also needs the pack.
    replace(&mut doc, [21, 20]);
    assert!(doc.commit("replace last ice references"));
    doc.set_ini("Map", "VeraIce", None).unwrap();
    assert!(doc.commit("disable ice"));
    assert!(
        open(doc.snapshot().bytes().unwrap())
            .ini_value("Map", "VeraIce")
            .is_none()
    );
    doc.undo();
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    assert!(doc.set_ini("Map", "VeraIce", Some(b"no".to_vec())).is_err());
}

#[test]
fn map_information_roundtrips_through_engine_readers_and_history() {
    let mut doc = document();
    let before = doc.snapshot().bytes().unwrap();
    let opaque = doc.ini_value("ModData", "Opaque");
    let mut draft = Draft::read(&doc);
    draft.apply(&mut doc).unwrap();
    assert_eq!(
        doc.snapshot().bytes().unwrap(),
        before,
        "opening writes no defaults"
    );
    for (section, key, value) in [
        ("Basic", "Briefing", "守住基地\n等待增援"),
        ("Basic", "FreeRadar", "yes"),
        ("Basic", "TiberiumGrowthEnabled", "no"),
        ("Basic", "HomeCell", "699"),
        ("Basic", "CarryOverMoney", "50%"),
        ("Basic", "CarryOverCap", "-1"),
        ("Basic", "NextScenario", "NEXT.MAP"),
        ("Basic", "Intro", "INTRO"),
        ("Basic", "GameMode", "standard,teamgame"),
        ("Basic", "MinPlayers", "2"),
        ("SpecialFlags", "MCVDeploy", "yes"),
        ("SpecialFlags", "TiberiumSpreads", "no"),
        ("MultiplayerDialogSettings", "Money", "12000"),
        ("MultiplayerDialogSettings", "Bases", "no"),
        ("MultiplayerDialogSettings", "SuperWeaponsAllowed", "no"),
        ("MultiplayerDialogSettings", "GameSpeed", "8"),
    ] {
        draft.values.insert((section, key), value.into());
    }
    draft.apply(&mut doc).unwrap();
    doc.commit("map information");
    let bytes = doc.snapshot().bytes().unwrap();
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    assert_eq!(map.basic.free_radar, Some(true));
    assert_eq!(map.basic.tiberium_growth_enabled, Some(false));
    assert_eq!(map.basic.home_cell, Some(699));
    assert_eq!(
        f64::from_bits(map.basic.carry_over_money.unwrap().bits()),
        0.5
    );
    assert_eq!(map.basic.carry_over_cap, Some(-1));
    assert_eq!(map.basic.next_scenario.as_deref(), Some("NEXT.MAP"));
    assert_eq!(map.basic.intro.as_deref(), Some("INTRO"));
    assert_eq!(map.special_flags.mcv_deploy, Some(true));
    assert_eq!(map.special_flags.tiberium_spreads, Some(false));
    assert_eq!(
        basic::briefing_text(&bytes).as_deref(),
        Some("守住基地\n等待增援")
    );
    let options = GameOptions::from_multiplayer_dialog_settings(&map.ini);
    assert_eq!(options.starting_credits, 12000);
    assert!(!options.bases);
    assert!(!options.super_weapons);
    assert_eq!(options.game_speed, 8);
    let record = vera20k_core::map::skirmish_scenarios::SkirmishScenarioRecord::concrete_from_ini(
        0,
        vera20k_core::map::skirmish_scenarios::SkirmishScenarioSource::Synthetic,
        "test.map",
        &map.ini,
    );
    assert_eq!(record.game_modes, ["standard", "teamgame"]);
    assert_eq!(record.min_players, Some(2));
    let reopened = MapDocument::new(Baseline::parse(bytes.clone().into(), &map).unwrap());
    assert_eq!(Draft::read(&reopened), draft);
    assert_eq!(reopened.ini_value("ModData", "Opaque"), opaque);
    assert_eq!(doc.ini_text("SpecialFlags", "Inert"), "custom");
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), before);
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
}

#[test]
fn map_information_defaults_remove_overrides_and_invalid_edits_are_atomic() {
    let mut doc = document();
    doc.set_ini("Basic", "FreeRadar", Some(b"yes".to_vec()))
        .unwrap();
    doc.set_ini("MultiplayerDialogSettings", "Bases", Some(b"no".to_vec()))
        .unwrap();
    doc.commit("radar");
    let original = Draft::read(&doc);
    let before = doc.snapshot().bytes().unwrap();
    for (key, value) in [
        ("CarryOverMoney", "NaN"),
        ("NextScenario", "ok\n[Basic]"),
        ("HomeCell", "-1"),
        ("MinPlayers", "30"),
    ] {
        let mut draft = original.clone();
        draft.values.insert(("Basic", "FillSilos"), "yes".into());
        draft.values.insert(("Basic", key), value.into());
        assert!(draft.apply(&mut doc).is_err());
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
    let mut draft = original;
    draft.values.insert(("Basic", "FreeRadar"), String::new());
    draft
        .values
        .insert(("MultiplayerDialogSettings", "Bases"), String::new());
    draft.apply(&mut doc).unwrap();
    let map = map_file::load_from_bytes(doc.snapshot().bytes().unwrap()).unwrap();
    assert_eq!(map.basic.free_radar, None, "default removes the override");
    assert!(
        !map.ini
            .section_or_empty("MultiplayerDialogSettings")
            .is_present("Bases")
    );
    assert!(GameOptions::from_multiplayer_dialog_settings(&map.ini).bases);
}

#[test]
fn dropship_settings_roundtrip_through_engine_without_synthetic_definitions() {
    use vera20k_core::rules::{
        phobos_dropship_loadout::DropshipLoadoutRules,
        ruleset::general::{DropshipDeliveryMode, GeneralRules},
    };
    let mut doc = document();
    let original = doc.snapshot().bytes().unwrap();
    let mut draft = Draft::read(&doc);
    for (section, key, value) in [
        ("Basic", "StartingDropships", "2"),
        ("Basic", "AllowableUnits", "E1, MTNK, E2"),
        ("Basic", "AllowableUnitMaximums", "0, -1"),
        ("General", "DropshipDelivery", "Trigger"),
        ("General", "DropshipCountdown", "45"),
        ("General", "DropshipStartCountdown", "0"),
        ("Basic", "DropshipLoadout.Money", "6000"),
        ("General", "DropshipMoney", "4000"),
        ("General", "DropshipCostMultiplier", "1.25"),
        ("General", "Dropship1FixedUnits", "E1,E1"),
        ("General", "Dropship2InitialUnits", "MTNK"),
        ("General", "DropshipAddUnusedMoney", "yes"),
        ("General", "SpySatPasses", "yes"),
    ] {
        draft.values.insert((section, key), value.into());
    }
    draft.apply(&mut doc).unwrap();
    assert!(doc.commit("loadout"));
    let bytes = doc.snapshot().bytes().unwrap();
    let map = map_file::load_from_bytes(bytes.clone()).unwrap();
    assert_eq!(map.basic.starting_dropships, Some(2));
    assert_eq!(map.basic.allowable_units.unwrap(), ["E1", "MTNK", "E2"]);
    assert_eq!(map.basic.allowable_unit_maximums.unwrap(), [0, -1]);
    let general = GeneralRules::from_ini(&map.ini);
    assert_eq!(general.dropship_delivery, DropshipDeliveryMode::Trigger);
    assert_eq!(general.dropship_countdown, 45);
    assert_eq!(general.dropship_start_countdown, 0);
    assert!(general.spy_sat_passes);
    let rules = DropshipLoadoutRules::from_ini(&map.ini);
    let setup = rules.scenario(false);
    assert_eq!(setup.budget(), Some(4000));
    assert_eq!(rules.scenario(true).budget(), Some(4000));
    assert_eq!(doc.ini_text("Basic", "DropshipLoadout.Money"), "6000");
    assert_eq!(setup.cost_multiplier(), 1.25);
    assert!(setup.add_unused_money_to_player());
    let preset = rules.preset("Americans").unwrap();
    assert_eq!(preset.fixed[0].as_ref().unwrap(), &["E1", "E1"]);
    assert_eq!(preset.initial[1].as_ref().unwrap(), &["MTNK"]);
    assert!(map.ini.section("VERADROP").is_none());
    doc.undo();
    assert_eq!(doc.snapshot().bytes().unwrap(), original);
    doc.redo();
    assert_eq!(doc.snapshot().bytes().unwrap(), bytes);
}

#[test]
fn loadout_validation_rejects_truncation_and_preserves_unedited_legacy_values() {
    let mut doc = document();
    doc.set_ini(
        "General",
        "DropshipDelivery",
        Some(b"Chronosphere".to_vec()),
    )
    .unwrap();
    let mut original = Draft::read(&doc);
    original
        .values
        .insert(("Basic", "StartingDropships"), "1".into());
    original.apply(&mut doc).unwrap();
    assert_eq!(doc.ini_text("General", "DropshipDelivery"), "Chronosphere");
    let before = doc.snapshot().bytes().unwrap();
    for (section, key, value) in [
        ("Basic", "StartingDropships", "4"),
        ("Basic", "AllowableUnits", "E1,,MTNK"),
        ("Basic", "AllowableUnits", &"X".repeat(511)),
        ("Basic", "AllowableUnitMaximums", "-2,0"),
        ("General", "DropshipCountdown", "4"),
        ("General", "DropshipStartCountdown", "11"),
        ("General", "DropshipDelivery", "Helicopter"),
        ("General", "DropshipCostMultiplier", "NaN"),
    ] {
        let mut draft = original.clone();
        draft
            .values
            .insert(("General", "SpySatPasses"), "yes".into());
        draft.values.insert((section, key), value.into());
        assert!(draft.apply(&mut doc).is_err(), "{key}");
        assert_eq!(doc.snapshot().bytes().unwrap(), before);
    }
}
