use super::*;
use std::cell::Cell;

fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn diamond_len(size: [u32; 2]) -> usize {
    let mut row_width = 4u32;
    let mut len = 0;
    for y in 0..size[1] {
        assert!(row_width <= size[0]);
        len += row_width as usize;
        row_width = if y < size[1] / 2 - 1 {
            row_width + 4
        } else {
            row_width.saturating_sub(4)
        };
    }
    len
}

fn cell(size: [u32; 2], color: u8, z: Option<u8>, height: u8) -> Vec<u8> {
    let n = diamond_len(size);
    let mut bytes = vec![0; 52 + n];
    put(&mut bytes, 36, if z.is_some() { 2 } else { 0 });
    bytes[40] = height;
    bytes[52..].fill(color);
    if let Some(z) = z {
        put(&mut bytes, 12, (52 + n) as u32);
        bytes.extend(vec![z; n]);
    }
    bytes
}

fn with_extra(
    mut cell: Vec<u8>,
    position: [i32; 2],
    size: [u32; 2],
    colors: &[u8],
    zs: &[u8],
) -> Vec<u8> {
    assert_eq!(colors.len(), (size[0] * size[1]) as usize);
    assert_eq!(colors.len(), zs.len());
    // Stored coordinates are not template screen coordinates. Extra origins
    // must be relative to them, not interpreted as absolute image offsets.
    let stored = [123i32, -87];
    put(&mut cell, 0, stored[0] as u32);
    put(&mut cell, 4, stored[1] as u32);
    put(&mut cell, 20, (stored[0] + position[0]) as u32);
    put(&mut cell, 24, (stored[1] + position[1]) as u32);
    put(&mut cell, 28, size[0]);
    put(&mut cell, 32, size[1]);
    put(&mut cell, 36, 3);
    let extra = cell.len();
    put(&mut cell, 8, extra as u32);
    cell.extend_from_slice(colors);
    let extra_z = cell.len();
    put(&mut cell, 16, extra_z as u32);
    cell.extend_from_slice(zs);
    cell
}

fn template(grid: [u32; 2], size: [u32; 2], cells: &[Option<Vec<u8>>]) -> Vec<u8> {
    assert_eq!(cells.len(), (grid[0] * grid[1]) as usize);
    let mut bytes = vec![0; 16 + cells.len() * 4];
    for (i, value) in [grid[0], grid[1], size[0], size[1]].into_iter().enumerate() {
        put(&mut bytes, i * 4, value);
    }
    for (slot, cell) in cells.iter().enumerate() {
        if let Some(cell) = cell {
            let offset = bytes.len();
            put(&mut bytes, 16 + slot * 4, offset as u32);
            bytes.extend_from_slice(cell);
        }
    }
    bytes
}

fn palette() -> Palette {
    let mut bytes = [0u8; 768];
    // Make palette RGB obviously distinct from the raw depth values.
    for i in 0..256 {
        bytes[i * 3..i * 3 + 3].copy_from_slice(&[(i % 64) as u8, 7, 9]);
    }
    Palette::from_bytes(&bytes).unwrap()
}

fn render(bytes: &[u8], index: usize, whole: bool, depth: bool) -> TerrainFrame {
    decode(
        bytes,
        index,
        &palette(),
        whole,
        depth,
        PreviewLimits::default(),
        &|| false,
    )
    .unwrap()
}

fn pixel(frame: &TerrainFrame, x: usize, y: usize) -> &[u8] {
    let offset = (y * frame.size[0] as usize + x) * 4;
    &frame.rgba[offset..offset + 4]
}

fn error(bytes: &[u8], whole: bool, limits: PreviewLimits) -> String {
    format!(
        "{:#}",
        decode(bytes, 0, &palette(), whole, false, limits, &|| false).unwrap_err()
    )
}

