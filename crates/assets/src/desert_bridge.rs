//! Replace only the grassy floor pixels of known retail desert bridgeheads.
//! Generated native TMPs live in the editor resource view, shared by the map,
//! palette, exported preview and playtest. Mod art and palettes stay authoritative.
use anyhow::{Result, ensure};
use std::collections::VecDeque;
use vera20k_core::assets::{
    asset_manager::AssetManager,
    tmp_file::{TmpFile, TmpTile},
};
use vera20k_core::util::sha256::sha256_hex;

const STOCK: &[(&str, &str)] = &[
    (
        "clear01.des",
        "88301a41f5ae32b608c4e4217e61db43bce4bcdbed3443a4b4ddb77bef9dfc11",
    ),
    (
        "isodes.pal",
        "5d6e40fcd11a592a31494c635d93c21796cfe86a2743f0258b1f7d0aff850795",
    ),
    (
        "ovrps01.des",
        "7b8515de9b55705476a488046292f21c04eda06f44b663089dc6d605e2902c5b",
    ),
    (
        "ovrps01a.des",
        "55032e53c17eabd2b33dbe84444e374ef548c2fc457b2ae403881d2bb1ddbd75",
    ),
    (
        "ovrps03.des",
        "8fa335d99f237919a8099b0bae9ef25e3cb13c374448ed30b7e2fff82b2f4353",
    ),
    (
        "ovrps03a.des",
        "ecb35134f185fa04d5e5c2ebffa5d1e04cbdfe12dbf4c62db69ed1b22b7cd235",
    ),
    (
        "ovrps04.des",
        "69d010ca388695060cb1c906a2bd5ba4bdf00e971839e7a8c749c65e37dadc0f",
    ),
    (
        "ovrps04a.des",
        "d37c4679aa4daed54ec55f3084275c19a32edc063d32c93a523cf433b50225cf",
    ),
    (
        "ovrps06.des",
        "7ea0e138ee6465e293694c51dc1b9360682e15e77a50e226e5cad2e44a323529",
    ),
    (
        "ovrps06a.des",
        "21e83bfc56fb9eb36c8af562ae02cb448f14ce97206343f8c66bfd26ec79f9a6",
    ),
    (
        "ovrpsb01.des",
        "88f76351c064036a86354a6503fe477669c3ac5b72ff9144f72202866a18ea91",
    ),
    (
        "ovrpsb01a.des",
        "05638bb8a6bfb7fc1f4789c387d404fd03d1eb612205757ee03a4971b680c468",
    ),
    (
        "ovrpsb03.des",
        "75a83bc790bb24849e08fd7f37ad9563a6f824b3d09d4f2130e144042f3b5980",
    ),
    (
        "ovrpsb03a.des",
        "6ad89b1f9b2eb891ae890ff0a4e0c908ca239f39c638b0dd7f87ff617b556c52",
    ),
    (
        "ovrpsb04.des",
        "f0af3f8727156066e5963a53be13d9df83c8850b39de98a9d281699ff735075f",
    ),
    (
        "ovrpsb04a.des",
        "ecbf0240ebb809b1b418c849b46f993fdcebd290f924683e4350a82eae09f526",
    ),
    (
        "ovrpsb06.des",
        "9eab6fb0e586d9bfb7efc123423755da17787b6f1bd350dd367f0c82f30ad91b",
    ),
    (
        "ovrpsb06a.des",
        "67dc8d9d3720ea8790aca2d1ec886fb75645e33a9bb4e73f87cb28b93cfbc60d",
    ),
];

pub(crate) fn is_bridge_base(name: &str) -> bool {
    STOCK[2..].iter().any(|&(file, _)| file == name)
}

/// A native resource generated from a byte-identical retail bridgehead.
pub struct BridgeBaseOverride {
    pub name: String,
    pub bytes: Vec<u8>,
    pub changed_pixels: usize,
    pub source: String,
}

/// Recognize the retail palette, Clear tile and each head independently before
/// touching pixels. A same-named file supplied by a Mod is never guessed from
/// its color or dimensions.
pub fn overrides(manager: &AssetManager) -> Result<Vec<BridgeBaseOverride>> {
    overrides_with_stock(manager, STOCK)
}

