//! Palette lookup for browsing. The map UI renderer still uses sidebar.pal.
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};
use vera20k_core::{
    assets::{asset_manager::AssetManager, pal_file::Palette},
    rules::art_data::ArtRegistry,
};

pub(super) struct Palettes<'a> {
    manager: &'a AssetManager,
    art: ArtRegistry,
    cameos: BTreeSet<String>,
    cache: HashMap<(String, String), Option<Arc<Palette>>>,
}

impl<'a> Palettes<'a> {
    pub(super) fn new(manager: &'a AssetManager) -> Self {
        let mut cameos = BTreeSet::new();
        let art = crate::assets::read_art_ini(manager).ok();
        for ini in art.iter().chain(
            crate::assets::read_ini(manager, manager.ini_roots().rules())
                .ok()
                .iter(),
        ) {
            for section in ini
                .section_names()
                .into_iter()
                .filter_map(|name| ini.section(name))
            {
                for (key, value) in section.raw_entries() {
                    if key.eq_ignore_ascii_case("Cameo") || key.eq_ignore_ascii_case("AltCameo") {
                        let name = value.trim().to_ascii_lowercase();
                        if !name.is_empty() {
                            cameos.insert(if name.ends_with(".shp") {
                                name
                            } else {
                                format!("{name}.shp")
                            });
                        }
                    }
                }
            }
        }
        Self {
            manager,
            art: art
                .as_ref()
                .map_or_else(ArtRegistry::empty, ArtRegistry::from_ini),
            cameos,
            cache: HashMap::new(),
        }
    }

    fn load(&mut self, source: &str, name: &str) -> Option<Arc<Palette>> {
        let key = (source.to_ascii_lowercase(), name.to_ascii_lowercase());
        self.cache
            .entry(key)
            .or_insert_with(|| {
                // Theme archives may each contain a different palette of the same name.
                self.manager
                    .archive(source)
                    .and_then(|archive| archive.get_by_name(name))
                    .and_then(|bytes| Palette::from_bytes(bytes).ok())
                    .or_else(|| {
                        self.manager
                            .get_ref(name)
                            .and_then(|bytes| Palette::from_bytes(bytes).ok())
                    })
                    .or_else(|| {
                        let mut palette = None;
                        self.manager.visit_archives(|_, archive| {
                            if palette.is_none() {
                                palette = archive
                                    .get_by_name(name)
                                    .and_then(|bytes| Palette::from_bytes(bytes).ok());
                            }
                        });
                        palette
                    })
                    .map(Arc::new)
            })
            .clone()
    }

    pub(super) fn sidebar(&mut self) -> Option<Arc<Palette>> {
        // Keep the same route as map-owned UI Art, independent of browser inference.
        self.cache
            .entry((String::new(), "sidebar.pal".into()))
            .or_insert_with(|| {
                self.manager
                    .get_ref("sidebar.pal")
                    .and_then(|bytes| Palette::from_bytes(bytes).ok())
                    .or_else(|| {
                        [
                            "sidec01md.mix",
                            "sidec01.mix",
                            "sidenc01.mix",
                            "sidec02md.mix",
                            "sidec02.mix",
                            "sidenc02.mix",
                        ]
                        .into_iter()
                        .find_map(|source| {
                            self.manager
                                .archive(source)
                                .and_then(|archive| archive.get_by_name("sidebar.pal"))
                                .and_then(|bytes| Palette::from_bytes(bytes).ok())
                        })
                    })
                    .map(Arc::new)
            })
            .clone()
    }

    pub(super) fn asset(&mut self, name: &str, source: &str) -> Option<Arc<Palette>> {
        if let Some(binding) = bound_palette(name, source)
            && let Some(palette) = self.load(source, binding)
        {
            return Some(palette);
        }
        if let Some(base) = self
            .art
            .resolve_declared_palette_id(name.trim_end_matches(".shp"), "")
            && let Some(palette) = self.load(source, &format!("{base}.pal"))
        {
            return Some(palette);
        }
        if self.cameos.contains(name)
            || source.to_ascii_lowercase().contains("cameo")
            || name.ends_with("icon.shp")
            || name.ends_with("ico.shp")
        {
            // Same fallback order as the engine's sidebar cameo loader.
            for palette in [
                "cameo.pal",
                "cameomd.pal",
                "mousepal.pal",
                "anim.pal",
                "unittem.pal",
                "unit.pal",
                "temperat.pal",
            ] {
                if let Some(palette) = self.load(source, palette) {
                    return Some(palette);
                }
            }
        }
        self.sidebar()
    }
}

