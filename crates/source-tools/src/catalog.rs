use crate::i18n;
use anyhow::{Context, Result, bail, ensure};
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt, fs,
    path::Path,
};
use unicode_ident::{is_xid_continue, is_xid_start};
use walkdir::WalkDir;

pub fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.split('_').all(|word| {
            !word.is_empty()
                && word
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        })
}

fn identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c == '_' || is_xid_start(c)) && chars.all(is_xid_continue)
}

// rust-i18n replaces %{name}. Preserve repeated arguments, ordinary percent
// signs and literal braces, but reject legacy {name} templates.
fn slots(value: &str) -> Result<Vec<String>> {
    let mut result = Vec::new();
    let mut rest = value;
    while let Some((prefix, tail)) = rest.split_once('{') {
        rest = tail;
        let Some((name, after)) = tail.split_once('}') else {
            ensure!(
                !prefix.ends_with('%'),
                "expected '}}' before end of placeholder"
            );
            continue;
        };
        if prefix.ends_with('%') {
            ensure!(identifier(name), "use plain named placeholders: {value}");
            result.push(name.to_owned());
            rest = after;
        } else if identifier(name) {
            bail!("legacy placeholder {{{name}}}, use %{{name}}");
        }
    }
    result.sort();
    Ok(result)
}

// A map would silently discard repeated JSON properties at either level.
struct Entries<T>(Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Entries<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Properties<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Properties<T> {
            type Value = Entries<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut items = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    items.push(entry);
                }
                Ok(Entries(items))
            }
        }
        deserializer.deserialize_map(Properties(std::marker::PhantomData))
    }
}

type Catalog = BTreeMap<String, Vec<String>>;

fn read(domain: &str, path: &Path) -> Result<Catalog> {
    let data = fs::read_to_string(path)?;
    let expected = || format!("expected exactly one object named {domain}");
    let root: Entries<Entries<serde_json::Value>> =
        serde_json::from_str(data.trim_start_matches('\u{feff}')).with_context(expected)?;
    let [(name, Entries(messages))] = root.0.as_slice() else {
        bail!("{}", expected());
    };
    ensure!(name == domain, "{}", expected());
    let mut catalog = Catalog::new();
    for (key, value) in messages {
        ensure!(valid_name(key), "expected a snake_case message ID: {key}");
        let text = value
            .as_str()
            .filter(|s| s.chars().any(|c| !c.is_whitespace() && !c.is_control()))
            .with_context(|| format!("empty or invalid translation: {key}"))?;
        let names = slots(text).with_context(|| key.clone())?;
        ensure!(
            catalog.insert(key.clone(), names).is_none(),
            "duplicate message: {key}"
        );
    }
    Ok(catalog)
}

fn compare(label: &str, expected: &BTreeSet<&str>, actual: &BTreeSet<&str>) -> Result<()> {
    ensure!(
        expected == actual,
        "{label}: missing [{}], unexpected [{}]",
        expected
            .difference(actual)
            .copied()
            .collect::<Vec<_>>()
            .join(", "),
        actual
            .difference(expected)
            .copied()
            .collect::<Vec<_>>()
            .join(", ")
    );
    Ok(())
}

pub fn check(root: &Path) -> Result<()> {
    let locales = root.join("crates/i18n/locales");
    let mut domains = BTreeMap::<String, BTreeSet<String>>::new();
    // rust-i18n also loads YAML/TOML and treats extra.en.json as en.
    for entry in WalkDir::new(&locales).min_depth(1) {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type().is_dir() {
            if entry.depth() == 1 {
                let domain = entry.file_name().to_str().context("invalid domain")?;
                ensure!(
                    valid_name(domain),
                    "expected a snake_case domain folder, got {domain}"
                );
                domains.entry(domain.to_owned()).or_default();
            }
            continue;
        }
        let file = entry
            .file_name()
            .to_str()
            .context("invalid locale filename")?;
        let Some((locale, ext)) = file.rsplit_once('.') else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "json" | "yaml" | "yml" | "toml"
        ) {
            continue;
        }
        ensure!(
            entry.depth() == 2 && ext == "json" && !locale.is_empty() && !locale.contains('.'),
            "expected <domain>/<locale>.json, got {}",
            path.display()
        );
        let domain = path
            .parent()
            .unwrap()
            .file_name()
            .unwrap()
            .to_str()
            .context("invalid domain")?;
        domains
            .get_mut(domain)
            .context("missing domain folder")?
            .insert(locale.to_owned());
    }
    ensure!(!domains.is_empty(), "no translation domains");
    let languages = domains
        .values()
        .flatten()
        .map(String::as_str)
        .chain(["zh-CN", "en"])
        .collect::<BTreeSet<_>>();
    let mut ids = HashSet::new();
    for (domain, locales_in_domain) in &domains {
        compare(
            &format!("{domain} locales"),
            &languages,
            &locales_in_domain.iter().map(String::as_str).collect(),
        )?;
        let load = |language: &str| {
            let file = format!("{domain}/{language}.json");
            read(domain, &locales.join(&file)).context(file)
        };
        let reference = load("zh-CN")?;
        ids.extend(reference.keys().map(|key| format!("{domain}.{key}")));
        for &language in &languages {
            if language == "zh-CN" {
                continue;
            }
            let catalog = load(language)?;
            let label = format!("{domain}/{language}.json");
            compare(
                &label,
                &reference.keys().map(String::as_str).collect(),
                &catalog.keys().map(String::as_str).collect(),
            )?;
            for (key, slots) in &reference {
                ensure!(
                    &catalog[key] == slots,
                    "{label}: placeholders differ: {key}"
                );
            }
        }
    }
    let used = i18n::check(root, &ids)?;
    println!(
        "{} locales, {} domains, {} messages, {used} referenced IDs verified",
        languages.len(),
        domains.len(),
        ids.len()
    );
    Ok(())
}
