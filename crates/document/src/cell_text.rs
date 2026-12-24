//! VERA's marked decimal coordinates for trees and waypoints. CellTags and
//! script destinations retain their own formats.
use crate::document::Cell;
use anyhow::{Result, ensure};
use ra2_map_i18n::tr;

pub(crate) const WIDE_RADIX: u16 = 10_000;
const PREFIX: u32 = 100_000_000;
const SIDE: u16 = vera20k_core::map::cell_index::MAX_CELL_SIDE;

pub(crate) fn is_wide(raw: &str) -> bool {
    raw.parse::<u32>()
        .is_ok_and(|n| (PREFIX..2 * PREFIX).contains(&n))
}

pub(crate) fn decode(raw: &str, radix: u16) -> Option<Cell> {
    let mut n = raw.parse::<u32>().ok()?;
    if radix == WIDE_RADIX && (PREFIX..2 * PREFIX).contains(&n) {
        n -= PREFIX;
        let at = [(n % 10_000) as u16, (n / 10_000) as u16];
        return (at[0] >= 1000 && at.into_iter().all(|v| v < SIDE)).then_some(at);
    }
    let radix = u32::from(if radix == WIDE_RADIX { 1000 } else { radix });
    (radix != 0).then(|| [(n % radix) as u16, (n / radix) as u16])
}

pub(crate) fn encode(at: Cell, legacy_radix: u16) -> Result<(String, u16)> {
    if legacy_radix < 1000 {
        ensure!(
            at[0] < legacy_radix,
            tr!(
                document.legacy_terrain_x_out_of_range,
                coordinate_radix = legacy_radix
            )
        );
        return Ok((
            (u32::from(at[1]) * u32::from(legacy_radix) + u32::from(at[0])).to_string(),
            legacy_radix,
        ));
    }
    ensure!(
        at.into_iter().all(|v| v < SIDE),
        tr!(document.coordinates_outside_map_grid)
    );
    Ok(if at[0] >= 1000 {
        (
            (PREFIX + u32::from(at[1]) * 10_000 + u32::from(at[0])).to_string(),
            WIDE_RADIX,
        )
    } else {
        (
            (u32::from(at[1]) * 1000 + u32::from(at[0])).to_string(),
            1000,
        )
    })
}
