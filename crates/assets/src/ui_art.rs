//! Named SHP, PCX, PNG and WebP choices for map UI, built on the resource worker.
//! Use the active manager for the winning source, including map overlays.
mod palettes;
mod preview;
pub use preview::{ArtPreview, PreviewImage, UiArtPreviews, default_image};

use std::collections::BTreeSet;
use vera20k_core::{
    assets::{asset_manager::AssetManager, mix_hash::mix_hash, xcc_database::XccDatabase},
    rules::ini_parser::IniFile,
};

/// A reserved, portable Art reference. Both editor and game packages use these exact bytes.
pub const DEFAULT_ART: &str = "ra2ui_default.pcx";
pub const DEFAULT_PCX: &[u8] = include_bytes!("../assets/ra2ui_default.pcx");

fn image_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".shp", ".pcx", ".png", ".webp"]
        .iter()
        .any(|ext| lower.ends_with(ext))
        && !name.is_empty()
        && !name
            .bytes()
            .any(|b| b < 32 || matches!(b, b';' | b'=' | b','))
}

fn add(names: &mut BTreeSet<String>, name: &str) {
    let name = name.trim();
    if image_name(name) {
        names.insert(name.replace('\\', "/").to_ascii_lowercase());
    }
}

fn ini_names(names: &mut BTreeSet<String>, ini: &IniFile) {
    for section in ini.section_names() {
        // Ordinary SHPs can be named by their ART section or Image= stem.
        add(names, &format!("{section}.shp"));
        if let Some(section) = ini.section(section) {
            for (key, value) in section.raw_entries() {
                for token in value.split(',') {
                    add(names, token);
                    if ["Image", "Cameo", "AltCameo"]
                        .iter()
                        .any(|k| key.eq_ignore_ascii_case(k))
                        && !token.contains('.')
                    {
                        add(names, &format!("{}.shp", token.trim()));
                    }
                }
            }
        }
    }
}

pub(crate) fn choices(manager: &AssetManager) -> Vec<(String, String)> {
    let mut names = BTreeSet::new();
    // Match the engine's non-recursive loose-file catalog. Subdirectories are
    // not loadable Art paths and scanning a mod's whole source tree is costly.
    for root in std::iter::once(manager.ra2_dir()).chain(manager.mod_dir()) {
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                if entry.path().is_file() {
                    add(&mut names, &entry.file_name().to_string_lossy());
                }
            }
        }
    }
    for file in [
        manager.ini_roots().art(),
        manager.ini_roots().rules(),
        "veraui.ini",
        "uimd.ini",
    ] {
        if let Ok(ini) = crate::assets::read_ini(manager, file) {
            ini_names(&mut names, &ini);
        }
    }
    // XCC local databases contain NUL-terminated original names. Only those
    // that resolve through the active VFS become choices; binary header tokens
    // or stale database records cannot create phantom resources.
    manager.visit_archives(|_, archive| {
        if let Some(bytes) = archive.get_by_name("local mix database.dat") {
            for token in bytes.split(|b| *b == 0) {
                if let Ok(name) = std::str::from_utf8(token) {
                    add(&mut names, name);
                }
            }
        }
    });
    if let Ok(db) = XccDatabase::load_from_disk() {
        for entry in db.entries() {
            add(&mut names, &entry.filename);
        }
    }
    // Stock interface names remain discoverable without installing XCC.
    for name in [
        "radar", "radary", "repair", "sell", "power", "beacon", "sidebar", "side1", "side2",
        "side3", "side2a", "side2b", "side3a", "side3b", "tabs", "tab00", "tab01", "tab02",
        "tab03", "gclock", "gclock2", "darken", "strip", "strip2", "pause", "options", "chevrons",
        "clock", "mouse", "pips", "pips2",
    ] {
        add(&mut names, &format!("{name}.shp"));
    }
    names.remove(DEFAULT_ART);
    std::iter::once((DEFAULT_ART.to_owned(), "built-in".to_owned()))
        .chain(names.into_iter().filter_map(|name| {
            let source = manager
                .resolve_ref_bounded(&name, 64 * 1024 * 1024)
                .ok()
                .flatten()
                .map(|resolved| resolved.source_archive.to_owned())
                // SHP lookup also has an explicit stock sidebar route. PCX
                // uses ordinary lookup only; arbitrary catalogued MIXes are
                // not searched by the runtime.
                .or_else(|| {
                    if !name.ends_with(".shp") {
                        return None;
                    }
                    sidebar_shape(manager, &name).map(|(source, _)| source.to_owned())
                })?;
            Some((name, source))
        }))
        .collect()
}

