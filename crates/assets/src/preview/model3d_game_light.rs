//! Continuous GLB Game page multipliers, matching locked model_draw.rs.
//! Not the VXL normal-index lookup and never derived from the current theater.
use vera20k_core::assets::{pal_file::Palette, vpl_file::VplFile};

pub(super) const RETAIL_VPL_PAGE_BRIGHTNESS: [f32; 32] = [
    0.529, 0.574, 0.618, 0.658, 0.701, 0.872, 0.912, 0.966, 1.000, 1.031, 1.073, 1.114, 1.150,
    1.180, 1.215, 1.243, 1.269, 1.335, 1.388, 1.438, 1.486, 1.524, 1.561, 1.590, 1.624, 1.650,
    1.672, 1.692, 1.707, 1.724, 1.742, 1.761,
];

/// The caller preflights/parses source bytes and retains source provenance in
/// the same request ledger. Missing/invalid resources use the core retail curve.
/// No monotonic adjustment, unit normalization, gamma decoding or clamping.
pub(crate) fn page_brightness(vpl: Option<&VplFile>, palette: Option<&Palette>) -> [f32; 32] {
    let read = || -> Option<[f32; 32]> {
        let vpl = vpl?;
        let palette = palette?;
        let lightness = |index: u8| {
            let c = palette.color(index);
            0.299 * f32::from(c.r) + 0.587 * f32::from(c.g) + 0.114 * f32::from(c.b)
        };
        let own: f32 = (32..240u8).map(lightness).sum();
        let pages = vpl.pages_slice().len();
        if own <= 0.0 || pages == 0 {
            return None;
        }
        Some(std::array::from_fn(|page| {
            let page = page.min(pages - 1) as u8;
            (32..240u8)
                .map(|index| lightness(vpl.get_palette_index(page, index)))
                .sum::<f32>()
                / own
        }))
    };
    read().unwrap_or(RETAIL_VPL_PAGE_BRIGHTNESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn palette() -> Palette {
        let bytes: Vec<u8> = (0..256)
            .flat_map(|index| {
                [
                    ((index * 7) % 64) as u8,
                    ((index * 3) % 64) as u8,
                    (index % 64) as u8,
                ]
            })
            .collect();
        Palette::from_bytes(&bytes).unwrap()
    }
    fn vpl(pages: &[[u8; 256]]) -> VplFile {
        let mut bytes = vec![0; 784];
        bytes[8..12].copy_from_slice(&(pages.len() as u32).to_le_bytes());
        for page in pages {
            bytes.extend_from_slice(page);
        }
        VplFile::from_bytes(&bytes).unwrap()
    }
    fn oracle(pal: &Palette, page: &[u8; 256]) -> f32 {
        let luminance = |i| {
            let c = pal.color(i);
            0.299 * f32::from(c.r) + 0.587 * f32::from(c.g) + 0.114 * f32::from(c.b)
        };
        (32..240u8)
            .map(|i| luminance(page[usize::from(i)]))
            .sum::<f32>()
            / (32..240u8).map(luminance).sum::<f32>()
    }
    #[test]
    fn identity_pages_are_exactly_one_and_short_pages_repeat_last() {
        let identity = std::array::from_fn(|i| i as u8);
        assert_eq!(
            page_brightness(Some(&vpl(&[identity])), Some(&palette())),
            [1.; 32]
        );
        let pages = [identity, [5; 256], [63; 256]];
        let palette = palette();
        let actual = page_brightness(Some(&vpl(&pages)), Some(&palette));
        for (i, value) in actual.iter().enumerate() {
            assert_eq!(
                value.to_bits(),
                oracle(&palette, &pages[i.min(2)]).to_bits()
            );
        }
    }
    #[test]
    fn curve_preserves_nonmonotonic_and_above_one_pages() {
        let palette = palette();
        let pages = [[63; 256], [0; 256], [33; 256], [5; 256]];
        let values = page_brightness(Some(&vpl(&pages)), Some(&palette));
        assert!(values[0] > 1.);
        assert_eq!(values[1], 0.);
        assert!(values[2] > values[3]);
        assert_eq!(values[31], values[3]);
    }
    #[test]
    fn missing_empty_or_zero_palette_uses_exact_retail_fallback() {
        let palette = palette();
        let empty = vpl(&[]);
        let identity = vpl(&[std::array::from_fn(|i| i as u8)]);
        let black = Palette::from_bytes(&[0; 768]).unwrap();
        for result in [
            page_brightness(None, Some(&palette)),
            page_brightness(Some(&identity), None),
            page_brightness(Some(&empty), Some(&palette)),
            page_brightness(Some(&identity), Some(&black)),
        ] {
            assert_eq!(
                result.map(f32::to_bits),
                RETAIL_VPL_PAGE_BRIGHTNESS.map(f32::to_bits)
            );
        }
    }
    #[test]
    fn only_ordinary_indices_32_to_239_contribute_to_denominator() {
        let mut bytes = [0u8; 768];
        for i in 32..240 {
            bytes[i * 3..i * 3 + 3].fill(16);
        }
        let before = Palette::from_bytes(&bytes).unwrap();
        bytes[..32 * 3].fill(63);
        bytes[240 * 3..].fill(63);
        let after = Palette::from_bytes(&bytes).unwrap();
        let source = vpl(&[[40; 256]]);
        assert_eq!(
            page_brightness(Some(&source), Some(&before)),
            page_brightness(Some(&source), Some(&after))
        );
    }
    #[test]
    fn page_mapping_may_reach_palette_entries_outside_ordinary_source_range() {
        let mut bytes = [0u8; 768];
        for i in 32..240 {
            bytes[i * 3..i * 3 + 3].fill(16);
        }
        bytes[0..3].fill(63);
        let palette = Palette::from_bytes(&bytes).unwrap();
        let result = page_brightness(Some(&vpl(&[[0; 256]])), Some(&palette));
        assert!(result.iter().all(|v| *v > 3.9));
    }
    #[test]
    fn pages_above_31_are_ignored_not_resampled() {
        let mut pages = vec![[1; 256]; 33];
        pages[31] = [40; 256];
        pages[32] = [63; 256];
        let palette = palette();
        let result = page_brightness(Some(&vpl(&pages)), Some(&palette));
        assert_eq!(result[31].to_bits(), oracle(&palette, &pages[31]).to_bits());
    }
}
