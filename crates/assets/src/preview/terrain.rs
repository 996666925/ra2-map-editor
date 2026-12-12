//! Budgeted TMP inspection. Pixel parsing and palette/alpha semantics belong to core.
//!
//! Depth mode is a data visualization: raw decoded Z bytes map to gray 0..255
//! (black..white), NOT to palette indices. Alpha is unchanged, including index-0
//! pixels inside the diamond and transparent pixels outside it. Whole-template
//! visibility still uses terrain_library's signed base + raw Z comparison; the
//! displayed gray is the winning raw byte, including ExtraZ.
use anyhow::{Context, Result, ensure};
use vera20k_core::assets::{pal_file::Palette, tmp_decode, tmp_file::TmpFile};

use super::PreviewLimits;

#[derive(Debug)]
pub(super) struct TerrainFrame {
    pub size: [u32; 2],
    pub rgba: Vec<u8>,
    pub indices: Vec<u8>,
    /// Actual union origin, not the normalized origin used by the preview UI.
    pub offset: [i32; 2],
    pub count: usize,
    pub available: Vec<usize>,
    pub index: usize,
}

struct Part {
    file_offset: usize,
    size: [u32; 2],
    offset: [i32; 2],
    position: [i64; 2],
    base: i32,
}

pub(super) fn decode(
    bytes: &[u8],
    index: usize,
    palette: &Palette,
    whole_template: bool,
    depth: bool,
    limits: PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<TerrainFrame> {
    check(cancelled)?;
    ensure!(bytes.len() <= limits.max_file_bytes, "TMP 文件大小超过限制");
    let width = dword(bytes, 0)?;
    let height = dword(bytes, 4)?;
    ensure!(
        width > 0 && height > 0 && width <= 255 && height <= 255,
        "无效 TMP 模板尺寸 {width}×{height}"
    );
    let count = (width as usize)
        .checked_mul(height as usize)
        .context("TMP 槽位数量溢出")?;
    ensure!(count <= limits.max_frames, "TMP 槽位数量超过限制");
    let table_end = count
        .checked_mul(4)
        .and_then(|n| n.checked_add(16))
        .context("TMP 偏移表尺寸溢出")?;
    let table = bytes.get(16..table_end).context("TMP 偏移表不完整")?;
    let canvas = [dword(bytes, 8)?, dword(bytes, 12)?];
    ensure!(canvas[0] >= 4 && canvas[1] >= 2, "TMP 基础单块尺寸过小");
    pixel_count(canvas, limits)?;

    // Charge file bytes and an upper bound for metadata BEFORE collecting slots.
    // In whole mode charge ALL decoded color/depth/RGBA planes, even though the
    // implementation streams one cell at a time. Repeated offsets count again.
    let metadata = count
        .checked_mul(std::mem::size_of::<Part>() + std::mem::size_of::<usize>())
        .and_then(|n| {
            n.checked_add(std::mem::size_of::<
                Option<vera20k_core::assets::tmp_file::TmpTile>,
            >())
        })
        .context("TMP 工作集尺寸溢出")?;
    let mut working = bytes.len();
    charge(&mut working, metadata, limits)?;
    let mut available = Vec::new();
    available.try_reserve_exact(count)?;
    for (slot, entry) in table.as_chunks::<4>().0.iter().enumerate() {
        check(cancelled)?;
        if *entry != [0; 4] {
            available.push(slot);
        }
    }
    let index = if index == usize::MAX || (index == 0 && available.first() != Some(&0)) {
        *available.first().context("TMP 模板没有可用子块")?
    } else {
        index
    };
    ensure!(index < count, "TMP 子块 {index} 越界（共 {count} 个槽位）");
    ensure!(
        available.binary_search(&index).is_ok(),
        "TMP 子块 {index} 是空槽"
    );

    let mut parts = Vec::new();
    parts.try_reserve_exact(if whole_template { available.len() } else { 1 })?;
    let mut bounds = [i64::MAX, i64::MAX, i64::MIN, i64::MIN];
    for &slot in &available {
        if !whole_template && slot != index {
            continue;
        }
        check(cancelled)?;
        let file_offset = dword(table, slot * 4)? as usize;
        // A nonzero offset must point past the complete file header/table.
        ensure!(file_offset >= table_end, "TMP 子块偏移指向头部或偏移表");
        let cell = bytes
            .get(file_offset..)
            .and_then(|v| v.get(..52))
            .context("TMP 子块头不完整")?;
        let (size, offset) = cell_bounds(cell, canvas)?;
        let pixels = pixel_count(size, limits)?;
        charge(
            &mut working,
            pixels.checked_mul(6).context("TMP 工作集尺寸溢出")?,
            limits,
        )?;
        // Exact terrain_library placement: fixed RA2 30/15 steps, not stored
        // cell X/Y (those are only the origin for relative extra coordinates).
        let col = (slot % width as usize) as i64;
        let row = (slot / width as usize) as i64;
        let position = if whole_template {
            [
                (col - row) * 30 - 30 + i64::from(offset[0]),
                (col + row) * 15 + 15 - i64::from(cell[40]) * 15 + i64::from(offset[1]),
            ]
        } else {
            offset.map(i64::from)
        };
        for axis in 0..2 {
            bounds[axis] = bounds[axis].min(position[axis]);
            bounds[axis + 2] = bounds[axis + 2].max(position[axis] + i64::from(size[axis]));
        }
        parts.push(Part {
            file_offset,
            size,
            offset,
            position,
            base: (-(col + row) * 15 - 30) as i32,
        });
    }
    let size = [
        u32::try_from(bounds[2] - bounds[0]).context("TMP 模板宽度溢出")?,
        u32::try_from(bounds[3] - bounds[1]).context("TMP 模板高度溢出")?,
    ];
    let offset = [
        i32::try_from(bounds[0]).context("TMP 模板 X 原点溢出")?,
        i32::try_from(bounds[1]).context("TMP 模板 Y 原点溢出")?,
    ];
    let pixels = pixel_count(size, limits)?;
    // Whole canvas: RGBA + signed Z. Must fit together with the conservative
    // aggregate above, BEFORE either canvas is allocated or core is invoked.
    if whole_template {
        charge(
            &mut working,
            pixels.checked_mul(8).context("TMP 画布尺寸溢出")?,
            limits,
        )?;
    }
    check(cancelled)?;
    let mut rgba = if whole_template {
        zeroed(pixels * 4)?
    } else {
        Vec::new()
    };
    let mut z_buffer = if whole_template {
        let mut values = Vec::new();
        values.try_reserve_exact(pixels)?;
        values.resize(pixels, i32::MAX);
        values
    } else {
        Vec::new()
    };
    let mut indices = Vec::new();
    for part in parts {
        check(cancelled)?;
        // Never call TmpFile::from_bytes on unchecked multi-cell input. Core's
        // per-cell parser validates payload ranges before allocating its planes.
        let tile = tmp_decode::parse_tile_cell(bytes, part.file_offset, canvas[0], canvas[1])?;
        ensure!(
            [tile.pixel_width, tile.pixel_height] == part.size
                && [tile.offset_x, tile.offset_y] == part.offset,
            "TMP 引擎尺寸与预检不一致"
        );
        let cell_pixels = pixel_count(part.size, limits)?;
        ensure!(
            tile.pixels.len() == cell_pixels && tile.depth.len() == cell_pixels,
            "TMP 引擎像素数量与尺寸不符"
        );
        check(cancelled)?;
        let single = TmpFile {
            template_width: 1,
            template_height: 1,
            tile_width: canvas[0],
            tile_height: canvas[1],
            tiles: vec![Some(tile)],
        };
        // Core owns diamond-zero opacity and extra-plane transparency. Native
        // decode/conversion is bounded to one preflighted cell; our work below
        // checks cancellation on EVERY row, as well as between engine calls.
        let mut cell_rgba = single.tile_to_rgba(0, palette)?;
        check(cancelled)?;
        let tile = single.tiles[0].as_ref().context("TMP 引擎返回空槽")?;
        ensure!(
            cell_rgba.len() == cell_pixels * 4,
            "TMP 引擎 RGBA 数量与尺寸不符"
        );
        let left = (part.position[0] - bounds[0]) as usize;
        let top = (part.position[1] - bounds[1]) as usize;
        for y in 0..part.size[1] as usize {
            check(cancelled)?;
            for x in 0..part.size[0] as usize {
                let src = y * part.size[0] as usize + x;
                let pixel = &mut cell_rgba[src * 4..src * 4 + 4];
                if pixel[3] == 0 {
                    continue;
                }
                if depth {
                    pixel[..3].fill(tile.depth[src]);
                }
                if whole_template {
                    let dst = (top + y) * size[0] as usize + left + x;
                    let z = part.base + i32::from(tile.depth[src]);
                    // Ascending original slot order, later slot wins equal Z.
                    if z <= z_buffer[dst] {
                        z_buffer[dst] = z;
                        rgba[dst * 4..dst * 4 + 4].copy_from_slice(pixel);
                    }
                }
            }
        }
        if !whole_template {
            rgba = cell_rgba;
            // Move, don't clone: RGBA + indices + core depth cost six bytes/pixel.
            indices = single
                .tiles
                .into_iter()
                .next()
                .flatten()
                .context("TMP 引擎返回空槽")?
                .pixels;
        }
    }
    check(cancelled)?;
    Ok(TerrainFrame {
        size,
        rgba,
        indices,
        offset,
        count,
        available,
        index,
    })
}

/// Exact union of the diamond rectangle and extra rectangle. Signed subtraction
/// is checked just like core; even zero-sized extra rectangles affect its bounds.
fn cell_bounds(cell: &[u8], canvas: [u32; 2]) -> Result<([u32; 2], [i32; 2])> {
    let mut size = canvas;
    let mut offset = [0; 2];
    if dword(cell, 36)? & 1 != 0 {
        for (axis, (stored, extra, span)) in [(0, 20, 28), (4, 24, 32)].into_iter().enumerate() {
            let relative =
                i64::from(dword(cell, extra)? as i32) - i64::from(dword(cell, stored)? as i32);
            ensure!(
                i32::try_from(relative).is_ok(),
                "TMP extra 平面相对偏移溢出"
            );
            let min = 0i64.min(relative);
            let max = i64::from(canvas[axis]).max(relative + i64::from(dword(cell, span)?));
            size[axis] = u32::try_from(max - min).context("TMP extra 平面尺寸溢出")?;
            offset[axis] = i32::try_from(min)?;
        }
    }
    Ok((size, offset))
}

fn pixel_count(size: [u32; 2], limits: PreviewLimits) -> Result<usize> {
    ensure!(
        size[0] <= limits.max_dimension && size[1] <= limits.max_dimension,
        "预览尺寸 {}×{} 超过边长限制 {}",
        size[0],
        size[1],
        limits.max_dimension
    );
    let pixels = u64::from(size[0]) * u64::from(size[1]);
    ensure!(
        pixels <= limits.max_pixels as u64 && pixels <= (usize::MAX / 8) as u64,
        "预览像素数量 {pixels} 超过限制 {}",
        limits.max_pixels
    );
    Ok(pixels as usize)
}

fn charge(working: &mut usize, bytes: usize, limits: PreviewLimits) -> Result<()> {
    *working = working.checked_add(bytes).context("TMP 工作集尺寸溢出")?;
    ensure!(
        *working <= limits.max_cached_bytes,
        "TMP 累计工作集 {} 字节超过限制 {}",
        *working,
        limits.max_cached_bytes
    );
    Ok(())
}

fn zeroed(len: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len)?;
    bytes.resize(len, 0);
    Ok(bytes)
}

fn dword(bytes: &[u8], offset: usize) -> Result<u32> {
    let end = offset.checked_add(4).context("TMP 资源头偏移溢出")?;
    Ok(u32::from_le_bytes(
        bytes
            .get(offset..end)
            .context("TMP 资源头不完整")?
            .try_into()?,
    ))
}

fn check(cancelled: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancelled(), "预览请求已取消");
    Ok(())
}

#[cfg(test)]
#[path = "terrain_tests.rs"]
mod tests;
