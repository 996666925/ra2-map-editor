//! Allocation guards inspect headers only; core owns pixel parsing and palette semantics.
use super::*;
use vera20k_core::assets::{
    shp_file::{ShpFile, ShpFrame},
    tmp_decode,
    tmp_file::TmpFile,
};

pub(super) fn decode(
    bytes: &[u8],
    selection: &PreviewSelection,
    palette: &Palette,
    limits: PreviewLimits,
    cancelled: &dyn Fn() -> bool,
) -> Result<Loaded> {
    check(cancelled)?;
    let mut selected_index = selection.index;
    let (size, canvas, offset, count, available, indices, rgba) = match selection.kind {
        AssetKind::Shp => {
            let count = usize::from(ShpFile::frame_count_from_bytes(bytes)?);
            ensure!(
                count <= limits.max_frames,
                "SHP 帧数 {count} 超过限制 {}",
                limits.max_frames
            );
            ensure!(
                selection.index < count,
                "SHP 帧 {} 越界（共 {count} 帧）",
                selection.index
            );
            let canvas = ShpFile::canvas_size_from_bytes(bytes)?.map(u32::from);
            pixel_budget(canvas, limits)?;
            ensure!(canvas[0] > 0 && canvas[1] > 0, "SHP 完整画布尺寸必须大于零");
            let header = bytes
                .get(8 + selection.index * 24..8 + (selection.index + 1) * 24)
                .context("SHP 帧头不完整")?;
            let x = word(header, 0)?;
            let y = word(header, 2)?;
            let size = [u32::from(word(header, 4)?), u32::from(word(header, 6)?)];
            pixel_budget(size, limits)?;
            let indices = ShpFile::decode_frame(bytes, selection.index)?;
            check(cancelled)?;
            let rgba = if size[0] == 0 || size[1] == 0 {
                Vec::new()
            } else {
                let single = ShpFile {
                    width: canvas[0] as u16,
                    height: canvas[1] as u16,
                    frames: vec![ShpFrame {
                        frame_x: x,
                        frame_y: y,
                        frame_width: size[0] as u16,
                        frame_height: size[1] as u16,
                        format: header[8],
                        radar_color: [header[12], header[13], header[14]],
                        pixels: indices.clone(),
                    }],
                };
                single.frame_to_rgba(0, palette)?
            };
            (
                size,
                canvas,
                [i32::from(x), i32::from(y)],
                count,
                (0..count).collect(),
                indices,
                rgba,
            )
        }
        AssetKind::Tmp => {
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
            let table = bytes.get(16..16 + count * 4).context("TMP 偏移表不完整")?;
            let available: Vec<usize> = table
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter_map(|(index, offset)| (*offset != [0; 4]).then_some(index))
                .collect();
            if selected_index == usize::MAX || (selected_index == 0 && !available.contains(&0)) {
                selected_index = *available.first().context("TMP 模板没有可用子块")?;
            }
            ensure!(
                selected_index < count,
                "TMP 子块 {} 越界（共 {count} 个槽位）",
                selection.index
            );
            let offset = dword(table, selected_index * 4)? as usize;
            ensure!(
                offset != 0,
                "TMP 子块 {} 是空槽；可用索引：{available:?}",
                selection.index
            );
            let canvas = [dword(bytes, 8)?, dword(bytes, 12)?];
            ensure!(canvas[0] >= 4 && canvas[1] >= 2, "TMP 基础单块尺寸过小");
            pixel_budget(canvas, limits)?;
            // Preflight exact union bounds BEFORE core reserves color/depth.
            let cell = bytes
                .get(offset..)
                .and_then(|cell| cell.get(..52))
                .context("TMP 子块头不完整")?;
            let mut bound = canvas.map(u64::from);
            if dword(cell, 36)? & 1 != 0 {
                for (axis, (stored, extra, span)) in
                    [(0, 20, 28), (4, 24, 32)].into_iter().enumerate()
                {
                    let relative = i64::from(dword(cell, extra)? as i32)
                        - i64::from(dword(cell, stored)? as i32);
                    ensure!(
                        i32::try_from(relative).is_ok(),
                        "TMP extra 平面相对偏移溢出"
                    );
                    let min = 0i64.min(relative);
                    let max = i64::from(canvas[axis]).max(relative + i64::from(dword(cell, span)?));
                    bound[axis] = u64::try_from(max - min).context("TMP extra 平面尺寸溢出")?;
                }
            }
            let bound = [
                u32::try_from(bound[0]).context("TMP 宽度溢出")?,
                u32::try_from(bound[1]).context("TMP 高度溢出")?,
            ];
            pixel_budget(bound, limits)?;
            check(cancelled)?;
            let tile = tmp_decode::parse_tile_cell(bytes, offset, canvas[0], canvas[1])?;
            check(cancelled)?;
            let size = [tile.pixel_width, tile.pixel_height];
            let offset = [tile.offset_x, tile.offset_y];
            let indices = tile.pixels.clone();
            let single = TmpFile {
                template_width: 1,
                template_height: 1,
                tile_width: canvas[0],
                tile_height: canvas[1],
                tiles: vec![Some(tile)],
            };
            let rgba = single.tile_to_rgba(0, palette)?;
            (size, size, offset, count, available, indices, rgba)
        }
        AssetKind::Model | AssetKind::Audio | AssetKind::SoundBag | AssetKind::Video => {
            anyhow::bail!("GLB models require PreviewAction::Model3d")
        }
        AssetKind::Vxl | AssetKind::Pcx | AssetKind::Picture => {
            anyhow::bail!("真彩图像必须使用独立解码器")
        }
        AssetKind::Palette => {
            ensure!(selection.index == 0, "调色板只支持索引 0");
            pixel_budget([16, 16], limits)?;
            (
                [16, 16],
                [16, 16],
                [0, 0],
                1,
                vec![0],
                (0..=255).collect(),
                palette.to_rgba_bytes(),
            )
        }
    };
    let empty = size[0] == 0 || size[1] == 0;
    let actual_size = if empty { [0, 0] } else { size };
    let (image_size, indices, rgba) = if empty {
        ([1, 1], vec![0], vec![0; 4])
    } else {
        (size, indices, rgba)
    };
    ensure!(
        indices.len() == image_size[0] as usize * image_size[1] as usize
            && rgba.len() == indices.len() * 4,
        "引擎返回的预览像素数量与尺寸不符"
    );
    let metadata = PreviewMetadata {
        resolved_name: selection.name.clone(),
        frame_duration_ms: None,
        view_note: String::new(),
        name: selection.name.clone(),
        kind: selection.kind,
        source: String::new(),
        palette: String::new(),
        palette_source: String::new(),
        index: selected_index,
        count,
        available_indices: available,
        actual_size,
        canvas_size: canvas,
        offset,
        empty,
    };
    let info = AssetInfo {
        name: metadata.name.clone(),
        source: String::new(),
        palette: String::new(),
        palette_source: String::new(),
        index: metadata.index,
        count,
        offset: if selection.kind == AssetKind::Tmp {
            [0, 0]
        } else {
            offset
        },
        width: image_size[0],
        height: image_size[1],
    };
    check(cancelled)?;
    Ok(Loaded {
        image: PreviewImage {
            width: image_size[0],
            height: image_size[1],
            rgba,
            info,
        },
        indices,
        metadata,
        canvas,
        catalog: Arc::new(PreviewCatalog::default()),
    })
}

fn pixel_budget(size: [u32; 2], limits: PreviewLimits) -> Result<()> {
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
    Ok(())
}
fn word(bytes: &[u8], offset: usize) -> Result<u16> {
    let value: [u8; 2] = bytes
        .get(offset..offset + 2)
        .context("资源头不完整")?
        .try_into()?;
    Ok(u16::from_le_bytes(value))
}
fn dword(bytes: &[u8], offset: usize) -> Result<u32> {
    let value: [u8; 4] = bytes
        .get(offset..offset + 4)
        .context("资源头不完整")?
        .try_into()?;
    Ok(u32::from_le_bytes(value))
}