fn overrides_with_stock(
    manager: &AssetManager,
    stock: &[(&str, &str)],
) -> Result<Vec<BridgeBaseOverride>> {
    let matches = |name: &str| {
        let bytes = manager.get_ref(name)?;
        stock
            .iter()
            .find(|(n, _)| *n == name)
            .filter(|(_, hash)| sha256_hex(bytes) == *hash)
            .map(|_| bytes)
    };
    let (Some(clear), Some(palette)) = (matches("clear01.des"), matches("isodes.pal")) else {
        return Ok(Vec::new());
    };
    let mut products = Vec::new();
    for &(name, _) in stock.iter().skip(2) {
        let Some(bytes) = matches(name) else { continue };
        let (fixed, changed_pixels) = repair(bytes, clear, palette)?;
        verify_geometry(bytes, &fixed)?;
        if changed_pixels > 0 {
            products.push(BridgeBaseOverride {
                name: name.into(),
                bytes: fixed,
                changed_pixels,
                source: manager.get_with_source_ref(name).unwrap().1.into(),
            });
        }
    }
    Ok(products)
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
fn i32_at(bytes: &[u8], at: usize) -> i32 {
    i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}
fn rgb(palette: &[u8], index: u8) -> [u32; 3] {
    std::array::from_fn(|c| u32::from(palette[usize::from(index) * 3 + c]))
}
fn grass(palette: &[u8], index: u8) -> bool {
    let [r, g, b] = rgb(palette, index);
    index != 0 && g * 100 >= r * 85 && r * 100 >= g * 65 && g * 100 >= b * 130
}
fn sand_pixel(palette: &[u8], old: u8, sand: u8) -> u8 {
    // Keep the dark grass shadows under wooden piers, without carrying their
    // green hue over to the sand. Ordinary grass gets the actual Clear art.
    let [r, g, b] = rgb(palette, old);
    let light = (r + 2 * g + b) / 4;
    if light >= 24 {
        return sand;
    }
    let target = rgb(palette, sand).map(|v| (v * light.max(8) / 24) as i32);
    (1..=255u8)
        .min_by_key(|&index| {
            rgb(palette, index)
                .iter()
                .zip(target)
                .map(|(&v, target)| (v as i32 - target).pow(2))
                .sum::<i32>()
        })
        .unwrap()
}

/// Only grass connected to the lower ground diamond belongs to the foot.
/// Olive pixels on the wooden support and raised shoulders are not floor art.
fn ground_mask(tile: &TmpTile, palette: &[u8]) -> Vec<bool> {
    let width = tile.pixel_width as usize;
    let height = tile.pixel_height as usize;
    let mut seen = vec![false; tile.pixels.len()];
    let mut queue = VecDeque::new();
    let candidate = |i: usize| {
        let y = i as i32 / width as i32 + tile.offset_y;
        y >= -15 && grass(palette, tile.pixels[i])
    };
    for (i, marked) in seen.iter_mut().enumerate() {
        let x = (i % width) as i32 + tile.offset_x;
        let y = (i / width) as i32 + tile.offset_y;
        // Lower half of the original 60x30 diamond provides unambiguous
        // ground seeds. Do not seed vegetation elsewhere on the bridge.
        if (15..29).contains(&y) {
            let row_width = 4 * (29 - y);
            if x >= (60 - row_width) / 2 && x < (60 + row_width) / 2 && candidate(i) {
                *marked = true;
                queue.push_back(i);
            }
        }
    }
    while let Some(i) = queue.pop_front() {
        let (x, y) = (i % width, i / width);
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (Some(nx), Some(ny)) = (x.checked_add_signed(dx), y.checked_add_signed(dy))
                else {
                    continue;
                };
                if nx < width && ny < height {
                    let next = ny * width + nx;
                    if !seen[next] && candidate(next) {
                        seen[next] = true;
                        queue.push_back(next);
                    }
                }
            }
        }
    }
    seen
}

fn on_ground(tile: &TmpTile, mask: &[bool], x: i32, y: i32) -> bool {
    let (Ok(x), Ok(y)) = (
        usize::try_from(x - tile.offset_x),
        usize::try_from(y - tile.offset_y),
    ) else {
        return false;
    };
    x < tile.pixel_width as usize
        && y < tile.pixel_height as usize
        && mask[y * tile.pixel_width as usize + x]
}

