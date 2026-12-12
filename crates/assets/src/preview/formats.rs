//! Shared filename recognition and explicit browser capabilities.
//!
//! Recognized formats without a preview_kind must never be sent to another
//! format's decoder. The engine's format/codec boundaries still apply.
use super::AssetKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResourceFormat {
    pub label: &'static str,
    pub extensions: &'static [&'static str],
    /// None means recognized, but not implemented in this browser yet.
    pub preview_kind: Option<AssetKind>,
}

macro_rules! resource_format {
    ($label:literal, [$($ext:literal),+], $kind:expr) => {
        ResourceFormat { label: $label, extensions: &[$($ext),+], preview_kind: $kind }
    };
}

pub const RESOURCE_FORMATS: &[ResourceFormat] = &[
    resource_format!(
        "TMP",
        ["tmp", "tem", "sno", "urb", "ubn", "des", "lun"],
        Some(AssetKind::Tmp)
    ),
    resource_format!("SHP / SHA", ["shp", "sha"], Some(AssetKind::Shp)),
    resource_format!("PAL", ["pal"], Some(AssetKind::Palette)),
    resource_format!("PCX", ["pcx"], Some(AssetKind::Pcx)),
    // APNG normally uses .png. Also recognize explicitly named APNG files.
    resource_format!(
        "PNG / APNG / WebP",
        ["png", "apng", "webp"],
        Some(AssetKind::Picture)
    ),
    resource_format!("VXL", ["vxl"], Some(AssetKind::Vxl)),
    resource_format!("GLB", ["glb"], Some(AssetKind::Model)),
    resource_format!(
        "WAV / AUD / Opus",
        ["wav", "aud", "opus"],
        Some(AssetKind::Audio)
    ),
    resource_format!("BAG / IDX", ["bag", "idx"], Some(AssetKind::SoundBag)),
    resource_format!("BIK", ["bik"], Some(AssetKind::Video)),
    resource_format!("WebM", ["webm"], Some(AssetKind::Video)),
];

/// Match a virtual filename, not a dot in its parent directory.
pub fn format_for_name(name: &str) -> Option<&'static ResourceFormat> {
    let leaf = name.trim().rsplit(['/', '\\']).next()?;
    let (stem, extension) = leaf.rsplit_once('.')?;
    if stem.is_empty() {
        return None;
    }
    RESOURCE_FORMATS.iter().find(|format| {
        format
            .extensions
            .iter()
            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
    })
}

impl AssetKind {
    pub const ALL: [Self; 10] = [
        Self::Tmp,
        Self::Shp,
        Self::Palette,
        Self::Pcx,
        Self::Picture,
        Self::Vxl,
        Self::Model,
        Self::Audio,
        Self::SoundBag,
        Self::Video,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        format_for_name(name)?.preview_kind
    }

    pub fn uses_palette(self) -> bool {
        matches!(self, Self::Tmp | Self::Shp | Self::Vxl)
    }

    pub fn can_play(self) -> bool {
        matches!(self, Self::Shp | Self::Picture)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Tmp => "TMP",
            Self::Shp => "SHP",
            Self::Palette => "PAL",
            Self::Pcx => "PCX",
            Self::Picture => "PNG/WebP",
            Self::Vxl => "VXL 3D",
            Self::Model => "GLB 3D",
            Self::Audio => "WAV/AUD/Opus",
            Self::SoundBag => "BAG/IDX",
            Self::Video => "BIK/WebM",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn extensions_are_unique_and_available_kinds_have_one_descriptor() {
        let mut extensions = BTreeSet::new();
        let mut kinds = BTreeSet::new();
        for format in RESOURCE_FORMATS {
            assert!(!format.extensions.is_empty());
            for extension in format.extensions {
                assert!(
                    extensions.insert(*extension),
                    "duplicate extension: {extension}"
                );
                assert_eq!(*extension, extension.to_ascii_lowercase());
                assert_eq!(
                    format_for_name(&format!("sample.{extension}")),
                    Some(format)
                );
            }
            if let Some(kind) = format.preview_kind {
                kinds.insert(kind);
            }
        }
        assert_eq!(kinds.into_iter().collect::<Vec<_>>(), AssetKind::ALL);
    }

    #[test]
    fn recognizes_aliases_paths_and_case() {
        assert_eq!(AssetKind::from_name(" MOUSE.SHA "), Some(AssetKind::Shp));
        for extension in ["tmp", "TEM", "sno", "urb", "ubn", "des", "lun"] {
            assert_eq!(
                AssetKind::from_name(&format!("a/b.{extension}")),
                Some(AssetKind::Tmp)
            );
        }
        assert_eq!(
            AssetKind::from_name("nested\\unit.PAL"),
            Some(AssetKind::Palette)
        );
        assert_eq!(
            AssetKind::from_name("nested\\MODEL.GLB"),
            Some(AssetKind::Model)
        );
        assert!(!AssetKind::Model.uses_palette());
        // 3D playback is driven by clip seconds, not the CPU image player.
        assert!(!AssetKind::Model.can_play());
    }

    #[test]
    fn game_data_extensions_have_no_standalone_preview() {
        for extension in [
            "fnt", "hva", "vpl", "csf", "ini", "txt", "mix", "map", "mpr", "yrm", "mmx", "yro",
            "wasm",
        ] {
            for name in [
                format!("sample.{extension}"),
                format!(" nested/data.{} ", extension.to_ascii_uppercase()),
                format!("nested\\data.{extension}"),
            ] {
                assert_eq!(format_for_name(&name), None, "{name}");
                assert_eq!(AssetKind::from_name(&name), None, "{name}");
            }
        }
    }

    #[test]
    fn game_media_formats_keep_their_preview_kinds() {
        for (extensions, kind) in [
            (&["vxl"][..], AssetKind::Vxl),
            (&["glb"][..], AssetKind::Model),
            (&["png", "apng", "webp"][..], AssetKind::Picture),
            (&["wav", "aud", "opus"][..], AssetKind::Audio),
            (&["bag", "idx"][..], AssetKind::SoundBag),
            (&["bik", "webm"][..], AssetKind::Video),
        ] {
            for extension in extensions {
                assert_eq!(
                    AssetKind::from_name(&format!("sample.{extension}")),
                    Some(kind)
                );
            }
        }
    }

    #[test]
    fn unknown_or_missing_extensions_never_fall_back_to_shp() {
        for name in [
            "",
            "unit",
            ".shp",
            "unit.shp/child",
            "unit.shp\\child",
            "unit.shp?frame=1",
            "unit.shp.bak",
            "file.vqa",
            "file.ogg",
            "file.wma",
            "file.sfnt",
            "file.ttf",
        ] {
            assert_eq!(format_for_name(name), None, "{name}");
            assert_eq!(AssetKind::from_name(name), None, "{name}");
        }
    }
}
