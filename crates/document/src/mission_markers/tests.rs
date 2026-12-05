use super::*;
use crate::{document::Baseline, raw_ini::RawIni};

fn parse(bytes: Vec<u8>) -> MapDocument {
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    MapDocument::new(Baseline::parse(bytes.into(), &map).unwrap())
}
fn fixture(metadata: &[u8]) -> MapDocument {
    let mut bytes = crate::test_support::fixture();
    bytes.extend_from_slice(b"\r\n[Triggers]\r\nA=Neutral,<none>,First,0,1,1,1,0\r\nB=Neutral,A,Second,1,0,1,0,1\r\n[Events]\r\nA=1,13,0,5\r\n[Actions]\r\nA=1,11,4,0,0,0,0,0,A\r\n[Tags]\r\nT=2,Tag,A\r\n[EditorTriggerInfo]\r\n");
    bytes.extend_from_slice(metadata);
    parse(bytes)
}
fn saved(doc: &MapDocument) -> Vec<u8> {
    doc.snapshot().bytes().unwrap()
}
fn contains(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|w| w == part)
}

#[test]
fn all_fixed_wae_names_decode_exactly_and_have_distinct_rgb() {
    let expected = [
        "Teal",
        "Green",
        "Dark Green",
        "Lime Green",
        "Yellow",
        "Orange",
        "Red",
        "Blood Red",
        "Pink",
        "Cherry",
        "Purple",
        "Sky Blue",
        "Blue",
        "Brown",
        "Metalic",
    ];
    let mut rgb = BTreeSet::new();
    for (color, name) in MarkerColor::ALL.into_iter().zip(expected) {
        assert_eq!(color.name(), name);
        assert_eq!(MarkerColor::from_name(name.as_bytes()), Some(color));
        assert!(rgb.insert(color.rgb()));
    }
    assert_eq!(MarkerColor::PICKER.len(), 8);
}

#[test]
fn missing_unknown_invalid_and_non_utf8_are_safe_and_read_only() {
    let invalid: &[&[u8]] = &[
        b"",
        b"None",
        b"red",
        b"RED",
        b"#FF0000",
        b"1",
        b"255,0,0",
        b"Metallic",
        b"\xff\xfe",
        b"Red\0",
        b",extra",
    ];
    for raw in invalid {
        let marker = Marker::from_raw(Some(raw.to_vec()));
        assert_eq!(marker.color, None, "{raw:?}");
        assert_eq!(marker.raw.as_deref(), Some(*raw));
    }
    let doc = fixture(b"A=Unknown,\xff,extension\r\nGhost=Red\r\n");
    let before = saved(&doc);
    assert_eq!(read(&doc, "A").color, None);
    assert_eq!(read(&doc, "B").raw, None);
    assert_eq!(read(&doc, "absent").raw, None);
    assert!(colors(&doc).is_empty());
    assert_eq!(saved(&doc), before);
}

#[test]
fn writes_plain_wae_scalar_and_never_changes_game_fields() {
    let mut doc = fixture(b"");
    let game: Vec<_> = ["Triggers", "Events", "Actions", "Tags"]
        .map(|s| (s, doc.ini_entries(s)))
        .into();
    assert!(set_color(&mut doc, "A", Some(MarkerColor::SkyBlue)).unwrap());
    assert_eq!(doc.ini_value(SECTION, "A").unwrap(), b"Sky Blue");
    for (section, expected) in game {
        assert_eq!(doc.ini_entries(section), expected);
    }
    assert!(contains(
        &saved(&doc),
        b"A=Neutral,<none>,First,0,1,1,1,0\r\n"
    ));
}

#[test]
fn batch_set_and_clear_are_single_undo_steps_and_survive_reopen() {
    let mut doc = fixture(b"A=Teal\r\nB=Purple\r\n");
    let original = saved(&doc);
    assert_eq!(
        set_colors(&mut doc, ["B", "A", "A"], Some(MarkerColor::Yellow)).unwrap(),
        2
    );
    assert_eq!(doc.undo_name(), None, "model must not secretly commit");
    assert!(doc.commit("mark batch"));
    let yellow = saved(&doc);
    let reopened = parse(yellow.clone());
    assert_eq!(
        colors(&reopened),
        [
            ("A".into(), MarkerColor::Yellow),
            ("B".into(), MarkerColor::Yellow)
        ]
        .into()
    );
    assert!(doc.undo());
    assert_eq!(saved(&doc), original);
    assert!(doc.redo());
    assert_eq!(saved(&doc), yellow);
    assert_eq!(set_colors(&mut doc, ["A", "B"], None).unwrap(), 2);
    doc.commit("clear batch");
    assert!(colors(&parse(saved(&doc))).is_empty());
    assert!(doc.undo());
    assert_eq!(saved(&doc), yellow);
    assert!(doc.redo());
    assert!(colors(&doc).is_empty());
}