fn repair(bytes: &[u8], clear: &[u8], palette: &[u8]) -> Result<(Vec<u8>, usize)> {
    let source = TmpFile::from_bytes(bytes)?;
    let ground = TmpFile::from_bytes(clear)?;
    ensure!(palette.len() == 768, "expected a 256-color RGB palette");
    ensure!(
        source.tile_width == 60
            && source.tile_height == 30
            && ground.tile_width == 60
            && ground.tile_height == 30
            && ground.tiles.len() == 1
            && ground.tiles[0].is_some(),
        "expected native 60x30 bridge and clear TMP files"
    );
    let clear_offset = u32_at(clear, 16) as usize;
    let sand = &clear[clear_offset + 52..clear_offset + 952];
    let mut result = bytes.to_vec();
    let mut changed = 0;
    for (sub, tile) in source.tiles.iter().enumerate() {
        let Some(tile) = tile else { continue };
        // Grassy shoulder/foot diamonds are Impassable at both bank heights.
        // Their ground mask excludes the raised body; road/water stay intact.
        if tile.terrain_type != 15 {
            continue;
        }
        let offset = u32_at(bytes, 16 + sub * 4) as usize;
        let mask = ground_mask(tile, palette);
        let mut j = 0;
        for y in 0..30 {
            let row_width = if y < 15 { 4 * (y + 1) } else { 4 * (29 - y) };
            for x in (60 - row_width) / 2..(60 + row_width) / 2 {
                let at = offset + 52 + j;
                if on_ground(tile, &mask, x, y) && grass(palette, bytes[at]) {
                    let new = sand_pixel(palette, bytes[at], sand[j]);
                    result[at] = new;
                    changed += usize::from(new != bytes[at]);
                }
                j += 1;
            }
        }
        // Some heads bake the grass at the cliff/pier seam into their extra
        // color plane too. Keep its transparency, origins and Z plane intact.
        if u32_at(bytes, offset + 36) & 1 == 0 {
            continue;
        }
        let extra = offset + u32_at(bytes, offset + 8) as usize;
        let width = u32_at(bytes, offset + 28) as usize;
        let height = u32_at(bytes, offset + 32) as usize;
        let local_x = i32_at(bytes, offset + 20) - i32_at(bytes, offset);
        let local_y = i32_at(bytes, offset + 24) - i32_at(bytes, offset + 4);
        for y in 0..height {
            for x in 0..width {
                let at = extra + y * width + x;
                if !on_ground(tile, &mask, local_x + x as i32, local_y + y as i32)
                    || !grass(palette, bytes[at])
                {
                    continue;
                }
                // A repeatable sample from the real sand diamond, including
                // extra-plane pixels that extend outside that diamond.
                let sample = ((local_y + y as i32) * 60 + local_x + x as i32)
                    .rem_euclid(sand.len() as i32) as usize;
                let new = sand_pixel(palette, bytes[at], sand[sample]);
                result[at] = new;
                changed += usize::from(new != bytes[at]);
            }
        }
    }
    Ok((result, changed))
}

/// Verify against the selected native file before publishing any override.
fn verify_geometry(original: &[u8], fixed: &[u8]) -> Result<()> {
    let a = TmpFile::from_bytes(original)?;
    let b = TmpFile::from_bytes(fixed)?;
    ensure!(
        (
            a.template_width,
            a.template_height,
            a.tile_width,
            a.tile_height,
            a.tiles.len()
        ) == (
            b.template_width,
            b.template_height,
            b.tile_width,
            b.tile_height,
            b.tiles.len()
        ),
        "bridge template dimensions changed"
    );
    for (sub, (a, b)) in a.tiles.iter().zip(&b.tiles).enumerate() {
        match (a, b) {
            (None, None) => {}
            (Some(a), Some(b)) => {
                let metadata = |t: &TmpTile| {
                    (
                        t.height,
                        t.terrain_type,
                        t.ramp_type,
                        t.has_damaged_data,
                        t.relative_extra_y,
                        t.offset_x,
                        t.offset_y,
                        t.pixel_width,
                        t.pixel_height,
                        t.radar_left,
                        t.radar_right,
                    )
                };
                ensure!(
                    metadata(a) == metadata(b) && a.depth == b.depth,
                    "bridge geometry, depth or metadata changed at subtile {sub}"
                );
                ensure!(
                    a.pixels
                        .iter()
                        .zip(&b.pixels)
                        .all(|(a, b)| (*a == 0) == (*b == 0)),
                    "bridge transparency changed at subtile {sub}"
                );
            }
            _ => anyhow::bail!("bridge subtile presence changed at {sub}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod ground_scope_tests;

#[cfg(test)]
mod selection_tests;

#[cfg(test)]
mod test_support;
