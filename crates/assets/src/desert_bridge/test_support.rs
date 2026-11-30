pub(super) fn tmp(height: u8, terrain: u8, extra: bool, color: u8) -> Vec<u8> {
    let mut b = vec![0; 20 + 52 + 1800 + usize::from(extra) * 8];
    for (at, value) in [(0, 1u32), (4, 1), (8, 60), (12, 30), (16, 20)] {
        b[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (at, value) in [
        (8, 1852u32),
        (12, 952),
        (16, 1856),
        (20, 28),
        (24, 14),
        (28, 2),
        (32, 2),
        (36, 6 | u32::from(extra)),
    ] {
        b[20 + at..24 + at].copy_from_slice(&value.to_le_bytes());
    }
    b[60] = height;
    b[61] = terrain;
    b[72..972].fill(color);
    b[972..1872].fill(19);
    if extra {
        b[1872..1876].copy_from_slice(&[color, 0, 3, color]);
        b[1876..1880].fill(7);
    }
    b
}
pub(super) fn palette() -> Vec<u8> {
    let mut p = vec![30; 768];
    p[3..6].copy_from_slice(&[30, 40, 15]); // grass
    p[6..9].copy_from_slice(&[55, 44, 25]); // desert sand
    p[9..12].copy_from_slice(&[20, 20, 20]); // pier stone
    p
}