#[test]
fn byte_suffix_and_surrounding_whitespace_survive_set_clear_and_save() {
    let mut doc =
        fixture(b"  A =  Unknown \t,\xff\xfe,,x=42,  \t ; original comment\r\nB=Blue\r\n");
    let original = saved(&doc);
    set_color(&mut doc, "A", Some(MarkerColor::Red)).unwrap();
    let marker = read(&doc, "A");
    assert_eq!(marker.color, Some(MarkerColor::Red));
    assert!(marker.has_opaque_tail);
    assert!(contains(
        &saved(&doc),
        b"  A =  Red \t,\xff\xfe,,x=42,  \t ; original comment\r\n"
    ));
    assert_eq!(read(&parse(saved(&doc)), "A"), marker);
    doc.commit("mark");
    set_color(&mut doc, "A", None).unwrap();
    assert_eq!(color(&doc, "A"), None);
    assert!(contains(
        &saved(&doc),
        b"  A =   \t,\xff\xfe,,x=42,  \t ; original comment\r\n"
    ));
    assert!(read(&parse(saved(&doc)), "A").has_opaque_tail);
    doc.commit("clear");
    assert!(doc.undo());
    assert!(doc.undo());
    assert_eq!(saved(&doc), original);
}

#[test]
fn scalar_clear_retains_comment_and_other_unknown_metadata() {
    let mut doc =
        fixture(b"A=Red ; keep inline\r\nGhost=Future,\xff\r\nB=Blue\r\n; section comment\r\n");
    set_color(&mut doc, "A", None).unwrap();
    let bytes = saved(&doc);
    assert!(contains(&bytes, b"A= ; keep inline\r\n"));
    assert!(contains(&bytes, b"Ghost=Future,\xff\r\n"));
    assert!(contains(&bytes, b"B=Blue\r\n; section comment\r\n"));
    assert_eq!(color(&parse(bytes), "A"), None);
}

#[test]
fn no_op_empty_and_duplicate_selections_do_not_create_history() {
    let mut doc = fixture(b"A=Red,keep\r\n");
    let original = saved(&doc);
    assert_eq!(
        set_colors(&mut doc, ["A", "A"], Some(MarkerColor::Red)).unwrap(),
        0
    );
    assert_eq!(
        set_colors(&mut doc, Vec::<String>::new(), Some(MarkerColor::Red)).unwrap(),
        0
    );
    assert!(!set_color(&mut doc, "B", None).unwrap());
    assert_eq!(doc.ini_value(SECTION, "B"), None);
    assert!(!doc.commit("no-op"));
    assert_eq!(saved(&doc), original);
}

#[test]
fn stale_ids_roll_back_earlier_batch_writes_and_keep_pending_edits() {
    let mut doc = fixture(b"A=Teal\r\n");
    doc.set_ini("Unknown", "Pending", Some(b"keep".to_vec()))
        .unwrap();
    let before = saved(&doc);
    let revision = doc.edit_revision();
    assert!(set_colors(&mut doc, ["A", "Z_MISSING"], Some(MarkerColor::Red)).is_err());
    assert_eq!(saved(&doc), before);
    assert!(doc.edit_revision() > revision);
    assert_eq!(doc.undo_name(), None);
    doc.commit("only pending edit");
    doc.undo();
    assert_eq!(color(&doc, "A"), Some(MarkerColor::Teal));
    assert_eq!(doc.ini_value("Unknown", "Pending"), None);
}

