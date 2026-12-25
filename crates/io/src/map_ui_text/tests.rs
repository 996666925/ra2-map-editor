use super::*;

fn csf(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut bytes = b" FSC".to_vec();
    for word in [3, entries.len() as u32, entries.len() as u32, 0, 9] {
        bytes.extend(word.to_le_bytes());
    }
    for (label, text) in entries {
        bytes.extend_from_slice(b" LBL");
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(label.len() as u32).to_le_bytes());
        bytes.extend_from_slice(label.as_bytes());
        bytes.extend_from_slice(b" RTS");
        let utf16: Vec<_> = text.encode_utf16().collect();
        bytes.extend_from_slice(&(utf16.len() as u32).to_le_bytes());
        bytes.extend(utf16.into_iter().flat_map(|unit| (!unit).to_le_bytes()));
    }
    bytes
}

#[test]
fn default_art_is_case_insensitive_and_never_overwrites_conflicting_resources() {
    use vera20k_core::rules::ini_parser::IniFile;
    let fixture = ra2_map_assets::test_support::Fixture::new();
    let ini = IniFile::from_bytes(b"[veraui.Photo]\nType=Image\naRt=RA2UI_DEFAULT.PCX\n").unwrap();
    assert!(uses_default_art(&ini));
    let other = IniFile::from_bytes(b"[Other]\nArt=ra2ui_default.pcx\n").unwrap();
    assert!(!uses_default_art(&other));
    let mut payload = BTreeMap::from([(DEFAULT_ART.to_owned(), b"custom".to_vec())]);
    let install = fixture.install();
    assert!(include_default_art(&mut payload, &install.manager).is_err());
    assert_eq!(payload[DEFAULT_ART], b"custom");
    std::fs::write(fixture.0.join(DEFAULT_ART), b"collision").unwrap();
    let mut files = BTreeMap::new();
    assert!(include_default_art(&mut files, &fixture.install().manager).is_err());
    assert!(files.is_empty());
}

#[test]
fn compiles_utf8_labels_to_stable_ascii_and_keeps_other_map_bytes() {
    let authored = concat!(
        "; authored\r\n",
        "[VeraUI]\r\nParts=Chinese,Copy,English\r\n",
        "[VeraUI.Chinese]\r\nType=Text\r\nLabel=选择单位\r\n",
        "[VeraUI.Copy]\r\nType=Button\r\nLabel=选择单位\r\n",
        "[VeraUI.English]\r\nType=Button\r\nLabel=Ready\r\n",
        "[Other]\r\nText=保留的地图文本\r\n",
    )
    .as_bytes();
    let first = compile(authored).unwrap();
    let second = compile(authored).unwrap();
    assert_eq!(first.bytes, second.bytes);
    assert_eq!(first.strings.len(), 1);
    assert!(first.strings.keys().next().unwrap().is_ascii());
    let label = first.strings.keys().next().unwrap();
    assert!(label.starts_with("RA2UI_"));
    assert!(label.len() <= 31);
    assert_eq!(first.strings.values().next().unwrap(), "选择单位");
    assert_eq!(
        first
            .bytes
            .windows(first.strings.keys().next().unwrap().len())
            .filter(|value| *value == first.strings.keys().next().unwrap().as_bytes())
            .count(),
        2
    );
    assert!(first.bytes.windows(7).any(|value| value == b"Ready\r\n"));
    assert!(
        first
            .bytes
            .windows("保留的地图文本".len())
            .any(|value| value == "保留的地图文本".as_bytes())
    );
    assert!(
        !first
            .bytes
            .windows("选择单位".len())
            .any(|value| value == "选择单位".as_bytes())
    );
    let compiled_ini = RawIni::parse(first.bytes.clone().into()).unwrap();
    let line = compiled_ini
        .entries("VeraUI.Chinese")
        .find(|(_, line)| line.key.as_deref() == Some("Label"))
        .unwrap();
    assert_eq!(
        compiled_ini.value(line.0),
        first.strings.keys().next().unwrap().as_bytes()
    );
}

#[test]
fn merges_unicode_into_csf_readable_by_the_game_and_preserves_stock_entries() {
    let compiled = compile(b"[VeraUI]\nParts=Caption\n[VeraUI.Caption]\nType=Text\nLabel=\xe6\x88\x98\xe5\xbd\xb9\xe5\xbc\x80\xe5\xa7\x8b\n").unwrap();
    let stock = csf(&[("GUI:OK", "OK")]);
    let merged = compiled.merge_csf(&stock).unwrap();
    let loaded = CsfFile::from_bytes(&merged).unwrap();
    assert_eq!(loaded.get("GUI:OK"), Some("OK"));
    let (label, text) = compiled.strings.iter().next().unwrap();
    assert_eq!(loaded.get(label), Some(text.as_str()));
    assert!(merged.starts_with(b" FSC"));
    assert!(
        !merged
            .windows("战役开始".len())
            .any(|window| window == "战役开始".as_bytes())
    );
}

#[test]
fn csf_merge_is_idempotent_and_refuses_a_conflicting_generated_label() {
    let compiled =
        compile("[VeraUI]\nParts=Caption\n[VeraUI.Caption]\nType=Text\nLabel=中文\n".as_bytes())
            .unwrap();
    let (label, text) = compiled.strings.iter().next().unwrap();
    let merged = compiled.merge_csf(&csf(&[("GUI:OK", "OK")])).unwrap();
    assert_eq!(compiled.merge_csf(&merged).unwrap(), merged);
    let conflict = csf(&[(label, "Different"), ("GUI:OK", "OK")]);
    assert!(compiled.merge_csf(&conflict).is_err());
    assert_eq!(
        CsfFile::from_bytes(&merged).unwrap().get(label),
        Some(text.as_str())
    );
}

#[test]
fn recognizes_existing_raw_text_and_uses_launcher_supported_csf_name() {
    let compiled = compile(
        "[VeraUI]\nParts=Caption\n[VeraUI.Caption]\nType=Text\nLabel=中文  菜单\n".as_bytes(),
    )
    .unwrap();
    let (label, text) = compiled.strings.iter().next().unwrap();
    let already_compiled = csf(&[(label, text), ("GUI:OK", "OK")]);
    assert_eq!(
        compiled.merge_csf(&already_compiled).unwrap(),
        already_compiled
    );
    assert_eq!(package_csf_name("ra2.csf"), "ra2md.csf");
    assert_eq!(package_csf_name("ra2md.csf"), "ra2md.csf");
    assert_eq!(source_csf_name("ra2.csf", true), "ra2md.csf");
    assert_eq!(source_csf_name("ra2.csf", false), "ra2.csf");
    assert_eq!(source_csf_name("ra2md.csf", true), "ra2md.csf");
}
