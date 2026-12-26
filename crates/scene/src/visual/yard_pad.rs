//! Recessed construction-yard corners beside cliffs, matching the engine's
//! optional correction pass. Each adjacent rock tile overlaps two half-tiles.
use vera20k_core::{map::resolved_terrain::ResolvedTerrainGrid, rules::terrain_rules::LandType};

pub(super) fn columns(terrain: &ResolvedTerrainGrid, [x, y]: [u16; 2]) -> Option<u16> {
    let cliff = |dx, dy| {
        terrain
            .cell(x.saturating_add(dx), y.saturating_add(dy))
            .is_some_and(|cell| {
                cell.base_land_type == LandType::Rock.as_index()
                    && (cell.template_height >= 4 || cell.render_offset_y < 0)
            })
    };
    let mut mask = 0;
    for i in 0..4 {
        if cliff(i, 4) {
            mask |= 3 << i;
        }
        if cliff(4, i) {
            mask |= 3 << (8 - i);
        }
    }
    (mask != 0).then_some(mask)
}

pub(super) fn covers(mask: u16, x: i32, width: u16, delta: i8) -> bool {
    let x = x - i32::from(width) / 2 + 150;
    delta < 0 && (0..300).contains(&x) && mask & (1 << (x / 30)) != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_recessed_pixels_facing_adjacent_cliffs_are_redrawn() {
        use vera20k_core::map::resolved_terrain::{test_flat_cell, test_grid};
        let terrain = test_grid(16, 16, |x, y| {
            let mut cell = test_flat_cell(x, y);
            if (x, y) == (6, 3) || (x, y) == (3, 6) {
                cell.base_land_type = LandType::Rock.as_index();
                if x == 6 {
                    cell.template_height = 4;
                } else {
                    cell.render_offset_y = -60;
                }
            }
            cell
        });
        assert_eq!(columns(&terrain, [12, 12]), None);
        assert_eq!(columns(&terrain, [8, 8]), None);
        let mask = columns(&terrain, [2, 2]).unwrap();
        assert_eq!(mask, 0b0110000110);
        assert!(covers(mask, 80, 400, -1));
        assert!(covers(mask, 319, 400, -1));
        for x in [49, 79, 140, 259, 320, 350] {
            assert!(!covers(mask, x, 400, -1));
        }
        assert!(!covers(mask, 80, 400, 0));
        assert!(!covers(mask, 80, 400, 1));
    }
}