#[test]
fn raw_transaction_failure_is_atomic_and_does_not_destroy_redo() {
    let mut doc = fixture(b"A=Teal\r\nB=Red\r\nB=Purple\r\n");
    doc.set_ini("Unknown", "History", Some(b"old".to_vec()))
        .unwrap();
    doc.commit("history");
    doc.undo();
    doc.set_ini("Unknown", "Pending", Some(b"keep".to_vec()))
        .unwrap();
    let before = saved(&doc);
    let redo = doc.redo_name().map(str::to_owned);
    assert!(set_colors(&mut doc, ["A", "B"], Some(MarkerColor::Yellow)).is_err());
    assert_eq!(saved(&doc), before);
    assert_eq!(doc.redo_name(), redo.as_deref());
    assert_eq!(color(&doc, "A"), Some(MarkerColor::Teal));
}

#[test]
fn invalid_ids_cannot_inject_sections_or_create_metadata() {
    for id in [
        "",
        "Z\nInjected",
        "Z=Injected",
        "Z[Injected]",
        "Z;Comment",
        "\u{4e2d}",
    ] {
        let mut doc = fixture(b"");
        let before = saved(&doc);
        assert!(set_colors(&mut doc, ["A", id], Some(MarkerColor::Green)).is_err());
        assert_eq!(saved(&doc), before);
        assert!(!doc.commit("must be empty"));
    }
}

#[test]
fn changing_a_different_trigger_keeps_unrecognized_row_exactly() {
    let mut doc = fixture(b" A = Future,\xff,more   ; retain\r\nB=Blue\r\n");
    set_color(&mut doc, "B", Some(MarkerColor::Orange)).unwrap();
    assert!(contains(
        &saved(&doc),
        b" A = Future,\xff,more   ; retain\r\n"
    ));
    assert_eq!(colors(&doc), [("B".into(), MarkerColor::Orange)].into());
}

#[test]
fn all_opaque_byte_values_remain_verbatim_in_the_splice() {
    let tail: Vec<_> = std::iter::once(b',').chain(0..=255).collect();
    let mut raw = b" Unknown \t".to_vec();
    raw.extend_from_slice(&tail);
    for color in MarkerColor::ALL {
        let marked = patched(&raw, Some(color));
        assert_eq!(&marked[1 + color.name().len() + 2..], tail);
        assert_eq!(patched(&marked, Some(color)), marked);
        let cleared = patched(&marked, None);
        assert_eq!(cleared, [b"  \t".as_slice(), &tail].concat());
        assert_eq!(patched(&cleared, None), cleared);
    }
}

#[test]
fn saved_scalar_decodes_using_exact_wae_whole_value_contract() {
    for marker in MarkerColor::ALL {
        let mut doc = fixture(b"");
        set_color(&mut doc, "A", Some(marker)).unwrap();
        let raw = RawIni::parse(saved(&doc).into()).unwrap();
        let (line, _) = raw
            .entries(SECTION)
            .find(|(_, row)| row.key.as_deref() == Some("A"))
            .unwrap();
        assert_eq!(MarkerColor::from_name(raw.value(line)), Some(marker));
    }
    // WAE uses the whole value: extended tails are NOT compatible WAE scalars.
    assert_eq!(MarkerColor::from_name(b"Red,foreign"), None);
    assert_eq!(
        Marker::from_raw(Some(b"Red,foreign".to_vec())).color,
        Some(MarkerColor::Red)
    );
}

#[test]
fn raw_value_limit_failure_keeps_oversized_foreign_metadata_and_prior_batch_rows() {
    let mut metadata = b"A=Red\r\nB=Red,".to_vec();
    metadata.extend(std::iter::repeat_n(b'x', 476));
    metadata.extend_from_slice(b"\r\n");
    let mut doc = fixture(&metadata);
    let before = saved(&doc);
    assert!(set_colors(&mut doc, ["A", "B"], Some(MarkerColor::Yellow)).is_err());
    assert_eq!(saved(&doc), before);
    assert!(!doc.commit("must not truncate metadata"));
}

#[test]
fn ares_duplicate_clear_cannot_delete_opaque_shadow_metadata() {
    let bytes = saved(&fixture(b"A=Red,\xff,keep\r\nA=Blue\r\nB=Yellow\r\n"));
    let map = vera20k_core::map::map_file::load_from_bytes(bytes.clone()).unwrap();
    let mut doc = MapDocument::new(Baseline::parse_with_ares(bytes.into(), &map, true).unwrap());
    let before = saved(&doc);
    assert!(set_colors(&mut doc, ["B", "A"], None).is_err());
    assert_eq!(saved(&doc), before);
    assert!(!doc.commit("never delete shadow bytes"));
}