#[test]
fn single_depth_is_raw_grayscale_not_palette_and_preserves_diamond_zero_and_holes() {
    let mut part = cell([4, 2], 0, Some(0), 0);
    part[52..56].copy_from_slice(&[0, 1, 2, 3]);
    part[56..60].copy_from_slice(&[0, 40, 128, 255]);
    let bytes = template([1, 1], [4, 2], &[Some(part)]);
    let frame = render(&bytes, 0, false, true);
    assert_eq!(frame.size, [4, 2]);
    assert_eq!(frame.offset, [0, 0]);
    assert_eq!(frame.indices, [0, 1, 2, 3, 0, 0, 0, 0]);
    assert_eq!((frame.count, frame.index), (1, 0));
    assert_eq!(frame.available, [0]);
    for (x, gray) in [0, 40, 128, 255].into_iter().enumerate() {
        assert_eq!(pixel(&frame, x, 0), [gray, gray, gray, 255]);
        assert_eq!(pixel(&frame, x, 1)[3], 0);
    }
    let color = render(&bytes, 0, false, false);
    assert_eq!(pixel(&color, 0, 0), [0, 28, 36, 255]);
    assert_eq!(pixel(&color, 1, 0), [4, 28, 36, 255]);
    assert_eq!(color.indices, frame.indices);
}

#[test]
fn missing_z_plane_is_zero_depth_not_color_data() {
    let bytes = template([1, 1], [4, 2], &[Some(cell([4, 2], 9, None, 0))]);
    let frame = render(&bytes, 0, false, true);
    assert_eq!(pixel(&frame, 0, 0), [0, 0, 0, 255]);
    assert_eq!(pixel(&frame, 0, 1)[3], 0);
}

#[test]
fn extra_retains_negative_bounds_transparency_and_full_byte_depth() {
    let part = with_extra(
        cell([4, 2], 0, Some(19), 0),
        [-2, -1],
        [2, 2],
        &[1, 0, 2, 3],
        &[201, 255, 210, 220],
    );
    let bytes = template([1, 1], [4, 2], &[Some(part)]);
    let frame = render(&bytes, 0, false, true);
    assert_eq!(frame.size, [6, 3]);
    assert_eq!(frame.offset, [-2, -1]);
    assert_eq!(pixel(&frame, 0, 0), [201, 201, 201, 255]);
    assert_eq!(pixel(&frame, 1, 0)[3], 0); // nonzero ExtraZ alone is not coverage
    assert_eq!(pixel(&frame, 0, 1), [210, 210, 210, 255]);
    assert_eq!(pixel(&frame, 1, 1), [220, 220, 220, 255]);
    assert_eq!(pixel(&frame, 2, 1), [19, 19, 19, 255]); // palette zero inside diamond
    assert_eq!(pixel(&frame, 5, 2)[3], 0);
    let color = render(&bytes, 0, false, false);
    assert_eq!(color.indices, frame.indices);
    assert_eq!(color.offset, frame.offset);
    for (a, b) in color
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(frame.rgba.as_chunks::<4>().0.iter())
    {
        assert_eq!(a[3], b[3]);
    }
}

#[test]
fn extra_overlay_depth_follows_covered_colors_only() {
    let mut part = cell([4, 2], 1, Some(0), 0);
    part[56..60].copy_from_slice(&[10, 20, 30, 40]);
    let part = with_extra(part, [0, 0], [4, 1], &[0, 5, 0, 6], &[200, 201, 202, 203]);
    let bytes = template([1, 1], [4, 2], &[Some(part)]);
    let frame = render(&bytes, 0, false, true);
    for (x, gray) in [10, 201, 30, 203].into_iter().enumerate() {
        assert_eq!(pixel(&frame, x, 0), [gray, gray, gray, 255]);
    }
}

#[test]
fn sparse_slots_default_to_first_nonempty_without_renumbering_or_phantom_bounds() {
    let bytes = template(
        [2, 2],
        [4, 2],
        &[
            None,
            Some(cell([4, 2], 1, Some(10), 0)),
            None,
            Some(cell([4, 2], 2, Some(20), 0)),
        ],
    );
    for index in [0, usize::MAX, 1] {
        let frame = render(&bytes, index, false, false);
        assert_eq!((frame.index, frame.count), (1, 4));
        assert_eq!(frame.available, [1, 3]);
        assert_eq!(frame.size, [4, 2]);
        assert_eq!(frame.offset, [0, 0]);
    }
    assert_eq!(render(&bytes, 3, false, false).index, 3);
    for index in [2, 4] {
        assert!(
            decode(
                &bytes,
                index,
                &palette(),
                false,
                false,
                PreviewLimits::default(),
                &|| false
            )
            .is_err()
        );
    }
    let whole = render(&bytes, 0, true, false);
    assert_eq!(whole.size, [34, 17]);
    assert_eq!(whole.offset, [-30, 30]);
    assert_eq!(whole.available, [1, 3]);
    assert!(whole.indices.is_empty());
    assert_eq!(pixel(&whole, 30, 0), [4, 28, 36, 255]);
    assert_eq!(pixel(&whole, 0, 15), [8, 28, 36, 255]);
    assert_eq!(pixel(&whole, 15, 8), [0, 0, 0, 0]);
    let empty = template([2, 2], [4, 2], &[None, None, None, None]);
    assert!(error(&empty, true, PreviewLimits::default()).contains("没有可用"));
}

