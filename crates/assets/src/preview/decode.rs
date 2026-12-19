//! Allocation guards inspect headers only; core owns pixel parsing and palette semantics.
use super::*;
use ra2_map_i18n::tr;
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
                tr!(
                    preview.shp_frame_count_count_exceeds_limit,
                    count = count,
                    limit = limits.max_frames
                )
            );
            ensure!(
                selection.index < count,
                tr!(
                    preview.shp_frame_index_out_range_count,
                    index = selection.index,
                    count = count
                )
            );
            let canvas = ShpFile::canvas_size_from_bytes(bytes)?.map(u32::from);
            pixel_budget(canvas, limits)?;
            ensure!(
                canvas[0] > 0 && canvas[1] > 0,
                tr!(preview.shp_canvas_dimensions_positive)
            );
            let header = bytes
                .get(8 + selection.index * 24..8 + (selection.index + 1) * 24)
                .context(tr!(preview.incomplete_shp_frame_header))?;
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
                tr!(
                    preview.invalid_tmp_template_size_width_height,
                    width = width,
                    height = height
                )
            );
            let count = (width as usize)
                .checked_mul(height as usize)
                .context(tr!(preview.tmp_slot_count_overflow))?;
            ensure!(
                count <= limits.max_frames,
                tr!(preview.tmp_slot_count_exceeds_limit)
            );
            let table = bytes
                .get(16..16 + count * 4)
                .context(tr!(preview.incomplete_tmp_offset_table))?;
            let available: Vec<usize> = table
                .as_chunks::<4>()
                .0
                .iter()
                .enumerate()
                .filter_map(|(index, offset)| (*offset != [0; 4]).then_some(index))
                .collect();
            if selected_index == usize::MAX || (selected_index == 0 && !available.contains(&0)) {
                selected_index = *available
                    .first()
                    .context(tr!(preview.tmp_template_no_available_subtiles))?;
            }
            ensure!(
                selected_index < count,
                tr!(
                    preview.tmp_subtile_index_out_range_count,
                    index = selection.index,
                    count = count
                )
            );
            let offset = dword(table, selected_index * 4)? as usize;
            ensure!(
                offset != 0,
                tr!(
                    preview.tmp_subtile_index_empty_available_indices,
                    index = selection.index,
                    available = format!("{available:?}")
                )
            );
            let canvas = [dword(bytes, 8)?, dword(bytes, 12)?];
            ensure!(
                canvas[0] >= 4 && canvas[1] >= 2,
                tr!(preview.tmp_base_tile_too_small)
            );
            pixel_budget(canvas, limits)?;
            // Preflight exact union bounds BEFORE core reserves color/depth.
            let cell = bytes
                .get(offset..)
                .and_then(|cell| cell.get(..52))
                .context(tr!(preview.incomplete_tmp_subtile_header))?;
            let mut bound = canvas.map(u64::from);
            if dword(cell, 36)? & 1 != 0 {
                for (axis, (stored, extra, span)) in
                    [(0, 20, 28), (4, 24, 32)].into_iter().enumerate()
                {
                    let relative = i64::from(dword(cell, extra)? as i32)
                        - i64::from(dword(cell, stored)? as i32);
                    ensure!(
                        i32::try_from(relative).is_ok(),
                        tr!(preview.relative_offset_overflow_tmp_extra_plane)
                    );
                    let min = 0i64.min(relative);
                    let max = i64::from(canvas[axis]).max(relative + i64::from(dword(cell, span)?));
                    bound[axis] = u64::try_from(max - min)
                        .context(tr!(preview.tmp_extra_plane_size_overflow))?;
                }
            }
            let bound = [
                u32::try_from(bound[0]).context(tr!(preview.tmp_width_overflow))?,
                u32::try_from(bound[1]).context(tr!(preview.tmp_height_overflow))?,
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
            anyhow::bail!(tr!(preview.true_color_images_require_separate_decoder))
        }
        AssetKind::Palette => {
            ensure!(selection.index == 0, tr!(preview.index_0_valid_palettes));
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
        tr!(preview.engine_returned_preview_pixel_count_does)
    );
    let metadata = PreviewMetadata {
        resolved_name: selection.name.clone(),
        frame_duration_ms: None,
        view_note: "".into(),
        name: selection.name.clone(),
        kind: selection.kind,
        source: String::new(),
        palette: "".into(),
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
        tr!(
            preview.preview_size_width_height_exceeds_maximum,
            width = size[0],
            height = size[1],
            limit = limits.max_dimension
        )
    );
    let pixels = u64::from(size[0]) * u64::from(size[1]);
    ensure!(
        pixels <= limits.max_pixels as u64 && pixels <= (usize::MAX / 8) as u64,
        tr!(
            preview.preview_pixel_count_pixels_exceeds_limit,
            pixels = pixels,
            limit = limits.max_pixels
        )
    );
    Ok(())
}
fn word(bytes: &[u8], offset: usize) -> Result<u16> {
    let value: [u8; 2] = bytes
        .get(offset..offset + 2)
        .context(tr!(preview.incomplete_asset_header))?
        .try_into()?;
    Ok(u16::from_le_bytes(value))
}
fn dword(bytes: &[u8], offset: usize) -> Result<u32> {
    let value: [u8; 4] = bytes
        .get(offset..offset + 4)
        .context(tr!(preview.incomplete_asset_header))?
        .try_into()?;
    Ok(u32::from_le_bytes(value))
}