/// The same stock sidebar route for the picker and compiled map pictures.
pub fn sidebar_shape<'a>(
    manager: &'a AssetManager,
    name: &str,
) -> Option<(&'static str, &'a [u8])> {
    let id = mix_hash(name);
    [
        "sidec01md.mix",
        "sidec01.mix",
        "sidenc01.mix",
        "sidec02md.mix",
        "sidec02.mix",
        "sidenc02.mix",
    ]
    .into_iter()
    .find_map(|source| Some((source, manager.archive(source)?.get_by_id(id)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_art_choices_include_loadable_loose_and_named_mix_assets_only_once() {
        use vera20k_core::assets::mix_archive::MixArchive;
        let fixture = crate::test_support::Fixture::new();
        std::fs::create_dir(fixture.0.join("ui")).unwrap();
        std::fs::write(fixture.0.join("portrait.PCX"), b"pcx").unwrap();
        std::fs::write(fixture.0.join("ui/unreachable.shp"), b"shp").unwrap();
        std::fs::write(fixture.0.join("panel.PNG"), b"png").unwrap();
        std::fs::write(fixture.0.join("panel.webp"), b"webp").unwrap();
        std::fs::write(fixture.0.join("not-supported.jpg"), b"jpg").unwrap();
        // A local database supplies an otherwise unknown, unreferenced MIX name.
        let entries: &[(&str, &[u8])] = &[
            (
                "local mix database.dat",
                b"XCC database header\0mod_button.shp\0missing.shp\0",
            ),
            ("mod_button.shp", b"shp"),
            ("repair.shp", b"stock"),
            ("declared.shp", b"ini"),
        ];
        let mut data = Vec::new();
        data.extend((entries.len() as u16).to_le_bytes());
        data.extend((entries.iter().map(|(_, b)| b.len()).sum::<usize>() as u32).to_le_bytes());
        let mut offset = 0u32;
        let mut sorted = entries.to_vec();
        sorted.sort_by_key(|(name, _)| mix_hash(name));
        for (name, bytes) in &sorted {
            data.extend(mix_hash(name).to_le_bytes());
            data.extend(offset.to_le_bytes());
            data.extend((bytes.len() as u32).to_le_bytes());
            offset += bytes.len() as u32;
        }
        for (_, bytes) in sorted {
            data.extend(bytes);
        }
        MixArchive::from_bytes(data.clone()).unwrap();
        std::fs::write(fixture.0.join("expandmd99.mix"), data).unwrap();
        std::fs::write(
            fixture.0.join("artmd.ini"),
            b"[DECLARED]\nImage=DECLARED\n[Duplicated]\nCameo=GI.SHP\n[Missing]\nArt=missing.shp\n",
        )
        .unwrap();
        let mut install = fixture.install();
        install.manager.load_all_disk_mixes().unwrap();
        let choices = choices(&install.manager);
        let names: Vec<_> = choices.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                DEFAULT_ART,
                "declared.shp",
                "gi.shp",
                "mod_button.shp",
                "panel.png",
                "panel.webp",
                "portrait.pcx",
                "repair.shp"
            ]
        );
        assert!(
            choices
                .iter()
                .find(|(n, _)| n == "mod_button.shp")
                .unwrap()
                .1
                .to_lowercase()
                .contains("expandmd99.mix")
        );
    }

    #[test]
    fn ui_art_choices_use_the_winning_map_resource_overlay_and_refresh_with_manager() {
        use crate::{
            map_resources::{MapResources, ResourcePath},
            resource_view::ResourceView,
        };
        let fixture = crate::test_support::Fixture::new();
        for name in [
            "ra2.mix",
            "ra2md.mix",
            "cachemd.mix",
            "cache.mix",
            "localmd.mix",
            "local.mix",
            "conqmd.mix",
            "conquer.mix",
            "cameomd.mix",
            "cameo.mix",
        ] {
            std::fs::write(fixture.0.join(name), [0u8; 10]).unwrap();
        }
        let overlay = crate::test_support::Fixture::new();
        std::fs::write(overlay.0.join("custom_button.shp"), b"new").unwrap();
        std::fs::write(overlay.0.join("gi.shp"), b"override").unwrap();
        let mut config = MapResources::default();
        config.high_priority.push(ResourcePath::map(&overlay.0));
        let view = ResourceView::open(&fixture.0, Some(&config), &|| false).unwrap();
        let manager = view.manager().unwrap();
        let loaded = choices(&manager);
        assert_eq!(manager.get_ref("gi.shp"), Some(b"override".as_slice()));
        let source = &loaded.iter().find(|(name, _)| name == "gi.shp").unwrap().1;
        assert_eq!(
            source,
            &format!(
                "loose:{}",
                overlay.0.join("gi.shp").canonicalize().unwrap().display()
            )
        );
        assert!(loaded.iter().any(|(name, _)| name == "custom_button.shp"));
        assert_eq!(
            manager.get_ref("custom_button.shp"),
            Some(b"new".as_slice())
        );
        assert!(
            choices(&fixture.install().manager)
                .iter()
                .all(|(name, _)| name != "custom_button.shp")
        );
        let resources = crate::mission_resources::load(&manager);
        assert_eq!(resources.choices["UiArt"], loaded);
    }
}
