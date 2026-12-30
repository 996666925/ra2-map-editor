//! Immutable inputs for the engine's traditional terrain-preview callbacks.
use ra2_map_voxel::{
    OverlayRadarColorSource, OverlayRadarColors, compute_overlay_radar_colors, preview_mix as mix,
    preview_pack as pack, preview_unpack as unpack,
};
use std::collections::HashMap;
use vera20k_core::{
    assets::asset_manager::AssetManager,
    rules::{
        overlay_types::{NO_OVERLAY_ID, OverlayTypeRegistry},
        ruleset::RuleSet,
        terrain_object_type::TerrainObjectType,
    },
};

pub type Pair = ([u8; 3], [u8; 3]);
pub struct Palette {
    pub overlays: OverlayTypeRegistry,
    pub colors: OverlayRadarColors,
    pub terrain: HashMap<String, TerrainObjectType>,
}
impl Default for Palette {
    fn default() -> Self {
        Self {
            overlays: OverlayTypeRegistry::empty(),
            colors: OverlayRadarColors::default(),
            terrain: HashMap::new(),
        }
    }
}
impl Palette {
    pub(crate) fn overlay_ids(overlays: &OverlayTypeRegistry) -> std::ops::Range<u16> {
        0..u16::try_from(overlays.len()).unwrap_or(NO_OVERLAY_ID)
    }

    pub fn load(rules: &RuleSet, manager: &AssetManager, theater: &str, extension: &str) -> Self {
        let overlays = rules.overlay_registry().clone();
        // The navigator and PreviewPack use the random map preview path.
        // Collect all types so newly painted overlays also have a color.
        let names = Self::overlay_ids(&overlays)
            .filter_map(|id| Some((id, overlays.name(id)?.to_owned())))
            .collect();
        let colors = compute_overlay_radar_colors(
            manager,
            &overlays,
            OverlayRadarColorSource::OverlayType,
            &names,
            extension,
            theater,
            rules.art(),
            rules.ares(),
        );
        Self {
            overlays,
            colors,
            terrain: rules.terrain_object_types.clone(),
        }
    }

    /// GenerateTerrainPreview6413C9..6416EF: SHP-header/type colour and density,
    /// using the engine's actual packed-surface mixer rather than editor dots.
    pub fn overlay(&self, id: u16, stage: u8, ground: Pair) -> Option<Pair> {
        let flags = self.overlays.flags(id)?;
        let declared = pack(flags.radar_color.unwrap_or([0; 3]));
        let header = pack(self.colors.color_or_black(id, stage));
        let (source, amount) = if flags.tiberium {
            (
                if declared > 5 { declared } else { header },
                if stage < 2 {
                    25
                } else if stage < 5 {
                    50
                } else {
                    75
                },
            )
        } else {
            let source = if header > 5 { header } else { declared };
            if source == 0 {
                return None;
            }
            (source, 100)
        };
        if amount == 100 {
            return Some((unpack(source), unpack(source)));
        }
        let first = mix(source, pack(ground.1), amount);
        Some((
            unpack(mix(source, 0, amount)),
            unpack(mix(source, first, amount)),
        ))
    }

    /// Terrain head branch6415E1..641689, after the engine binds type colours.
    pub fn terrain_color(rgb: [u8; 3], ground: Pair) -> Pair {
        let source = pack(rgb);
        (
            unpack(mix(source, pack(ground.0), 75)),
            unpack(mix(source, pack(ground.1), 75)),
        )
    }
    pub fn quantize(pair: Pair) -> Pair {
        (unpack(pack(pair.0)), unpack(pack(pair.1)))
    }
}