#[test]
fn whole_template_uses_library_position_height_signed_z_and_later_slot_ties() {
    // At (40,14) in the union both diamonds cover the same pixel. Slot 1
    // height=1 cancels its +15 screen Y, but does not change its base Z.
    for (z0, z1, winning_color, winning_gray) in [(20, 40, 1, 20), (60, 60, 2, 60), (20, 35, 2, 35)]
    {
        let bytes = template(
            [2, 1],
            [60, 30],
            &[
                Some(cell([60, 30], 1, Some(z0), 0)),
                Some(cell([60, 30], 2, Some(z1), 1)),
            ],
        );
        let color = render(&bytes, 0, true, false);
        let depth = render(&bytes, 0, true, true);
        assert_eq!(color.size, [90, 30]);
        assert_eq!(color.offset, [-30, 15]);
        assert_eq!(pixel(&color, 40, 14), [winning_color * 4, 28, 36, 255]);
        assert_eq!(
            pixel(&depth, 40, 14),
            [winning_gray, winning_gray, winning_gray, 255]
        );
        assert!(color.indices.is_empty());
        assert_eq!(pixel(&color, 0, 0)[3], 0);
        assert_eq!(pixel(&depth, 0, 0)[3], 0);
    }
    let bytes = template(
        [2, 1],
        [4, 2],
        &[
            Some(cell([4, 2], 1, None, 0)),
            Some(cell([4, 2], 2, None, 0)),
        ],
    );
    assert_eq!(render(&bytes, 0, true, false).size, [34, 17]);
}

#[test]
fn whole_template_composites_extra_z_and_preserves_external_alpha() {
    // Different grid cells project onto exactly the same rectangle because of
    // height. Later slot's extra plane must participate using full (200+) Z.
    let first = with_extra(
        cell([4, 2], 1, Some(10), 0),
        [-2, -1],
        [2, 1],
        &[3, 0],
        &[201, 250],
    );
    let last = with_extra(
        cell([4, 2], 2, Some(40), 2),
        [-2, -1],
        [2, 1],
        &[4, 0],
        &[231, 1],
    );
    let bytes = template([2, 2], [4, 2], &[Some(first), None, None, Some(last)]);
    let frame = render(&bytes, 0, true, true);
    assert_eq!(frame.size, [6, 3]);
    assert_eq!(frame.offset, [-32, 14]);
    assert_eq!(pixel(&frame, 0, 0), [231, 231, 231, 255]); // 201-30 == 231-60: later wins
    assert_eq!(pixel(&frame, 1, 0)[3], 0);
    assert_eq!(pixel(&frame, 2, 1), [40, 40, 40, 255]); // 10-30 == 40-60
}

#[test]
fn rejects_file_frame_side_and_pixel_limits_before_decode() {
    let bytes = template([1, 1], [4, 2], &[Some(cell([4, 2], 1, None, 0))]);
    assert!(
        error(
            &bytes,
            false,
            PreviewLimits {
                max_file_bytes: bytes.len() - 1,
                ..Default::default()
            }
        )
        .contains("文件大小")
    );
    assert!(
        error(
            &bytes,
            false,
            PreviewLimits {
                max_frames: 0,
                ..Default::default()
            }
        )
        .contains("槽位数量")
    );
    assert!(
        error(
            &bytes,
            false,
            PreviewLimits {
                max_dimension: 3,
                ..Default::default()
            }
        )
        .contains("边长限制")
    );
    assert!(
        error(
            &bytes,
            false,
            PreviewLimits {
                max_pixels: 7,
                ..Default::default()
            }
        )
        .contains("像素数量")
    );
    assert_eq!(PreviewLimits::default().max_pixels, 4 << 20);
}