/// UI-only bindings from the pinned engine's sidebar/shell loaders. The engine's
/// asset-tools table lives in a separate CLI crate, outside vera20k-core.
fn bound_palette(name: &str, source: &str) -> Option<&'static str> {
    match name {
        "radary.shp" => return Some("radaryuri.pal"),
        "gclock2.shp" | "side1.shp" | "side2.shp" | "side3.shp" | "tab00.shp" | "tab01.shp"
        | "tab02.shp" | "tab03.shp" | "repair.shp" | "sell.shp" | "r-up.shp" | "r-dn.shp"
        | "powerp.shp" | "sidebttn.shp" => return Some("sidebar.pal"),
        "mouse.shp" => return Some("mousepal.pal"),
        "sdbtnanm.shp" => return Some("sdbtnanm.pal"),
        "sdtp.shp" | "sdbtm.shp" | "lwscrns.shp" | "lwscrnl.shp" | "mnscrnl.shp"
        | "sdmpbtn.shp" | "startbut.shp" => return Some("shell.pal"),
        "sdbtnbkgd.shp" => return Some("shell2.pal"),
        "mnbttn.shp" => return Some("mainbttn.pal"),
        "pudlgbgn.shp" => return Some("dialogn.pal"),
        _ => {}
    }
    let source = source.to_ascii_lowercase();
    let leaf = source.rsplit("->").next()?.trim();
    match leaf {
        "sidec02md.mix" => Some("radaryuri.pal"),
        "sidec01.mix" | "sidec02.mix" | "sidec01md.mix" | "sidenc01.mix" | "sidenc02.mix" => {
            Some("sidebar.pal")
        }
        "cameo.mix" | "cameomd.mix" => Some("cameo.pal"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn themed_assets_keep_the_palette_in_their_own_archive() {
        let fixture = crate::test_support::Fixture::with_startup_archives();
        std::fs::copy(fixture.0.join("unittem.pal"), fixture.0.join("sidebar.pal")).unwrap();
        for (archive, color) in [
            ("expandmd98.mix", [50, 10, 20]),
            ("expandmd99.mix", [10, 50, 20]),
        ] {
            let mut palette = vec![0u8; 768];
            palette[3..6].copy_from_slice(&color);
            let mut bytes = Vec::new();
            bytes.extend(1u16.to_le_bytes());
            bytes.extend(768u32.to_le_bytes());
            bytes.extend(vera20k_core::assets::mix_hash::mix_hash("sidebar.pal").to_le_bytes());
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(768u32.to_le_bytes());
            bytes.extend(palette);
            std::fs::write(fixture.0.join(archive), bytes).unwrap();
        }
        let manager = crate::assets::open_manager(&fixture.0, None).unwrap();
        let mut palettes = Palettes::new(&manager);
        assert_eq!(palettes.sidebar().unwrap().color(1).r, 60);
        assert_eq!(
            palettes
                .load("expandmd98.mix", "sidebar.pal")
                .unwrap()
                .color(1)
                .r,
            200
        );
        assert_eq!(
            palettes
                .load("expandmd99.mix", "sidebar.pal")
                .unwrap()
                .color(1)
                .r,
            40
        );
        assert_eq!(
            palettes
                .load("expandmd98.mix", "sidebar.pal")
                .unwrap()
                .color(1)
                .r,
            200
        );
        assert_eq!(
            bound_palette("tabs.shp", "ra2md.mix -> sidec02md.mix"),
            Some("radaryuri.pal")
        );
        assert_eq!(
            bound_palette("repair.shp", "ra2md.mix -> sidec02md.mix"),
            Some("sidebar.pal")
        );
    }
}
