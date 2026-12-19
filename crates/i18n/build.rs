//! Generate Rust call signatures from rust-i18n's merged catalogs.
use regex::Regex;
use std::{collections::BTreeMap, env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=locales");
    let locales = rust_i18n::try_load_locales("locales", |_| false, true).expect("read locales");
    let reference = &locales["zh-CN"];
    assert!(!reference.is_empty(), "empty reference catalog");
    let marker = Regex::new(r"%\{(\w+)\}").unwrap();
    let slots = |value: &str| {
        let mut names: Vec<_> = marker
            .captures_iter(value)
            .map(|c| c[1].to_owned())
            .collect();
        names.sort();
        names
    };
    for (language, catalog) in &locales {
        assert!(
            catalog.keys().eq(reference.keys()),
            "{language}: message IDs differ from zh-CN"
        );
        for (id, value) in catalog {
            assert!(!value.trim().is_empty(), "{language}: empty {id}");
            assert_eq!(
                slots(value),
                slots(&reference[id]),
                "{language}: invalid parameters in {id}"
            );
        }
    }
    let mut code = String::new();
    let mut domain = "";
    // Only legacy labels need a reverse lookup. Two IDs may have the same
    // Chinese wording and different translations. In that case, require tr!
    // at the call site instead of guessing which ID a source string denotes.
    let mut labels = BTreeMap::new();
    for (id, value) in reference {
        if !marker.is_match(value) {
            labels
                .entry(value)
                .and_modify(|label| *label = None)
                .or_insert(Some(id));
        }
    }
    for (id, value) in reference {
        let (group, name) = id.split_once('.').expect("expected domain.key");
        if domain != group {
            if !domain.is_empty() {
                code.push_str("}\n");
            }
            writeln!(code, "pub mod {group} {{").unwrap();
            domain = group;
        }
        let mut params = slots(value);
        params.dedup();
        // Zero-sized structs give ordinary Rust errors for missing, misspelled
        // and duplicate arguments. Callers can supply them in any order.
        writeln!(code, "pub struct {name} {{").unwrap();
        for param in &params {
            writeln!(code, "pub {param}: (),").unwrap();
        }
        writeln!(code, "}} impl {name} {{ pub const ID: &str = {id:?};").unwrap();
        if matches!(labels.get(value), Some(Some(_))) {
            writeln!(code, "pub const SOURCE: &str = {value:?};").unwrap();
        }
        code.push_str("}\n");
    }
    code.push_str("}\n");
    // Schema labels and history records also have a non-UI representation.
    writeln!(code, "pub(crate) static LABELS: &[(&str, &str)] = &[").unwrap();
    for (source, id) in labels {
        if let Some(id) = id {
            writeln!(code, "({source:?},{id:?}),").unwrap();
        }
    }
    code.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("ids.rs"),
        code,
    )
    .unwrap();
}