#[test]
fn exact_extra_union_is_budgeted_before_core_and_not_approximated_by_largest_plane() {
    let part = with_extra(
        cell([4, 2], 1, Some(5), 0),
        [-2, -1],
        [2, 2],
        &[1; 4],
        &[5; 4],
    );
    let bytes = template([1, 1], [4, 2], &[Some(part)]);
    assert!(
        error(
            &bytes,
            false,
            PreviewLimits {
                max_pixels: 17,
                ..Default::default()
            }
        )
        .contains("像素数量 18")
    );
    assert_eq!(
        decode(
            &bytes,
            0,
            &palette(),
            false,
            false,
            PreviewLimits {
                max_pixels: 18,
                ..Default::default()
            },
            &|| false
        )
        .unwrap()
        .size,
        [6, 3]
    );
}

fn metadata_bytes(count: usize) -> usize {
    count * (std::mem::size_of::<Part>() + std::mem::size_of::<usize>())
        + std::mem::size_of::<Option<vera20k_core::assets::tmp_file::TmpTile>>()
}

#[test]
fn single_working_set_counts_color_depth_rgba_file_and_metadata() {
    let bytes = template([1, 1], [4, 2], &[Some(cell([4, 2], 1, Some(2), 0))]);
    let needed = bytes.len() + metadata_bytes(1) + 8 * 6;
    assert!(
        error(
            &bytes,
            false,
            PreviewLimits {
                max_cached_bytes: needed - 1,
                ..Default::default()
            }
        )
        .contains("累计工作集")
    );
    assert!(
        decode(
            &bytes,
            0,
            &palette(),
            false,
            false,
            PreviewLimits {
                max_cached_bytes: needed,
                ..Default::default()
            },
            &|| false
        )
        .is_ok()
    );
}

#[test]
fn aggregate_budget_counts_every_slot_even_when_the_canvas_is_small() {
    let mut cells: Vec<_> = (0..100).map(|_| None).collect();
    for n in 0..10 {
        cells[n * 11] = Some(cell([60, 30], 1, Some(2), (n * 2) as u8));
    }
    let bytes = template([10, 10], [60, 30], &cells);
    // Each occupied slot projects onto the same 60x30 canvas. Budget fits the
    // file, metadata, final canvas, and one decoded slot, but not all ten.
    let budget = bytes.len() + metadata_bytes(100) + 60 * 30 * 14;
    assert!(
        error(
            &bytes,
            true,
            PreviewLimits {
                max_cached_bytes: budget,
                ..Default::default()
            }
        )
        .contains("累计工作集")
    );
    let frame = render(&bytes, 0, true, false);
    assert_eq!(frame.size, [60, 30]);
    assert_eq!(frame.available.len(), 10);
}

#[test]
fn aliasing_offsets_do_not_bypass_aggregate_accounting() {
    let first = cell([4, 2], 1, Some(2), 0);
    let mut bytes = template([2, 1], [4, 2], &[Some(first), None]);
    let offset = dword(&bytes, 16).unwrap();
    put(&mut bytes, 20, offset);
    let one = bytes.len() + metadata_bytes(2) + 8 * 6;
    assert!(
        error(
            &bytes,
            true,
            PreviewLimits {
                max_cached_bytes: one,
                ..Default::default()
            }
        )
        .contains("累计工作集")
    );
    assert_eq!(render(&bytes, 0, true, false).available, [0, 1]);
}

#[test]
fn whole_canvas_has_separate_pixel_and_simultaneous_working_set_checks() {
    let bytes = template(
        [2, 1],
        [4, 2],
        &[
            Some(cell([4, 2], 1, None, 0)),
            Some(cell([4, 2], 2, None, 0)),
        ],
    );
    let frame = render(&bytes, 0, true, false);
    assert_eq!(frame.size, [34, 17]);
    assert!(
        error(
            &bytes,
            true,
            PreviewLimits {
                max_pixels: 8,
                ..Default::default()
            }
        )
        .contains("像素数量")
    );
    let needed = bytes.len() + metadata_bytes(2) + 2 * 8 * 6 + 34 * 17 * 8;
    assert!(
        error(
            &bytes,
            true,
            PreviewLimits {
                max_cached_bytes: needed - 1,
                ..Default::default()
            }
        )
        .contains("累计工作集")
    );
    assert!(
        decode(
            &bytes,
            0,
            &palette(),
            true,
            false,
            PreviewLimits {
                max_cached_bytes: needed,
                ..Default::default()
            },
            &|| false
        )
        .is_ok()
    );
}

#[test]
fn cancellation_is_checked_at_entry_during_slots_and_on_each_output_row() {
    let bytes = template([1, 1], [60, 30], &[Some(cell([60, 30], 1, Some(2), 0))]);
    for whole in [false, true] {
        assert!(
            decode(
                &bytes,
                0,
                &palette(),
                whole,
                false,
                PreviewLimits::default(),
                &|| true
            )
            .unwrap_err()
            .to_string()
            .contains("取消")
        );
        for depth in [false, true] {
            let calls = Cell::new(0);
            // Entry, table slot, preflight slot, preallocation, preparse,
            // postparse, postconversion = 7 calls, then one per output row.
            let cancelled = || {
                calls.set(calls.get() + 1);
                calls.get() == 10
            };
            let err = decode(
                &bytes,
                0,
                &palette(),
                whole,
                depth,
                PreviewLimits::default(),
                &cancelled,
            )
            .unwrap_err();
            assert!(err.to_string().contains("取消"));
            assert_eq!(calls.get(), 10);
        }
    }
    let bytes = template(
        [4, 1],
        [4, 2],
        &[None, None, None, Some(cell([4, 2], 1, None, 0))],
    );
    let calls = Cell::new(0);
    let cancelled = || {
        calls.set(calls.get() + 1);
        calls.get() == 3
    };
    assert!(
        decode(
            &bytes,
            0,
            &palette(),
            true,
            false,
            PreviewLimits::default(),
            &cancelled
        )
        .unwrap_err()
        .to_string()
        .contains("取消")
    );
    assert_eq!(calls.get(), 3); // enumerating even empty slots is cancellable
}

#[test]
fn malformed_headers_offsets_and_payloads_are_errors_not_panics() {
    let valid = template([1, 1], [4, 2], &[Some(cell([4, 2], 1, Some(2), 0))]);
    let mut bad = vec![
        vec![],
        valid[..15].to_vec(),
        valid[..19].to_vec(),
        valid[..70].to_vec(),
    ];
    for (offset, value) in [
        (0, 0),
        (0, 256),
        (4, u32::MAX),
        (8, 0),
        (8, u32::MAX),
        (12, u32::MAX),
        (16, 1),
        (16, u32::MAX),
        (20 + 12, u32::MAX),
    ] {
        let mut bytes = valid.clone();
        put(&mut bytes, offset, value);
        bad.push(bytes);
    }
    let mut overflow = valid.clone();
    put(&mut overflow, 20 + 36, 3);
    put(&mut overflow, 20, i32::MIN as u32);
    put(&mut overflow, 20 + 20, i32::MAX as u32);
    bad.push(overflow);
    let mut huge_extra = valid.clone();
    put(&mut huge_extra, 20 + 36, 3);
    put(&mut huge_extra, 20 + 28, u32::MAX);
    bad.push(huge_extra);
    for bytes in bad {
        for whole in [false, true] {
            assert!(
                decode(
                    &bytes,
                    0,
                    &palette(),
                    whole,
                    false,
                    PreviewLimits::default(),
                    &|| false
                )
                .is_err()
            );
        }
    }
}

#[test]
fn single_selection_does_not_parse_unrelated_bad_slots_but_whole_preflights_all() {
    let mut bad_cell = cell([4, 2], 1, None, 0);
    put(&mut bad_cell, 36, 1);
    put(&mut bad_cell, 28, u32::MAX);
    let bytes = template(
        [2, 1],
        [4, 2],
        &[Some(cell([4, 2], 1, None, 0)), Some(bad_cell)],
    );
    assert_eq!(render(&bytes, 0, false, false).size, [4, 2]);
    assert!(
        decode(
            &bytes,
            0,
            &palette(),
            true,
            false,
            PreviewLimits::default(),
            &|| false
        )
        .is_err()
    );
}
